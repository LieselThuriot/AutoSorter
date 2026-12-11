//! MyAnimeList API v2 calls with automatic token refresh.

use std::future::Future;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::secrets::{SecretError, SecretKey, SecretStore};

use super::oauth::{self, OAuthConfig, Token, UrlOpener};
use super::MalError;

pub const API_BASE: &str = "https://api.myanimelist.net/v2";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MalStatus {
    Watching,
    Completed,
    OnHold,
    Dropped,
    PlanToWatch,
}

impl MalStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            MalStatus::Watching => "watching",
            MalStatus::Completed => "completed",
            MalStatus::OnHold => "on_hold",
            MalStatus::Dropped => "dropped",
            MalStatus::PlanToWatch => "plan_to_watch",
        }
    }
}

/// Legacy status logic: last episode → completed, any other watched episode → watching.
pub fn status_for_episode(episode: u32, total_episodes: u32) -> Option<MalStatus> {
    if episode == 0 {
        None
    } else if episode == total_episodes {
        Some(MalStatus::Completed)
    } else {
        Some(MalStatus::Watching)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MyListStatus {
    pub status: Option<MalStatus>,
    pub score: u32,
    pub num_episodes_watched: u32,
    pub is_rewatching: bool,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AnimeStatus {
    pub id: u64,
    pub title: String,
    /// 0 when unknown.
    pub num_episodes: u32,
    pub my_list_status: Option<MyListStatus>,
}

pub type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

fn system_clock() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub struct MalClient {
    http: reqwest::Client,
    api_base: String,
    oauth: OAuthConfig,
    secrets: Arc<dyn SecretStore>,
    clock: Clock,
    token: tokio::sync::Mutex<Option<Token>>,
}

impl MalClient {
    pub fn new(secrets: Arc<dyn SecretStore>) -> Self {
        Self::with_endpoints(
            reqwest::Client::new(),
            API_BASE.to_string(),
            OAuthConfig::default(),
            secrets,
            Arc::new(system_clock),
        )
    }

    pub fn with_endpoints(
        http: reqwest::Client,
        api_base: String,
        oauth: OAuthConfig,
        secrets: Arc<dyn SecretStore>,
        clock: Clock,
    ) -> Self {
        Self {
            http,
            api_base: api_base.trim_end_matches('/').to_string(),
            oauth,
            secrets,
            clock,
            token: tokio::sync::Mutex::new(None),
        }
    }

    /// Runs the browser login flow and stores the token.
    pub async fn login(
        &self,
        opener: &dyn UrlOpener,
        cancel: impl Future<Output = ()>,
    ) -> Result<(), MalError> {
        let listener = oauth::bind_redirect_listener(&self.oauth).await?;
        let resp =
            oauth::authorize_with_listener(&self.http, &self.oauth, listener, opener, cancel)
                .await?;
        let token = Token::from_response(resp, (self.clock)(), None);
        let mut guard = self.token.lock().await;
        self.persist(&token);
        *guard = Some(token);
        Ok(())
    }

    pub async fn logout(&self) {
        *self.token.lock().await = None;
        self.forget_stored();
    }

    pub async fn is_authenticated(&self) -> bool {
        let mut guard = self.token.lock().await;
        if guard.is_none() {
            *guard = self.load_stored();
        }
        guard.is_some()
    }

    fn persist(&self, token: &Token) {
        let result = serde_json::to_string(token)
            .map_err(|e| SecretError::Backend(e.to_string()))
            .and_then(|json| self.secrets.set(SecretKey::MalToken, &json));
        if let Err(e) = result {
            tracing::warn!(error = %e, "MAL token could not be stored; it will not be remembered");
        }
    }

    fn forget_stored(&self) {
        if let Err(e) = self.secrets.delete(SecretKey::MalToken) {
            tracing::warn!(error = %e, "could not delete stored MAL token");
        }
    }

    fn load_stored(&self) -> Option<Token> {
        match self.secrets.get(SecretKey::MalToken) {
            Ok(Some(json)) => match serde_json::from_str(&json) {
                Ok(t) => Some(t),
                Err(_) => {
                    tracing::warn!("stored MAL token is unreadable; ignoring it");
                    None
                }
            },
            Ok(None) => None,
            Err(e) => {
                tracing::warn!(error = %e, "could not read stored MAL token");
                None
            }
        }
    }

    /// Valid access token, refreshing if expired. If `rejected` is the cached token, it is
    /// refreshed even if not yet expired (after a 401).
    async fn access_token(&self, rejected: Option<&str>) -> Result<String, MalError> {
        let mut guard = self.token.lock().await;
        if guard.is_none() {
            *guard = self.load_stored();
        }
        let current = guard.clone().ok_or(MalError::NotAuthenticated)?;
        let must_refresh = current.is_expired((self.clock)())
            || rejected.is_some_and(|r| r == current.access_token);
        if !must_refresh {
            return Ok(current.access_token);
        }
        if current.refresh_token.is_empty() {
            *guard = None;
            self.forget_stored();
            return Err(MalError::ReauthRequired);
        }
        match oauth::refresh_token(&self.http, &self.oauth, &current.refresh_token).await {
            Ok(resp) => {
                let token =
                    Token::from_response(resp, (self.clock)(), Some(&current.refresh_token));
                self.persist(&token);
                let access = token.access_token.clone();
                *guard = Some(token);
                Ok(access)
            }
            Err(MalError::ReauthRequired) => {
                *guard = None;
                self.forget_stored();
                Err(MalError::ReauthRequired)
            }
            Err(e) => Err(e),
        }
    }

    /// Sends an authenticated request; on 401 refreshes the token once and retries.
    async fn send_authed(
        &self,
        build: impl Fn(&str) -> reqwest::RequestBuilder,
    ) -> Result<reqwest::Response, MalError> {
        let token = self.access_token(None).await?;
        let resp = build(&token).send().await?;
        if resp.status() != reqwest::StatusCode::UNAUTHORIZED {
            return Ok(resp);
        }
        let token = self.access_token(Some(&token)).await?;
        let resp = build(&token).send().await?;
        if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
            *self.token.lock().await = None;
            self.forget_stored();
            return Err(MalError::ReauthRequired);
        }
        Ok(resp)
    }

    pub async fn get_anime_status(&self, anime_id: u64) -> Result<AnimeStatus, MalError> {
        let url = format!("{}/anime/{anime_id}", self.api_base);
        let resp = self
            .send_authed(|t| {
                self.http
                    .get(&url)
                    .bearer_auth(t)
                    .query(&[("fields", "num_episodes,my_list_status")])
            })
            .await?;
        if !resp.status().is_success() {
            return Err(oauth::status_error(resp).await);
        }
        resp.json()
            .await
            .map_err(|_| MalError::Parse("invalid anime response".into()))
    }

    /// Returns `None` without contacting MAL when there is nothing to update.
    pub async fn update_my_list_status(
        &self,
        anime_id: u64,
        num_watched_episodes: Option<u32>,
        status: Option<MalStatus>,
    ) -> Result<Option<MyListStatus>, MalError> {
        let mut form: Vec<(&str, String)> = Vec::new();
        if let Some(s) = status {
            form.push(("status", s.as_str().to_string()));
        }
        if let Some(n) = num_watched_episodes {
            form.push(("num_watched_episodes", n.to_string()));
        }
        if form.is_empty() {
            return Ok(None);
        }
        let url = format!("{}/anime/{anime_id}/my_list_status", self.api_base);
        let resp = self
            .send_authed(|t| self.http.patch(&url).bearer_auth(t).form(&form))
            .await?;
        if !resp.status().is_success() {
            return Err(oauth::status_error(resp).await);
        }
        resp.json()
            .await
            .map(Some)
            .map_err(|_| MalError::Parse("invalid my_list_status response".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mal::test_server::{http, serve};
    use crate::secrets::InMemorySecretStore;

    const NOW: u64 = 1_700_000_000;
    const LIST_STATUS: &str = r#"{"status":"watching","score":0,"num_episodes_watched":3,"is_rewatching":false,"updated_at":"2026-01-01T00:00:00+00:00"}"#;
    const REFRESHED: &str =
        r#"{"token_type":"Bearer","expires_in":2678400,"access_token":"NEW","refresh_token":"R2"}"#;

    fn store_with(token: &Token) -> Arc<InMemorySecretStore> {
        let s = Arc::new(InMemorySecretStore::default());
        s.set(SecretKey::MalToken, &serde_json::to_string(token).unwrap())
            .unwrap();
        s
    }

    fn token(expires_at: u64) -> Token {
        Token {
            access_token: "OLD".into(),
            refresh_token: "R1".into(),
            token_type: "Bearer".into(),
            expires_at,
        }
    }

    fn client(base: &str, secrets: Arc<InMemorySecretStore>) -> MalClient {
        let oauth = OAuthConfig {
            token_url: format!("{base}/v1/oauth2/token"),
            ..OAuthConfig::default()
        };
        MalClient::with_endpoints(
            http(),
            format!("{base}/v2"),
            oauth,
            secrets,
            Arc::new(|| NOW),
        )
    }

    #[test]
    fn status_logic_and_serde() {
        assert_eq!(status_for_episode(0, 12), None);
        assert_eq!(status_for_episode(5, 12), Some(MalStatus::Watching));
        assert_eq!(status_for_episode(12, 12), Some(MalStatus::Completed));
        assert_eq!(status_for_episode(3, 0), Some(MalStatus::Watching));
        assert_eq!(
            serde_json::to_string(&MalStatus::PlanToWatch).unwrap(),
            "\"plan_to_watch\""
        );
        assert_eq!(MalStatus::OnHold.as_str(), "on_hold");
    }

    #[tokio::test]
    async fn update_sends_form_with_bearer() {
        let (base, log) = serve(vec![(200, LIST_STATUS)]).await;
        let c = client(&base, store_with(&token(NOW + 100)));
        let r = c
            .update_my_list_status(21, Some(3), Some(MalStatus::Watching))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(r.num_episodes_watched, 3);
        assert_eq!(r.status, Some(MalStatus::Watching));
        let req = log.lock().unwrap()[0].clone();
        assert_eq!(req.method, "PATCH");
        assert_eq!(req.path, "/v2/anime/21/my_list_status");
        assert_eq!(req.header("authorization"), Some("Bearer OLD"));
        assert_eq!(req.form_value("status").as_deref(), Some("watching"));
        assert_eq!(req.form_value("num_watched_episodes").as_deref(), Some("3"));
    }

    #[tokio::test]
    async fn nothing_to_send_skips_request() {
        let (base, log) = serve(vec![]).await;
        let c = client(&base, store_with(&token(NOW + 100)));
        assert_eq!(c.update_my_list_status(1, None, None).await, Ok(None));
        assert!(log.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn unauthorized_refreshes_once_and_retries() {
        let (base, log) = serve(vec![
            (401, r#"{"error":"invalid_token"}"#),
            (200, REFRESHED),
            (200, LIST_STATUS),
        ])
        .await;
        let secrets = store_with(&token(NOW + 100));
        let c = client(&base, secrets.clone());
        assert!(c
            .update_my_list_status(1, Some(3), None)
            .await
            .unwrap()
            .is_some());
        let reqs = log.lock().unwrap().clone();
        assert_eq!(reqs.len(), 3);
        assert_eq!(reqs[1].path, "/v1/oauth2/token");
        assert_eq!(reqs[1].form_value("refresh_token").as_deref(), Some("R1"));
        assert_eq!(reqs[2].header("authorization"), Some("Bearer NEW"));
        let stored: Token =
            serde_json::from_str(&secrets.get(SecretKey::MalToken).unwrap().unwrap()).unwrap();
        assert_eq!(stored.access_token, "NEW");
        assert_eq!(stored.expires_at, NOW + 2_678_400 - 60);
    }

    #[tokio::test]
    async fn expired_token_refreshes_before_request() {
        let (base, log) = serve(vec![
            (200, REFRESHED),
            (200, r#"{"id":1,"title":"X","num_episodes":12}"#),
        ])
        .await;
        let c = client(&base, store_with(&token(NOW)));
        let a = c.get_anime_status(1).await.unwrap();
        assert_eq!(a.num_episodes, 12);
        assert_eq!(a.my_list_status, None);
        let reqs = log.lock().unwrap().clone();
        assert_eq!(
            reqs[0].form_value("grant_type").as_deref(),
            Some("refresh_token")
        );
        assert_eq!(reqs[1].header("authorization"), Some("Bearer NEW"));
        assert!(reqs[1].path.starts_with("/v2/anime/1?fields=num_episodes"));
    }

    #[tokio::test]
    async fn invalid_grant_requires_reauth_and_deletes_token() {
        let (base, _log) = serve(vec![
            (401, r#"{"error":"invalid_token"}"#),
            (400, r#"{"error":"invalid_grant"}"#),
        ])
        .await;
        let secrets = store_with(&token(NOW + 100));
        let c = client(&base, secrets.clone());
        assert_eq!(
            c.update_my_list_status(1, Some(1), None).await,
            Err(MalError::ReauthRequired)
        );
        assert_eq!(secrets.get(SecretKey::MalToken), Ok(None));
        assert!(!c.is_authenticated().await);
    }

    #[tokio::test]
    async fn persistent_unauthorized_after_refresh_requires_reauth() {
        let (base, log) = serve(vec![
            (401, r#"{"error":"invalid_token"}"#),
            (200, REFRESHED),
            (401, r#"{"error":"invalid_token"}"#),
        ])
        .await;
        let secrets = store_with(&token(NOW + 100));
        let c = client(&base, secrets.clone());
        assert_eq!(
            c.update_my_list_status(1, Some(1), None).await,
            Err(MalError::ReauthRequired)
        );
        assert_eq!(log.lock().unwrap().len(), 3);
        assert_eq!(secrets.get(SecretKey::MalToken), Ok(None));
        assert!(!c.is_authenticated().await);
    }

    #[tokio::test]
    async fn long_token_survives_restart_with_chunked_store() {
        use crate::secrets::{ChunkedSecretStore, LimitedRawStore};
        let store: Arc<dyn SecretStore> =
            Arc::new(ChunkedSecretStore::new(LimitedRawStore::new(1280)));
        let long = Token {
            access_token: "A".repeat(1100),
            refresh_token: "R".repeat(1100),
            token_type: "Bearer".into(),
            expires_at: NOW + 100,
        };
        MalClient::new(store.clone()).persist(&long);
        let restarted = MalClient::new(store);
        assert!(restarted.is_authenticated().await);
        assert_eq!(
            restarted.token.lock().await.as_ref().unwrap().access_token,
            long.access_token
        );
    }

    #[tokio::test]
    async fn no_token_is_not_authenticated() {
        let (base, _log) = serve(vec![]).await;
        let c = client(&base, Arc::new(InMemorySecretStore::default()));
        assert_eq!(
            c.update_my_list_status(1, Some(1), None).await,
            Err(MalError::NotAuthenticated)
        );
    }
}
