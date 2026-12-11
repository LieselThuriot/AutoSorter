pub mod anidb;
pub mod app;
pub mod bootstrap;
pub mod cli;
pub mod domain;
pub mod hashing;
pub mod mal;
pub mod offline_db;
pub mod secrets;
pub mod settings;

use std::sync::Arc;
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager, RunEvent};
use tauri_plugin_opener::OpenerExt;

use app::events::{EventSink, Level, Notification};
use app::AppState;
use bootstrap::{build_default_deps, init_tracing};

struct TauriEvents(AppHandle);

impl EventSink for TauriEvents {
    fn emit(&self, event: &'static str, payload: serde_json::Value) {
        if let Err(e) = self.0.emit(event, payload) {
            tracing::warn!(event, error = %e, "failed to emit event");
        }
    }
}

fn build_state(handle: &AppHandle) -> Arc<AppState> {
    let events: Arc<dyn EventSink> = Arc::new(TauriEvents(handle.clone()));

    let opener_handle = handle.clone();
    let opener = move |url: &str| -> Result<(), String> {
        opener_handle
            .opener()
            .open_url(url, None::<&str>)
            .map_err(|e| e.to_string())
    };

    let (deps, startup_warnings) = build_default_deps(events.clone(), Arc::new(opener));
    let state = AppState::new(deps);
    for message in startup_warnings {
        tracing::warn!("{message}");
        app::events::emit(
            &*events,
            app::events::NOTIFICATION,
            &Notification {
                level: Level::Warning,
                message,
            },
        );
    }
    state
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    init_tracing();
    let result = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(
            tauri_plugin_window_state::Builder::default()
                .with_state_flags(
                    tauri_plugin_window_state::StateFlags::all()
                        - tauri_plugin_window_state::StateFlags::DECORATIONS,
                )
                .build(),
        )
        .setup(|app| {
            let state = build_state(app.handle());
            tauri::async_runtime::spawn(AppState::run_tree_emitter(Arc::downgrade(&state)));
            app.manage(state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            app::commands::ping,
            app::commands::add_paths,
            app::commands::remove_items,
            app::commands::clear_done,
            app::commands::change_type,
            app::commands::rename,
            app::commands::attach_subtitles,
            app::commands::detach_subtitle,
            app::commands::retry_lookup,
            app::commands::get_tree,
            app::commands::preview_plan,
            app::commands::apply,
            app::commands::cancel,
            app::commands::get_settings,
            app::commands::save_settings,
            app::commands::anidb_login,
            app::commands::anidb_logout,
            app::commands::anidb_status,
            app::commands::mal_login,
            app::commands::mal_cancel_login,
            app::commands::mal_logout,
            app::commands::mal_status,
            app::commands::credentials_status,
            app::commands::offline_db_status,
            app::commands::update_offline_db,
            app::commands::mylist_add,
        ])
        .build(tauri::generate_context!());

    let app = match result {
        Ok(app) => app,
        Err(e) => {
            tracing::error!(error = %e, "failed to start AutoSorter");
            std::process::exit(1);
        }
    };
    app.run(|handle, event| {
        if let RunEvent::Exit = event {
            if let Some(state) = handle.try_state::<Arc<AppState>>() {
                let state = Arc::clone(&state);
                tauri::async_runtime::block_on(async move {
                    if tokio::time::timeout(Duration::from_secs(3), state.shutdown())
                        .await
                        .is_err()
                    {
                        tracing::warn!("shutdown timed out");
                    }
                });
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::app::commands::ping;

    #[test]
    fn ping_returns_pong() {
        assert_eq!(ping(), "pong");
    }
}
