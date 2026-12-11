//! OAuth2 authorization code flow with plain PKCE (the only method MyAnimeList supports).

use std::future::Future;
use std::time::Duration;

use rand::RngExt;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::MalError;

pub const CLIENT_ID: &str = "79e6a0750d4f7bad13cc6a9f73f7fc55";
pub const REDIRECT_URI: &str = "http://127.0.0.1:44335";
pub const AUTHORIZE_URL: &str = "https://myanimelist.net/v1/oauth2/authorize";
pub const TOKEN_URL: &str = "https://myanimelist.net/v1/oauth2/token";
pub const CALLBACK_TIMEOUT: Duration = Duration::from_secs(300);
/// Tokens are treated as expired this long before their real expiry.
pub const EXPIRY_SKEW_SECS: u64 = 60;

const UNRESERVED: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~";
const MAX_REQUEST_HEAD: usize = 16 * 1024;

/// Opens a URL in the user's browser (e.g. via tauri-plugin-opener).
pub trait UrlOpener: Send + Sync {
    fn open(&self, url: &str) -> Result<(), String>;
}

impl<F: Fn(&str) -> Result<(), String> + Send + Sync> UrlOpener for F {
    fn open(&self, url: &str) -> Result<(), String> {
        self(url)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OAuthConfig {
    pub client_id: String,
    pub redirect_uri: String,
    pub authorize_url: String,
    pub token_url: String,
    pub callback_timeout: Duration,
}

impl Default for OAuthConfig {
    fn default() -> Self {
        Self {
            client_id: CLIENT_ID.to_string(),
            redirect_uri: REDIRECT_URI.to_string(),
            authorize_url: AUTHORIZE_URL.to_string(),
            token_url: TOKEN_URL.to_string(),
            callback_timeout: CALLBACK_TIMEOUT,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Token {
    pub access_token: String,
    pub refresh_token: String,
    pub token_type: String,
    /// Unix seconds, already reduced by [`EXPIRY_SKEW_SECS`].
    pub expires_at: u64,
}

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Token")
            .field("access_token", &"***")
            .field("refresh_token", &"***")
            .field("token_type", &self.token_type)
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

impl Token {
    /// `previous_refresh` is kept if the response omits a refresh token.
    pub fn from_response(resp: TokenResponse, now: u64, previous_refresh: Option<&str>) -> Self {
        Self {
            access_token: resp.access_token,
            refresh_token: resp
                .refresh_token
                .or_else(|| previous_refresh.map(str::to_string))
                .unwrap_or_default(),
            token_type: resp.token_type,
            expires_at: now
                .saturating_add(resp.expires_in)
                .saturating_sub(EXPIRY_SKEW_SECS),
        }
    }

    pub fn is_expired(&self, now: u64) -> bool {
        now >= self.expires_at
    }
}

#[derive(Clone, Deserialize)]
pub struct TokenResponse {
    #[serde(default = "bearer")]
    pub token_type: String,
    /// Seconds.
    pub expires_in: u64,
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
}

fn bearer() -> String {
    "Bearer".to_string()
}

fn random_unreserved(len: usize) -> String {
    let mut rng = rand::rng();
    (0..len)
        .map(|_| char::from(UNRESERVED[rng.random_range(0..UNRESERVED.len())]))
        .collect()
}

/// 128-char PKCE verifier; with the `plain` method it is also the challenge.
pub fn generate_code_verifier() -> String {
    random_unreserved(128)
}

pub fn generate_state() -> String {
    random_unreserved(32)
}

pub fn build_authorize_url(
    cfg: &OAuthConfig,
    verifier: &str,
    state: &str,
) -> Result<String, MalError> {
    let url = reqwest::Url::parse_with_params(
        &cfg.authorize_url,
        &[
            ("response_type", "code"),
            ("client_id", cfg.client_id.as_str()),
            ("code_challenge", verifier),
            ("code_challenge_method", "plain"),
            ("redirect_uri", cfg.redirect_uri.as_str()),
            ("state", state),
        ],
    )
    .map_err(|e| MalError::Parse(format!("invalid authorize URL: {e}")))?;
    Ok(url.into())
}

#[derive(Debug, PartialEq, Eq)]
pub enum Callback {
    Code {
        code: String,
        state: String,
    },
    Error {
        error: String,
        state: Option<String>,
    },
    /// Unrelated request (e.g. `/favicon.ico`).
    Ignore,
}

/// Parses the request target (`/?code=..&state=..`) of the redirect.
pub fn parse_callback_target(target: &str) -> Callback {
    let Ok(url) = reqwest::Url::parse("http://127.0.0.1").and_then(|b| b.join(target)) else {
        return Callback::Ignore;
    };
    let mut code = None;
    let mut state = None;
    let mut error = None;
    for (k, v) in url.query_pairs() {
        match k.as_ref() {
            "code" => code = Some(v.into_owned()),
            "state" => state = Some(v.into_owned()),
            "error" => error = Some(v.into_owned()),
            _ => {}
        }
    }
    match (code, error, state) {
        (_, Some(error), state) => Callback::Error { error, state },
        (Some(code), None, Some(state)) => Callback::Code { code, state },
        _ => Callback::Ignore,
    }
}

const PAGE_OK: &str = "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>AutoSorter</title></head><body style=\"font-family:sans-serif\"><h1>Login complete</h1><p>You can close this window and return to AutoSorter.</p></body></html>";
const PAGE_ERROR: &str = "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>AutoSorter</title></head><body style=\"font-family:sans-serif\"><h1>Login failed</h1><p>You can close this window and try again in AutoSorter.</p></body></html>";

async fn respond(stream: &mut TcpStream, status: &str, body: &str) {
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes()).await;
    let _ = stream.shutdown().await;
}

async fn read_request_target(stream: &mut TcpStream) -> Option<String> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 2048];
    let read = async {
        loop {
            let n = stream.read(&mut chunk).await.ok()?;
            if n == 0 {
                return None;
            }
            buf.extend_from_slice(&chunk[..n]);
            if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.len() > MAX_REQUEST_HEAD {
                return Some(());
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(10), read)
        .await
        .ok()??;
    let head = String::from_utf8_lossy(&buf);
    let mut parts = head.lines().next()?.split(' ');
    let method = parts.next()?;
    let target = parts.next()?;
    (method == "GET").then(|| target.to_string())
}

/// Accepts connections until the redirect arrives; returns the authorization code.
pub async fn wait_for_callback(
    listener: &TcpListener,
    expected_state: &str,
) -> Result<String, MalError> {
    loop {
        let (mut stream, _) = listener
            .accept()
            .await
            .map_err(|e| MalError::Io(e.to_string()))?;
        let Some(target) = read_request_target(&mut stream).await else {
            continue;
        };
        match parse_callback_target(&target) {
            Callback::Ignore => respond(&mut stream, "404 Not Found", "").await,
            Callback::Error { error, state } => {
                respond(&mut stream, "400 Bad Request", PAGE_ERROR).await;
                if state.as_deref() != Some(expected_state) {
                    return Err(MalError::StateMismatch);
                }
                return Err(MalError::AuthorizationDenied(error));
            }
            Callback::Code { code, state } => {
                if state != expected_state {
                    respond(&mut stream, "400 Bad Request", PAGE_ERROR).await;
                    return Err(MalError::StateMismatch);
                }
                respond(&mut stream, "200 OK", PAGE_OK).await;
                return Ok(code);
            }
        }
    }
}

/// Binds the loopback listener for `cfg.redirect_uri`.
pub async fn bind_redirect_listener(cfg: &OAuthConfig) -> Result<TcpListener, MalError> {
    let url = reqwest::Url::parse(&cfg.redirect_uri)
        .map_err(|e| MalError::Parse(format!("invalid redirect URI: {e}")))?;
    let host = url
        .host_str()
        .ok_or_else(|| MalError::Parse("redirect URI has no host".into()))?;
    let port = url
        .port_or_known_default()
        .ok_or_else(|| MalError::Parse("redirect URI has no port".into()))?;
    TcpListener::bind((host, port))
        .await
        .map_err(|e| MalError::Io(e.to_string()))
}

/// Full interactive flow using an already bound listener. `cancel` resolving aborts the flow.
pub async fn authorize_with_listener(
    http: &reqwest::Client,
    cfg: &OAuthConfig,
    listener: TcpListener,
    opener: &dyn UrlOpener,
    cancel: impl Future<Output = ()>,
) -> Result<TokenResponse, MalError> {
    let verifier = generate_code_verifier();
    let state = generate_state();
    let url = build_authorize_url(cfg, &verifier, &state)?;
    opener.open(&url).map_err(MalError::Opener)?;
    let code = tokio::select! {
        r = tokio::time::timeout(cfg.callback_timeout, wait_for_callback(&listener, &state)) => {
            r.map_err(|_| MalError::CallbackTimeout)??
        }
        () = cancel => return Err(MalError::Cancelled),
    };
    drop(listener);
    exchange_code(http, cfg, &code, &verifier).await
}

pub async fn exchange_code(
    http: &reqwest::Client,
    cfg: &OAuthConfig,
    code: &str,
    verifier: &str,
) -> Result<TokenResponse, MalError> {
    let resp = http
        .post(&cfg.token_url)
        .form(&[
            ("client_id", cfg.client_id.as_str()),
            ("grant_type", "authorization_code"),
            ("code", code),
            ("code_verifier", verifier),
            ("redirect_uri", cfg.redirect_uri.as_str()),
        ])
        .send()
        .await?;
    token_response(resp, false).await
}

/// 400/401 (e.g. `invalid_grant`) yield [`MalError::ReauthRequired`].
pub async fn refresh_token(
    http: &reqwest::Client,
    cfg: &OAuthConfig,
    refresh_token: &str,
) -> Result<TokenResponse, MalError> {
    let resp = http
        .post(&cfg.token_url)
        .form(&[
            ("client_id", cfg.client_id.as_str()),
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
        ])
        .send()
        .await?;
    token_response(resp, true).await
}

async fn token_response(
    resp: reqwest::Response,
    is_refresh: bool,
) -> Result<TokenResponse, MalError> {
    let status = resp.status();
    if is_refresh && (status.as_u16() == 400 || status.as_u16() == 401) {
        return Err(MalError::ReauthRequired);
    }
    if !status.is_success() {
        return Err(status_error(resp).await);
    }
    resp.json::<TokenResponse>()
        .await
        .map_err(|_| MalError::Parse("invalid token response".into()))
}

/// Error with a short excerpt of MAL's error message (never includes request data).
pub(crate) async fn status_error(resp: reqwest::Response) -> MalError {
    let status = resp.status().as_u16();
    let body = resp.text().await.unwrap_or_default();
    let message = serde_json::from_str::<serde_json::Value>(&body)
        .ok()
        .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_string))
        .unwrap_or_default();
    MalError::Status {
        status,
        message: message.chars().take(100).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mal::test_server::{http, serve};

    fn test_cfg(base: &str, redirect: &str) -> OAuthConfig {
        OAuthConfig {
            token_url: format!("{base}/v1/oauth2/token"),
            redirect_uri: redirect.to_string(),
            callback_timeout: Duration::from_secs(5),
            ..OAuthConfig::default()
        }
    }

    #[test]
    fn verifier_and_state_charset() {
        let v = generate_code_verifier();
        assert_eq!(v.len(), 128);
        assert!(v.bytes().all(|b| UNRESERVED.contains(&b)));
        assert_ne!(generate_state(), generate_state());
    }

    #[test]
    fn authorize_url_contents() {
        let url = build_authorize_url(&OAuthConfig::default(), "verif-._~", "st8").unwrap();
        let parsed = reqwest::Url::parse(&url).unwrap();
        assert_eq!(parsed.host_str(), Some("myanimelist.net"));
        assert_eq!(parsed.path(), "/v1/oauth2/authorize");
        let q: Vec<(String, String)> = parsed
            .query_pairs()
            .map(|(k, v)| (k.into(), v.into()))
            .collect();
        let get = |k: &str| q.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str());
        assert_eq!(get("response_type"), Some("code"));
        assert_eq!(get("client_id"), Some(CLIENT_ID));
        assert_eq!(get("code_challenge"), Some("verif-._~"));
        assert_eq!(get("code_challenge_method"), Some("plain"));
        assert_eq!(get("redirect_uri"), Some("http://127.0.0.1:44335"));
        assert_eq!(get("state"), Some("st8"));
    }

    #[test]
    fn callback_target_parsing() {
        assert_eq!(
            parse_callback_target("/?code=abc%2F1&state=xyz"),
            Callback::Code {
                code: "abc/1".into(),
                state: "xyz".into()
            }
        );
        assert_eq!(
            parse_callback_target("/?error=access_denied&state=xyz"),
            Callback::Error {
                error: "access_denied".into(),
                state: Some("xyz".into())
            }
        );
        assert_eq!(parse_callback_target("/favicon.ico"), Callback::Ignore);
        assert_eq!(parse_callback_target("/?code=abc"), Callback::Ignore);
    }

    #[test]
    fn token_expiry_math() {
        let resp = TokenResponse {
            token_type: "Bearer".into(),
            expires_in: 2_678_400,
            access_token: "a".into(),
            refresh_token: Some("r".into()),
        };
        let t = Token::from_response(resp.clone(), 1_000_000, None);
        assert_eq!(t.expires_at, 1_000_000 + 2_678_400 - 60);
        assert!(!t.is_expired(1_000_000 + 2_678_400 - 61));
        assert!(t.is_expired(1_000_000 + 2_678_400 - 60));
        let mut r = resp;
        r.refresh_token = None;
        assert_eq!(Token::from_response(r, 0, Some("old")).refresh_token, "old");
        assert!(!format!("{t:?}").contains("\"a\""));
    }

    async fn get(addr: std::net::SocketAddr, target: &str) -> String {
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(format!("GET {target} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes())
            .await
            .unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).await.unwrap();
        out
    }

    #[tokio::test]
    async fn loopback_callback_returns_code() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let client = tokio::spawn(async move {
            let fav = get(addr, "/favicon.ico").await;
            let ok = get(addr, "/?code=the-code&state=good").await;
            (fav, ok)
        });
        let code = wait_for_callback(&listener, "good").await.unwrap();
        assert_eq!(code, "the-code");
        let (fav, ok) = client.await.unwrap();
        assert!(fav.starts_with("HTTP/1.1 404"));
        assert!(ok.starts_with("HTTP/1.1 200") && ok.contains("close this window"));
    }

    #[tokio::test]
    async fn loopback_callback_rejects_state_mismatch() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let client = tokio::spawn(async move { get(addr, "/?code=c&state=evil").await });
        assert_eq!(
            wait_for_callback(&listener, "good").await,
            Err(MalError::StateMismatch)
        );
        assert!(client.await.unwrap().starts_with("HTTP/1.1 400"));
    }

    #[tokio::test]
    async fn loopback_callback_denied() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { get(addr, "/?error=access_denied&state=good").await });
        assert_eq!(
            wait_for_callback(&listener, "good").await,
            Err(MalError::AuthorizationDenied("access_denied".into()))
        );
    }

    #[tokio::test]
    async fn authorize_flow_end_to_end() {
        let (base, log) = serve(vec![(
            200,
            r#"{"token_type":"Bearer","expires_in":3600,"access_token":"AT","refresh_token":"RT"}"#,
        )])
        .await;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let cfg = test_cfg(&base, &format!("http://{addr}"));
        let opener = move |url: &str| -> Result<(), String> {
            let parsed = reqwest::Url::parse(url).map_err(|e| e.to_string())?;
            let state = parsed
                .query_pairs()
                .find(|(k, _)| k == "state")
                .map(|(_, v)| v.into_owned())
                .ok_or("no state")?;
            tokio::spawn(async move { get(addr, &format!("/?code=CODE&state={state}")).await });
            Ok(())
        };
        let resp =
            authorize_with_listener(&http(), &cfg, listener, &opener, std::future::pending())
                .await
                .unwrap();
        assert_eq!(resp.access_token, "AT");
        let reqs = log.lock().unwrap().clone();
        assert_eq!(reqs.len(), 1);
        let r = &reqs[0];
        assert_eq!(r.method, "POST");
        assert_eq!(r.path, "/v1/oauth2/token");
        assert_eq!(r.form_value("client_id").as_deref(), Some(CLIENT_ID));
        assert_eq!(
            r.form_value("grant_type").as_deref(),
            Some("authorization_code")
        );
        assert_eq!(r.form_value("code").as_deref(), Some("CODE"));
        assert_eq!(r.form_value("code_verifier").map(|v| v.len()), Some(128));
        assert_eq!(r.form_value("redirect_uri"), Some(format!("http://{addr}")));
    }

    #[tokio::test]
    async fn authorize_timeout_and_cancel() {
        let opener = |_: &str| -> Result<(), String> { Ok(()) };
        let mut cfg = test_cfg("http://127.0.0.1:1", "http://127.0.0.1:1");
        cfg.callback_timeout = Duration::from_millis(20);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let r =
            authorize_with_listener(&http(), &cfg, listener, &opener, std::future::pending()).await;
        assert!(matches!(r, Err(MalError::CallbackTimeout)));

        cfg.callback_timeout = Duration::from_secs(60);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let r = authorize_with_listener(&http(), &cfg, listener, &opener, async {}).await;
        assert!(matches!(r, Err(MalError::Cancelled)));

        let failing = |_: &str| -> Result<(), String> { Err("no browser".into()) };
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let r = authorize_with_listener(&http(), &cfg, listener, &failing, std::future::pending())
            .await;
        assert!(matches!(r, Err(MalError::Opener(_))));
    }

    #[tokio::test]
    async fn refresh_request_fields_and_invalid_grant() {
        let (base, log) = serve(vec![
            (
                200,
                r#"{"token_type":"Bearer","expires_in":10,"access_token":"A2","refresh_token":"R2"}"#,
            ),
            (400, r#"{"error":"invalid_grant"}"#),
        ])
        .await;
        let cfg = test_cfg(&base, REDIRECT_URI);
        let r = refresh_token(&http(), &cfg, "R1").await.unwrap();
        assert_eq!(r.access_token, "A2");
        let req = log.lock().unwrap()[0].clone();
        let mut form = req.form();
        form.sort();
        assert_eq!(
            form,
            vec![
                ("client_id".into(), CLIENT_ID.into()),
                ("grant_type".into(), "refresh_token".into()),
                ("refresh_token".into(), "R1".into()),
            ]
        );
        assert_eq!(
            refresh_token(&http(), &cfg, "R2").await.err(),
            Some(MalError::ReauthRequired)
        );
    }
}
