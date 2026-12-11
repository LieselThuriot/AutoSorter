use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::net::UdpSocket;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use crate::secrets::{SecretKey, SecretStore};
use crate::settings::{AnimeState, Settings};

use super::protocol::{
    self, check_common_errors, code, parse_file, parse_mylist_add, parse_response, parse_session,
    Command, FileInfo, MyListAddOutcome, Response,
};
use super::rate_limit::{RateLimitConfig, RateLimiter};
use super::AniDbError;

const MAX_PACKET: usize = 1500;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AniDbTimings {
    pub response_timeout: Duration,
    /// First retry delay; doubled for each further retry.
    pub retry_backoff: Duration,
    pub max_retries: u32,
    pub rate_limit: RateLimitConfig,
}

impl Default for AniDbTimings {
    fn default() -> Self {
        Self {
            response_timeout: Duration::from_secs(15),
            retry_backoff: Duration::from_secs(5),
            max_retries: 3,
            rate_limit: RateLimitConfig::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AniDbConfig {
    pub server: String,
    pub port: u16,
    /// 0 = ephemeral.
    pub local_port: u16,
    pub client_name: String,
    pub client_version: u32,
    pub username: Option<String>,
    pub timings: AniDbTimings,
}

impl AniDbConfig {
    pub fn from_settings(settings: &Settings) -> Self {
        Self {
            server: settings.anidb_server.clone(),
            port: settings.anidb_port,
            local_port: settings.anidb_local_port,
            client_name: settings.anidb_client_name.clone(),
            client_version: settings.anidb_client_version,
            username: settings.anidb_username.clone(),
            timings: AniDbTimings::default(),
        }
    }
}

type Reply<T> = oneshot::Sender<Result<T, AniDbError>>;

enum Message {
    Request {
        cmd: Command,
        reply: Reply<Response>,
    },
    Login {
        reply: Reply<()>,
    },
    Shutdown {
        reply: oneshot::Sender<()>,
    },
}

/// Handle to the AniDB worker task. All requests share one socket and one rate limiter;
/// dropping a request future does not disturb other requests.
pub struct AniDbClient {
    tx: mpsc::Sender<Message>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl AniDbClient {
    pub async fn connect(
        config: AniDbConfig,
        secrets: Arc<dyn SecretStore>,
    ) -> Result<Self, AniDbError> {
        let socket = bind_socket(config.local_port).await?;
        socket
            .connect((config.server.as_str(), config.port))
            .await
            .map_err(|e| AniDbError::Io(e.to_string()))?;
        let (tx, rx) = mpsc::channel(64);
        let worker = Worker {
            socket,
            limiter: RateLimiter::new(config.timings.rate_limit),
            config,
            secrets,
            session: None,
            banned: None,
            next_tag: 0,
        };
        let handle = tokio::spawn(worker.run(rx));
        Ok(Self {
            tx,
            worker: Mutex::new(Some(handle)),
        })
    }

    async fn call<T>(&self, make: impl FnOnce(Reply<T>) -> Message) -> Result<T, AniDbError> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(make(reply))
            .await
            .map_err(|_| AniDbError::Shutdown)?;
        rx.await.map_err(|_| AniDbError::Shutdown)?
    }

    async fn request(&self, cmd: Command) -> Result<Response, AniDbError> {
        self.call(|reply| Message::Request { cmd, reply }).await
    }

    /// Authenticates now (otherwise done lazily on the first request needing a session).
    pub async fn login(&self) -> Result<(), AniDbError> {
        self.call(|reply| Message::Login { reply }).await
    }

    pub async fn ping(&self) -> Result<(), AniDbError> {
        let resp = self.request(Command::ping()).await?;
        if resp.code == code::PONG {
            Ok(())
        } else {
            Err(protocol::unexpected(&resp))
        }
    }

    pub async fn file_info(&self, size: u64, ed2k: &str) -> Result<FileInfo, AniDbError> {
        let resp = self.request(Command::file_by_hash(size, ed2k)).await?;
        parse_file(&resp)
    }

    /// Adds a file to MyList. With `update_existing`, a file already in MyList is re-sent with
    /// `edit=1` to update its viewed/state values.
    pub async fn mylist_add(
        &self,
        size: u64,
        ed2k: &str,
        state: AnimeState,
        viewed: bool,
        update_existing: bool,
    ) -> Result<MyListAddOutcome, AniDbError> {
        let resp = self
            .request(Command::mylist_add(size, ed2k, state.code(), viewed, false))
            .await?;
        let outcome = parse_mylist_add(&resp)?;
        if update_existing && matches!(outcome, MyListAddOutcome::AlreadyInList { .. }) {
            let resp = self
                .request(Command::mylist_add(size, ed2k, state.code(), viewed, true))
                .await?;
            return parse_mylist_add(&resp);
        }
        Ok(outcome)
    }

    /// Logs out (if logged in) and stops the worker. Further calls return `Shutdown`.
    pub async fn shutdown(&self) {
        let (reply, rx) = oneshot::channel();
        if self.tx.send(Message::Shutdown { reply }).await.is_ok() {
            let _ = rx.await;
        }
        let handle = self.worker.lock().ok().and_then(|mut h| h.take());
        if let Some(handle) = handle {
            let _ = handle.await;
        }
    }
}

async fn bind_socket(local_port: u16) -> Result<UdpSocket, AniDbError> {
    if local_port != 0 {
        match UdpSocket::bind(("0.0.0.0", local_port)).await {
            Ok(s) => return Ok(s),
            Err(e) => {
                tracing::warn!(port = local_port, error = %e, "AniDB local port unavailable, using an ephemeral port");
            }
        }
    }
    UdpSocket::bind(("0.0.0.0", 0))
        .await
        .map_err(|e| AniDbError::Io(e.to_string()))
}

struct Worker {
    socket: UdpSocket,
    limiter: RateLimiter,
    config: AniDbConfig,
    secrets: Arc<dyn SecretStore>,
    session: Option<String>,
    banned: Option<String>,
    next_tag: u64,
}

impl Worker {
    async fn run(mut self, mut rx: mpsc::Receiver<Message>) {
        while let Some(msg) = rx.recv().await {
            match msg {
                Message::Request { cmd, reply } => {
                    // The caller gave up before we started; skip without touching the socket.
                    if reply.is_closed() {
                        continue;
                    }
                    let result = self.execute(&cmd).await;
                    let _ = reply.send(result);
                }
                Message::Login { reply } => {
                    if reply.is_closed() {
                        continue;
                    }
                    let result = self.authenticate().await;
                    let _ = reply.send(result);
                }
                Message::Shutdown { reply } => {
                    self.logout().await;
                    let _ = reply.send(());
                    return;
                }
            }
        }
        self.logout().await;
    }

    async fn logout(&mut self) {
        if self.session.is_some() && self.banned.is_none() {
            if let Err(e) = self.exchange(&Command::logout()).await {
                tracing::debug!(error = %e, "AniDB logout failed");
            }
        }
        self.session = None;
    }

    async fn authenticate(&mut self) -> Result<(), AniDbError> {
        let user = self
            .config
            .username
            .clone()
            .filter(|u| !u.is_empty())
            .ok_or(AniDbError::MissingUsername)?;
        let pass = self
            .secrets
            .get(SecretKey::AnidbPassword)
            .map_err(|e| AniDbError::Secret(e.to_string()))?
            .filter(|p| !p.is_empty())
            .ok_or(AniDbError::MissingPassword)?;
        let cmd = Command::auth(
            &user,
            &pass,
            &self.config.client_name,
            self.config.client_version,
        );
        let resp = self.exchange(&cmd).await?;
        match resp.code {
            code::LOGIN_ACCEPTED | code::LOGIN_ACCEPTED_NEW_VERSION => {
                if resp.code == code::LOGIN_ACCEPTED_NEW_VERSION {
                    tracing::info!("AniDB reports a newer client version is available");
                }
                self.session = Some(parse_session(&resp)?);
                tracing::debug!("AniDB login accepted");
                Ok(())
            }
            _ => Err(protocol::unexpected(&resp)),
        }
    }

    /// Runs a command, authenticating first if needed and re-authenticating once on 501/506.
    async fn execute(&mut self, cmd: &Command) -> Result<Response, AniDbError> {
        let mut reauthenticated = false;
        loop {
            if cmd.requires_session && self.session.is_none() {
                self.authenticate().await?;
            }
            let resp = self.exchange(cmd).await?;
            let session_lost = matches!(
                resp.code,
                code::LOGIN_FIRST | code::INVALID_SESSION | code::NOT_LOGGED_IN
            );
            if !session_lost {
                return Ok(resp);
            }
            self.session = None;
            if !cmd.requires_session || reauthenticated {
                return Err(AniDbError::InvalidSession);
            }
            tracing::debug!(code = resp.code, "AniDB session lost, re-authenticating");
            reauthenticated = true;
        }
    }

    /// One logical request with retry on timeouts / 6xx and common error mapping.
    async fn exchange(&mut self, cmd: &Command) -> Result<Response, AniDbError> {
        let timings = self.config.timings.clone();
        let mut attempt = 0u32;
        loop {
            if let Some(reason) = &self.banned {
                return Err(AniDbError::Banned(reason.clone()));
            }
            let result = self.send_once(cmd).await;
            let retryable = match &result {
                Err(AniDbError::Timeout) => true,
                Ok(r) => (600..700).contains(&r.code),
                Err(_) => false,
            };
            if retryable && attempt < timings.max_retries {
                let delay = timings
                    .retry_backoff
                    .saturating_mul(1u32 << attempt.min(16));
                attempt += 1;
                tracing::debug!(attempt, ?delay, "retrying AniDB request");
                tokio::time::sleep(delay).await;
                continue;
            }
            let resp = result?;
            if let Err(e) = check_common_errors(&resp) {
                match &e {
                    AniDbError::Banned(reason) | AniDbError::ClientBanned(reason) => {
                        tracing::error!(%reason, "AniDB ban received, stopping all requests");
                        self.banned = Some(reason.clone());
                        self.session = None;
                    }
                    _ => {}
                }
                return Err(e);
            }
            return Ok(resp);
        }
    }

    async fn send_once(&mut self, cmd: &Command) -> Result<Response, AniDbError> {
        let wait = self.limiter.delay(Instant::now());
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
        self.next_tag += 1;
        let tag = format!("t{}", self.next_tag);
        let wire = cmd.encode(self.session.as_deref(), &tag);
        tracing::debug!(request = %cmd.redacted(), %tag, "AniDB send");
        self.socket
            .send(wire.as_bytes())
            .await
            .map_err(|e| AniDbError::Io(e.to_string()))?;
        drop(wire);
        self.limiter.record(Instant::now());

        let timeout = self.config.timings.response_timeout;
        match tokio::time::timeout(timeout, self.receive(&tag)).await {
            Ok(r) => r,
            Err(_) => Err(AniDbError::Timeout),
        }
    }

    async fn receive(&self, tag: &str) -> Result<Response, AniDbError> {
        let mut buf = [0u8; MAX_PACKET];
        loop {
            let n = match self.socket.recv(&mut buf).await {
                Ok(n) => n,
                // Windows reports ICMP port-unreachable on connected UDP sockets; keep waiting.
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => continue,
                Err(e) => return Err(AniDbError::Io(e.to_string())),
            };
            let text = String::from_utf8_lossy(&buf[..n]);
            let resp = match parse_response(&text) {
                Ok(r) => r,
                Err(e) => {
                    tracing::warn!(error = %e, "ignoring malformed AniDB packet");
                    continue;
                }
            };
            match resp.tag.as_deref() {
                Some(t) if t == tag => return Ok(resp),
                // Untagged server/global errors (5xx/6xx) refer to the in-flight request.
                None if (500..700).contains(&resp.code) => return Ok(resp),
                None => {
                    tracing::debug!(code = resp.code, "ignoring untagged AniDB response");
                }
                Some(other) => {
                    tracing::debug!(tag = other, "ignoring AniDB response with stale tag");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::InMemorySecretStore;
    use std::net::SocketAddr;

    type Script = Box<dyn FnMut(&str, &str) -> Vec<String> + Send>;

    /// Mock AniDB server: `script(command, tag)` returns packets to send back.
    async fn mock_server(mut script: Script) -> (SocketAddr, Arc<Mutex<Vec<String>>>) {
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let addr = socket.local_addr().unwrap();
        let log = Arc::new(Mutex::new(Vec::new()));
        let log2 = log.clone();
        tokio::spawn(async move {
            let mut buf = [0u8; 2048];
            loop {
                let Ok((n, peer)) = socket.recv_from(&mut buf).await else {
                    return;
                };
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                log2.lock().unwrap().push(req.clone());
                let name = req.split(' ').next().unwrap_or_default().to_string();
                let tag = req
                    .split(['&', ' '])
                    .find_map(|p| p.strip_prefix("tag="))
                    .unwrap_or_default()
                    .to_string();
                for packet in script(&name, &tag) {
                    let _ = socket.send_to(packet.as_bytes(), peer).await;
                }
            }
        });
        (addr, log)
    }

    fn fast_config(addr: SocketAddr) -> AniDbConfig {
        AniDbConfig {
            server: addr.ip().to_string(),
            port: addr.port(),
            local_port: 0,
            client_name: "anidbmini".into(),
            client_version: 1,
            username: Some("user".into()),
            timings: AniDbTimings {
                response_timeout: Duration::from_millis(300),
                retry_backoff: Duration::from_millis(1),
                max_retries: 3,
                rate_limit: RateLimitConfig {
                    short_interval: Duration::from_millis(1),
                    long_interval: Duration::from_millis(2),
                    burst: 5,
                    reset_after: Duration::from_secs(60),
                },
            },
        }
    }

    fn secrets() -> Arc<dyn SecretStore> {
        let s = InMemorySecretStore::default();
        s.set(SecretKey::AnidbPassword, "hunter2").unwrap();
        Arc::new(s)
    }

    const FILE_DATA: &str = "312498|4688|69260|4243|0|DVD|AAC|H264/AVC|1280x720|1440|0|||0|26|26|2008|TV Series|Toradora!|とらドラ！|Toradora!|01|Tiger and Dragon|||Frostii|Frostii";

    async fn client(script: Script) -> (AniDbClient, Arc<Mutex<Vec<String>>>) {
        let (addr, log) = mock_server(script).await;
        let c = AniDbClient::connect(fast_config(addr), secrets())
            .await
            .unwrap();
        (c, log)
    }

    fn names(log: &Arc<Mutex<Vec<String>>>) -> Vec<String> {
        log.lock()
            .unwrap()
            .iter()
            .map(|r| r.split(' ').next().unwrap().to_string())
            .collect()
    }

    #[tokio::test]
    async fn file_info_authenticates_and_uses_session() {
        let (c, log) = client(Box::new(|name, tag| match name {
            "AUTH" => vec![format!("{tag} 200 sEss1 LOGIN ACCEPTED")],
            "FILE" => vec![format!("{tag} 220 FILE\n{FILE_DATA}")],
            "LOGOUT" => vec![format!("{tag} 203 LOGGED OUT")],
            _ => vec![],
        }))
        .await;
        let f = c.file_info(42, "ABCDEF").await.unwrap();
        assert_eq!(f.romaji_name, "Toradora!");
        c.shutdown().await;
        let reqs = log.lock().unwrap().clone();
        assert_eq!(names(&log), vec!["AUTH", "FILE", "LOGOUT"]);
        assert!(reqs[0].contains("pass=hunter2&protover=3&client=anidbmini&clientver=1&enc=UTF8"));
        assert!(reqs[1].contains("size=42&ed2k=abcdef") && reqs[1].contains("s=sEss1"));
        assert!(reqs[2].contains("s=sEss1"));
        assert_eq!(c.ping().await, Err(AniDbError::Shutdown));
    }

    #[tokio::test]
    async fn reauthenticates_once_on_invalid_session() {
        let mut auths = 0;
        let mut files = 0;
        let (c, log) = client(Box::new(move |name, tag| match name {
            "AUTH" => {
                auths += 1;
                vec![format!("{tag} 200 s{auths} LOGIN ACCEPTED")]
            }
            "FILE" => {
                files += 1;
                if files == 1 {
                    vec![format!("{tag} 506 INVALID SESSION")]
                } else {
                    vec![format!("{tag} 220 FILE\n{FILE_DATA}")]
                }
            }
            _ => vec![],
        }))
        .await;
        assert!(c.file_info(1, "aa").await.is_ok());
        assert_eq!(names(&log), vec!["AUTH", "FILE", "AUTH", "FILE"]);
        assert!(log.lock().unwrap()[3].contains("s=s2"));
    }

    #[tokio::test]
    async fn persistent_invalid_session_gives_up() {
        let (c, log) = client(Box::new(|name, tag| match name {
            "AUTH" => vec![format!("{tag} 200 s LOGIN ACCEPTED")],
            _ => vec![format!("{tag} 501 LOGIN FIRST")],
        }))
        .await;
        assert_eq!(c.file_info(1, "aa").await, Err(AniDbError::InvalidSession));
        assert_eq!(names(&log).len(), 4);
    }

    #[tokio::test]
    async fn ignores_mismatched_tags() {
        let (c, _log) = client(Box::new(|name, tag| match name {
            "PING" => vec![
                "t999 220 FILE\nstale".to_string(),
                format!("{tag} 300 PONG"),
            ],
            _ => vec![],
        }))
        .await;
        assert_eq!(c.ping().await, Ok(()));
    }

    #[tokio::test]
    async fn untagged_replies_only_accepted_for_errors() {
        let (c, _log) = client(Box::new(|name, tag| match name {
            "PING" => vec!["300 PONG".to_string(), format!("{tag} 300 PONG")],
            "AUTH" => vec!["555 BANNED\nflood".to_string()],
            _ => vec![],
        }))
        .await;
        // The untagged 300 is ignored; the tagged reply completes the request.
        assert_eq!(c.ping().await, Ok(()));
        // An untagged 555 applies to the in-flight request.
        assert_eq!(c.login().await, Err(AniDbError::Banned("flood".into())));
    }

    #[tokio::test]
    async fn login_failed() {
        let (c, _log) = client(Box::new(|_, tag| vec![format!("{tag} 500 LOGIN FAILED")])).await;
        let err = c.file_info(1, "aa").await.unwrap_err();
        assert_eq!(err, AniDbError::AuthFailed);
        assert!(!err.to_string().contains("hunter2"));
    }

    #[tokio::test]
    async fn banned_stops_further_requests() {
        let (c, log) = client(Box::new(|name, tag| match name {
            "AUTH" => vec![format!("{tag} 555 BANNED\nflood")],
            _ => vec![format!("{tag} 300 PONG")],
        }))
        .await;
        assert_eq!(c.login().await, Err(AniDbError::Banned("flood".into())));
        assert_eq!(c.ping().await, Err(AniDbError::Banned("flood".into())));
        assert_eq!(names(&log), vec!["AUTH"]);
    }

    #[tokio::test]
    async fn retries_after_timeout_and_server_error() {
        let mut pings = 0;
        let (c, log) = client(Box::new(move |_, tag| {
            pings += 1;
            match pings {
                1 => vec![],
                2 => vec!["602 SERVER BUSY".to_string()],
                _ => vec![format!("{tag} 300 PONG")],
            }
        }))
        .await;
        assert_eq!(c.ping().await, Ok(()));
        assert_eq!(names(&log).len(), 3);
    }

    #[tokio::test]
    async fn gives_up_after_max_retries() {
        let (c, log) = client(Box::new(|_, _| vec![])).await;
        assert_eq!(c.ping().await, Err(AniDbError::Timeout));
        assert_eq!(names(&log).len(), 4);
    }

    #[tokio::test]
    async fn mylist_add_existing_with_update() {
        let mut adds = 0;
        let (c, log) = client(Box::new(move |name, tag| match name {
            "AUTH" => vec![format!("{tag} 200 s LOGIN ACCEPTED")],
            "MYLISTADD" => {
                adds += 1;
                if adds <= 2 {
                    vec![format!(
                        "{tag} 310 FILE ALREADY IN MYLIST\n5|1|2|3|4|0|1|0||||"
                    )]
                } else {
                    vec![format!("{tag} 311 MYLIST ENTRY EDITED\n1")]
                }
            }
            _ => vec![],
        }))
        .await;
        let out = c
            .mylist_add(1, "aa", AnimeState::Internal, true, false)
            .await;
        assert_eq!(out, Ok(MyListAddOutcome::AlreadyInList { lid: Some(5) }));
        let out = c
            .mylist_add(1, "aa", AnimeState::External, true, true)
            .await;
        assert_eq!(out, Ok(MyListAddOutcome::Updated));
        let reqs = log.lock().unwrap().clone();
        assert!(reqs[1].contains("state=1&viewed=1&edit=0"));
        assert!(reqs[3].contains("state=2&viewed=1&edit=1"));
    }

    #[tokio::test]
    async fn mylist_add_not_found() {
        let (c, _log) = client(Box::new(|name, tag| match name {
            "AUTH" => vec![format!("{tag} 200 s LOGIN ACCEPTED")],
            _ => vec![format!("{tag} 320 NO SUCH FILE")],
        }))
        .await;
        let out = c
            .mylist_add(1, "aa", AnimeState::Internal, false, false)
            .await;
        assert_eq!(out, Err(AniDbError::NotFound));
    }

    #[tokio::test]
    async fn cancelled_request_does_not_desync() {
        let mut pings = 0;
        let (c, _log) = client(Box::new(move |_, tag| {
            pings += 1;
            if pings == 1 {
                // First attempt goes unanswered; the caller gives up meanwhile.
                return vec![];
            }
            vec![format!("{tag} 300 PONG")]
        }))
        .await;
        let first = tokio::time::timeout(Duration::from_millis(5), c.ping()).await;
        assert!(first.is_err());
        assert_eq!(c.ping().await, Ok(()));
        assert_eq!(c.ping().await, Ok(()));
    }

    #[tokio::test]
    async fn missing_password() {
        let (addr, _log) = mock_server(Box::new(|_, _| vec![])).await;
        let c = AniDbClient::connect(fast_config(addr), Arc::new(InMemorySecretStore::default()))
            .await
            .unwrap();
        assert_eq!(c.login().await, Err(AniDbError::MissingPassword));
    }
}
