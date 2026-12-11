use std::sync::Arc;

use crate::app::events::EventSink;
use crate::app::services::{LayeredSecrets, RealAniDb, RealOfflineDb, StdFileOps};
use crate::app::AppDeps;
use crate::domain::plan::RealFs;
use crate::mal::{MalClient, UrlOpener};
use crate::secrets::{self, KeyringSecretStore, SecretStore};
use crate::settings::{Settings, SettingsStore};

pub fn init_tracing() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
}

/// Builds the production dependencies; returns them with any startup warnings.
pub fn build_default_deps(
    events: Arc<dyn EventSink>,
    opener: Arc<dyn UrlOpener>,
) -> (AppDeps, Vec<String>) {
    let mut startup_warnings = Vec::new();

    let store = SettingsStore::with_default_path()
        .inspect_err(|e| startup_warnings.push(format!("Settings cannot be saved: {e}")))
        .ok();
    let settings = match store.as_ref().map(SettingsStore::load) {
        Some(Ok(s)) => s,
        Some(Err(e)) => {
            startup_warnings.push(format!("Settings could not be loaded, using defaults: {e}"));
            Settings::default()
        }
        None => Settings::default(),
    };

    let persistent: Arc<dyn SecretStore> = Arc::new(KeyringSecretStore::default());
    let secrets = Arc::new(LayeredSecrets::new(persistent));
    if secrets
        .is_remembered(secrets::SecretKey::AnidbPassword)
        .is_none()
    {
        startup_warnings.push(
            "Secure credential storage is unavailable; credentials will not be remembered.".into(),
        );
    }
    let secret_store: Arc<dyn SecretStore> = secrets.clone();

    let deps = AppDeps {
        settings,
        settings_store: store,
        secrets,
        events,
        anidb: Arc::new(RealAniDb::new(secret_store.clone())),
        mal: Arc::new(MalClient::new(secret_store)),
        offline: Arc::new(RealOfflineDb::new()),
        file_ops: Arc::new(StdFileOps),
        fs_probe: Arc::new(RealFs),
        opener,
    };
    (deps, startup_warnings)
}
