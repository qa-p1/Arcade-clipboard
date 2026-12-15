use crate::Core;
use serde_json::Value;
use std::{
    path::PathBuf,
    sync::{Arc, OnceLock},
};
use tokio::sync::{Mutex, RwLock};

const MAX_REQUEST_BYTES: usize = 24 * 1024 * 1024;

static CORE: OnceLock<Mutex<Option<Arc<Core>>>> = OnceLock::new();
static LIFECYCLE: OnceLock<RwLock<()>> = OnceLock::new();
#[cfg(not(any(target_os = "android", target_os = "ios")))]
static LINK_STARTUP: OnceLock<Mutex<Option<tokio::task::JoinHandle<()>>>> = OnceLock::new();

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn about() -> Value {
    let environment = arcade_link::install::Environment::discover().ok();
    let channel = environment
        .as_ref()
        .and_then(|e| {
            e.receipts()
                .read(arcade_link::ids::CLIPBOARD)
                .ok()
                .flatten()
        })
        .map_or_else(|| "stable".to_string(), |receipt| receipt.channel);
    let tools_installed = environment.as_ref().is_some_and(|e| {
        arcade_link::Registry::load(&e.locations)
            .get(arcade_link::ids::TOOLS)
            .is_some_and(|m| m.executable_exists() && m.settings.link_enabled)
    });
    let mut header = arcade_link::diagnostics::Header::new(
        arcade_link::ids::CLIPBOARD,
        crate::VERSION,
        &channel,
    );
    header.peers_from(&arcade_link::Locations::discover());
    serde_json::json!({
        "version": crate::VERSION,
        "channel": channel,
        "toolsInstalled": tools_installed,
        "diagnostics": header.render(),
    })
}

/// Phones have no Link install receipts or peers.
#[cfg(any(target_os = "android", target_os = "ios"))]
fn about() -> Value {
    serde_json::json!({"version": crate::VERSION, "channel": "stable", "toolsInstalled": false,
        "diagnostics": format!("Arcade Clipboard {}\nChannel: stable\n", crate::VERSION)})
}

/// Clipboard's folders from Link's paths module (STANDARD §10): first moves
/// any folder an older version used (copy, verify, then remove; a failed
/// copy leaves it in place), then names the config, data and cache folders.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn app_dirs() -> Value {
    let migration = arcade_link::paths::migrate_app_dirs(arcade_link::ids::CLIPBOARD);
    let dirs = arcade_link::paths::app_dirs(arcade_link::ids::CLIPBOARD);
    let path = |p: &std::path::Path| p.to_string_lossy().into_owned();
    serde_json::json!({
        "config": path(&dirs.config),
        "data": path(&dirs.data),
        "cache": path(&dirs.cache),
        "moved": migration.moved.iter().map(|(from, to)| serde_json::json!({"from": path(from), "to": path(to)})).collect::<Vec<_>>(),
        "kept": migration.kept.iter().map(|(from, reason)| serde_json::json!({"from": path(from), "reason": reason})).collect::<Vec<_>>(),
    })
}

/// Phones keep the platform's app folders.
#[cfg(any(target_os = "android", target_os = "ios"))]
fn app_dirs() -> Value {
    Value::Null
}

fn core_slot() -> &'static Mutex<Option<Arc<Core>>> {
    CORE.get_or_init(|| Mutex::new(None))
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
async fn stop_link() {
    let startup = LINK_STARTUP
        .get_or_init(|| Mutex::new(None))
        .lock()
        .await
        .take();
    // A blocking startup cannot be aborted once it runs. Join it before
    // stopping, so it cannot install a listener/watcher after shutdown.
    if let Some(startup) = startup {
        let _ = startup.await;
    }
    let _ = tokio::task::spawn_blocking(crate::link::stop).await;
}

/// The narrow JSON boundary used by Flutter. Core access is cloned while the
/// singleton lock is held; no network or storage operation awaits under it.
pub async fn call(request: String) -> Result<String, String> {
    if request.len() > MAX_REQUEST_BYTES {
        return Err("Core request exceeds the 24 MiB limit".into());
    }
    let value: Value =
        serde_json::from_str(&request).map_err(|_| "Core request is not valid JSON".to_string())?;
    let op = value
        .get("op")
        .and_then(Value::as_str)
        .ok_or_else(|| "Request is missing its operation".to_string())?;
    let response = match op {
        "initialize" => {
            let _guard = LIFECYCLE.get_or_init(|| RwLock::new(())).write().await;
            initialize(value).await?
        }
        // Arcade Link operations that need no open profile.
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        "link_manifest" => {
            let settings = crate::link::LinkSettings::from_request(value.get("link"));
            serde_json::to_value(crate::link::printed_document(&settings))
                .map_err(|_| "Could not encode the manifest".to_string())?
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        "install_status" => tokio::task::spawn_blocking(|| {
            let environment =
                arcade_link::install::Environment::discover().map_err(|e| e.to_string())?;
            let status = arcade_link::install::integration_status(
                &environment,
                arcade_link::ids::CLIPBOARD,
                &std::env::var("SHELL").unwrap_or_default(),
            )
            .map_err(|e| e.to_string())?;
            serde_json::to_value(status).map_err(|e| e.to_string())
        })
        .await
        .map_err(|_| "Could not read the installation status".to_string())??,
        #[cfg(target_os = "linux")]
        "linux_login_record" => {
            let enabled = value
                .get("enabled")
                .and_then(Value::as_bool)
                .ok_or_else(|| "Request is missing enabled".to_string())?;
            tokio::task::spawn_blocking(move || crate::linux_login::record_current(enabled))
                .await
                .map_err(|_| "Could not record the login setting".to_string())?
                .map_err(|e| e.to_string())?;
            serde_json::json!({})
        }
        #[cfg(target_os = "windows")]
        "windows_login_status" => {
            let status = tokio::task::spawn_blocking(crate::windows_login::current_status)
                .await
                .map_err(|_| "Could not read the login setting".to_string())?
                .map_err(|e| e.to_string())?;
            match status {
                crate::windows_login::Status::Portable => {
                    serde_json::json!({"installed": false, "enabled": false})
                }
                crate::windows_login::Status::Installed { enabled } => {
                    serde_json::json!({"installed": true, "enabled": enabled})
                }
            }
        }
        #[cfg(target_os = "windows")]
        "windows_login_set" => {
            let enabled = value
                .get("enabled")
                .and_then(Value::as_bool)
                .ok_or_else(|| "Request is missing enabled".to_string())?;
            tokio::task::spawn_blocking(move || crate::windows_login::set_current(enabled))
                .await
                .map_err(|_| "Could not update the login setting".to_string())?
                .map_err(|e| e.to_string())?;
            serde_json::json!({})
        }
        #[cfg(target_os = "macos")]
        "install_check" => {
            let args: Vec<String> = value
                .get("args")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            tokio::task::spawn_blocking(move || crate::macos_install::check(&args))
                .await
                .map_err(|_| "Could not check the installation".to_string())??
        }
        #[cfg(target_os = "macos")]
        "install_move" => {
            let cli = value
                .get("install_cli")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let channel = value
                .get("channel")
                .and_then(Value::as_str)
                .map(str::to_owned);
            tokio::task::spawn_blocking(move || match channel {
                Some(channel) => crate::macos_install::run_with_channel(cli, Some(&channel)),
                None => crate::macos_install::run(cli),
            })
            .await
            .map_err(|_| "Could not move Arcade Clipboard".to_string())??
        }
        #[cfg(target_os = "macos")]
        "install_uninstall" => {
            let remove_data = value
                .get("remove_data")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            tokio::task::spawn_blocking(move || crate::macos_install::uninstall(remove_data))
                .await
                .map_err(|_| "Could not uninstall Arcade Clipboard".to_string())??
        }
        #[cfg(target_os = "macos")]
        "install_repair" => tokio::task::spawn_blocking(crate::macos_install::repair)
            .await
            .map_err(|_| "Could not repair Arcade Clipboard".to_string())??,
        #[cfg(target_os = "macos")]
        "install_dismiss" => tokio::task::spawn_blocking(crate::macos_install::dismiss)
            .await
            .map_err(|_| "Could not save the choice".to_string())??,
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        "link_quit_running" => serde_json::json!({"quit": crate::link::quit_running()}),
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        "link_call_running" => {
            let method = value["method"]
                .as_str()
                .ok_or_else(|| "method is required".to_string())?
                .to_owned();
            let params = value.get("params").cloned().unwrap_or(Value::Null);
            let answered =
                tokio::task::spawn_blocking(move || crate::link::call_running(&method, params))
                    .await
                    .map_err(|_| "Couldn't reach the running copy".to_string())?;
            serde_json::json!({"answered": answered})
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        "link_status" => tokio::task::spawn_blocking(crate::link::status_line)
            .await
            .map_err(|_| "Couldn't read the status".to_string())?,
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        "link_configure" => {
            let settings = crate::link::LinkSettings::from_request(value.get("link"));
            tokio::task::spawn_blocking(move || crate::link::configure(&settings))
                .await
                .map_err(|_| "Could not update Arcade Link".to_string())?;
            crate::link::diagnostics()
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        "link_wait" => crate::link::wait_event().await,
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        "link_shortcut_result" => {
            let request = value
                .get("request")
                .and_then(Value::as_u64)
                .ok_or_else(|| "Request is missing request".to_string())?;
            let result = value
                .get("result")
                .cloned()
                .ok_or_else(|| "Shortcut response is missing result".to_string())?;
            serde_json::json!({"answered": crate::link::finish_shortcut(request, result)})
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        "link_shortcut_check" => {
            let accelerator = value["accelerator"].as_str().unwrap_or_default().to_owned();
            let own = value["own"].as_str().unwrap_or_default().to_owned();
            tokio::task::spawn_blocking(move || crate::link::shortcut_check(&accelerator, &own))
                .await
                .map_err(|_| "Couldn't check the shortcut".to_string())??
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        "link_shortcut_release" => {
            let app = value["app"].as_str().unwrap_or_default().to_owned();
            let id = value["id"].as_str().unwrap_or_default().to_owned();
            tokio::task::spawn_blocking(move || crate::link::shortcut_release(&app, &id))
                .await
                .map_err(|_| "Couldn't ask the other app".to_string())?
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        "link_shortcut_record" => {
            let recording = value["recording"].as_bool().unwrap_or(false);
            let hooked =
                tokio::task::spawn_blocking(move || crate::link::shortcut_record(recording))
                    .await
                    .map_err(|_| "Couldn't record the shortcut".to_string())?;
            serde_json::json!({"hooked": hooked})
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        "link_first_frame" => {
            let ms = value
                .get("ms")
                .and_then(Value::as_u64)
                .ok_or_else(|| "Request is missing ms".to_string())?;
            crate::link::record_first_frame(ms);
            crate::link::first_frame_json()
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        "link_shortcut_used" => {
            let id = value
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| "Request is missing id".to_string())?
                .to_owned();
            let sent = tokio::task::spawn_blocking(move || crate::link::shortcut_used(&id))
                .await
                .map_err(|_| "Couldn't announce the shortcut".to_string())?;
            serde_json::json!({"sent": sent})
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        "link_diagnostics" => crate::link::diagnostics(),
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        "link_offers" => tokio::task::spawn_blocking(crate::link_consumer::all_offers)
            .await
            .map_err(|_| "Could not read item actions".to_string())?,
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        "link_peers" => tokio::task::spawn_blocking(crate::link_consumer::peers)
            .await
            .map_err(|_| "Could not read connected apps".to_string())?,
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        "link_open_releases" => {
            let app = value["app"].as_str().unwrap_or_default().to_owned();
            tokio::task::spawn_blocking(move || crate::link_consumer::open_releases(&app))
                .await
                .map_err(|_| "Could not open releases".to_string())?
                .map_err(|e| e.user_message("Arcade Clipboard"))?
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        "link_cancel" => serde_json::json!({"cancelled": crate::link_consumer::cancel(
            value["request"].as_u64().ok_or_else(|| "Request is missing request".to_string())?)}),
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        "link_stage_image" => {
            tokio::task::spawn_blocking(move || crate::link_consumer::stage(&value))
                .await
                .map_err(|_| "Could not stage the photo".to_string())?
                .map_err(|e| e.user_message("Arcade Clipboard"))?
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        "link_invoke" => {
            let _guard = LIFECYCLE.get_or_init(|| RwLock::new(())).read().await;
            let core = { core_slot().lock().await.clone() }
                .ok_or_else(|| "Clipboard core is not initialized".to_string())?;
            crate::link_consumer::begin(core, value)
        }
        // The picker's answer to a `clipboard.pick` request: an item, an
        // error when it can't open, or nothing when the user closed it.
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        "link_pick_result" => {
            let request = value
                .get("request")
                .and_then(Value::as_u64)
                .ok_or_else(|| "Request is missing request".to_string())?;
            let item = value.get("item_id").and_then(Value::as_str);
            let error = value.get("error").and_then(Value::as_str);
            let _guard = LIFECYCLE.get_or_init(|| RwLock::new(())).read().await;
            let core = { core_slot().lock().await.clone() }
                .ok_or_else(|| "Clipboard core is not initialized".to_string())?;
            serde_json::json!({"answered": crate::link::finish_pick(&core, request, item, error).await})
        }
        // The UI's 30 s long-poll only reads a revision counter. Holding the
        // lifecycle lock across it made shutdown wait for the poll to time out
        // (so quitting always hit the UI's 4 s exit timeout); without it,
        // shutdown runs at once and its final revision bump wakes the poll.
        "wait_for_change" => {
            let core = { core_slot().lock().await.clone() }
                .ok_or_else(|| "Clipboard core is not initialized".to_string())?;
            core.request(value).await?
        }
        "version" => serde_json::json!({"version": crate::VERSION}),
        // Settings › About: version, channel, who updates Clipboard and the
        // shared diagnostics header (STANDARD §10). No clip content or keys.
        "about" => tokio::task::spawn_blocking(about)
            .await
            .map_err(|_| "Couldn't read the app details".to_string())?,
        "app_dirs" => tokio::task::spawn_blocking(app_dirs)
            .await
            .map_err(|_| "Couldn't find the app's folders".to_string())?,
        "shutdown" => {
            // Before the lifecycle lock, which waits for pending long-polls:
            // the endpoint must disappear promptly on quit.
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            {
                stop_link().await;
                crate::link::push_event(serde_json::json!({"kind": "closed"}));
            }
            let _guard = LIFECYCLE.get_or_init(|| RwLock::new(())).write().await;
            // An initialize already holding the lifecycle lock may finish
            // between the first stop and acquiring it. Drain that startup too.
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            stop_link().await;
            let current = { core_slot().lock().await.take() };
            if let Some(core) = current {
                core.shutdown().await;
            }
            serde_json::json!({"shutdown":true})
        }
        _ => {
            let _guard = LIFECYCLE.get_or_init(|| RwLock::new(())).read().await;
            let core = { core_slot().lock().await.clone() }
                .ok_or_else(|| "Clipboard core is not initialized".to_string())?;
            core.request(value).await?
        }
    };
    serde_json::to_string(&response).map_err(|_| "Could not encode core response".into())
}

async fn initialize(request: Value) -> Result<Value, String> {
    let data_dir = request
        .get("data_dir")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| "Initialization requires a data folder".to_string())?;
    let device_name = request
        .get("device_name")
        .and_then(Value::as_str)
        .ok_or_else(|| "Initialization requires a device name".to_string())?;
    let previous = { core_slot().lock().await.take() };
    if let Some(previous) = previous {
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        stop_link().await;
        previous.shutdown().await;
    }
    let data_dir = PathBuf::from(data_dir);
    let device_name = device_name.to_string();
    let core = tokio::task::spawn_blocking(move || Core::open(data_dir, device_name))
        .await
        .map_err(|_| "Could not initialize the local clipboard core".to_string())??;
    let core = Arc::new(core);
    core.start().await?;
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        let settings = crate::link::LinkSettings::from_request(request.get("link"));
        let link_core = core.clone();
        // Off the startup path: the manifest write and bind run on a blocking task.
        let startup =
            tokio::task::spawn_blocking(move || crate::link::start(&link_core, &settings));
        *LINK_STARTUP.get_or_init(|| Mutex::new(None)).lock().await = Some(startup);
    }
    let status = serde_json::to_value(core.status().await?)
        .map_err(|_| "Could not encode device status".to_string())?;
    let displaced = { core_slot().lock().await.replace(core) };
    if let Some(displaced) = displaced {
        displaced.shutdown().await;
    }
    Ok(status)
}
