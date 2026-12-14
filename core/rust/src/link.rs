//! Arcade Link: Arcade Clipboard's presence among the other Arcade apps.
//!
//! The server starts in the core's `initialize` (off the UI) and stops at
//! `shutdown`. Dart has no IPC code: it passes the Link settings in
//! `initialize` and `link_configure`. Desktop only; phones benefit
//! indirectly (content sent to "my devices" arrives there).

use crate::payload::{Representation, MAX_PAYLOAD_BYTES};
use crate::Core;
use arcade_link::server::{Handler, InvokeContext, Job, Reply};
use arcade_link::{
    handoff, ids, Action, Content, Handoff, InvokeRequest, InvokeResult, LinkError, Locations,
    Manifest, Presence,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock, Weak};
use std::time::Duration;
use tokio::runtime::Handle;
use tokio::sync::Notify;

use crate::portable_settings::{self, PortableSettings};
use arcade_link::app::{ImportResult, ShortcutSetResult};
use arcade_link::manifest::{
    surface, Docs, ManifestAdditions, ManifestDocument, MenuItem, MenuKind,
};
use arcade_link::receipt::InstallMethod;
use arcade_link::trayhost::{TrayHostWatcher, TrayState, WatcherConfig};

/// The core's limit for a clip's text field; longer text also travels as a
/// `text/plain` representation, as the desktop watcher does.
const MAX_TEXT_FIELD: usize = 32 * 1024;
/// The core's limit on representations per clip.
const MAX_PARTS: usize = 32;

/// "Connect with other Arcade apps", the per-app toggles and the effective
/// picker shortcut, as Dart passes them.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LinkSettings {
    pub enabled: bool,
    pub has_tray: bool,
    pub mode: &'static str,
    pub disabled_peers: Vec<String>,
    pub shortcut: Option<String>,
}

impl LinkSettings {
    pub(crate) fn from_request(value: Option<&Value>) -> Self {
        let value = value.cloned().unwrap_or_else(|| json!({}));
        Self {
            mode: if value["mode"] == "background" {
                "background"
            } else {
                "foreground"
            },
            enabled: value
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            has_tray: value
                .get("has_tray")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            disabled_peers: value
                .get("disabled_peers")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default(),
            // An empty shortcut is a cleared one (SPEC 8.5): still listed, with an empty accelerator.
            shortcut: value
                .get("shortcut")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_owned()),
        }
    }
}

/// The manifest for these settings (also printed by `--arcade-manifest`).
pub(crate) fn manifest(settings: &LinkSettings) -> Manifest {
    let mut m = Manifest::new(
        ids::CLIPBOARD,
        crate::VERSION,
        &arcade_link::manifest::current_executable(),
    );
    m.launch.background = vec!["--background".into()];
    if let Some(s) = &settings.shortcut {
        // Settings store CTRL+ALT+V; the file uses Link's canonical Ctrl+Alt+V (SPEC 8.5).
        let accelerator = if s.is_empty() {
            String::new()
        } else {
            arcade_link::accelerator::normalize(s).unwrap_or_else(|_| s.clone())
        };
        m.shortcuts.push(arcade_link::manifest::Shortcut {
            id: "picker".into(),
            accelerator,
        });
    }
    m.settings.link_enabled = settings.enabled;
    m.actions = actions();
    m
}

/// The actions Clipboard exposes, and where other Arcade menus offer them
/// (Link 1.1 card fields).
pub(crate) fn actions() -> Vec<Action> {
    let mut add = Action::new("clipboard.add", "Send to my devices", "send")
        .accepts(&["text/*", "file/image", "file/any[]"])
        .effects(&["sends-to-device"]);
    // One clip: up to 16 MiB in all and 32 parts. Longer text than the
    // 32 KiB text field still goes, as a part of the clip.
    add.max_bytes = Some(MAX_PAYLOAD_BYTES as u64);
    add.max_items = Some(MAX_PARTS as u32);
    add.surfaces = [
        surface::FILE_MENU,
        surface::BROWSER_IMAGE,
        surface::BROWSER_LINK,
        surface::BROWSER_SELECTION,
        surface::BROWSER_PAGE,
        surface::BROWSER_DOWNLOAD,
        surface::PALETTE,
    ]
    .map(String::from)
    .to_vec();
    add.rank = [("*".to_string(), 35)].into();
    add.keywords = ["phone", "send to phone", "devices", "sync", "copy"]
        .map(String::from)
        .to_vec();
    add.one_click = true;
    add.output = Some("none".into());
    let mut pick = Action::new("clipboard.pick", "Choose from clipboard history", "pick")
        .produces(&["text/*", "file/*"])
        .effects(&["opens-ui"])
        .interactive(true);
    // Both answer another program, not a person in a menu.
    pick.surfaces = vec!["internal".into()];
    let mut devices =
        Action::new("clipboard.devices", "My devices", "list").produces(&["structured/devices"]);
    devices.surfaces = vec!["internal".into()];
    vec![add, pick, devices]
}

/// Requests for the Flutter UI (quit now; the picker in `clipboard.pick`),
/// delivered by the `link_wait` long-poll. Dart has no IPC code.
struct Events {
    queue: Mutex<VecDeque<Value>>,
    ready: Notify,
}

fn events() -> &'static Events {
    static EVENTS: OnceLock<Events> = OnceLock::new();
    EVENTS.get_or_init(|| Events {
        queue: Mutex::new(VecDeque::new()),
        ready: Notify::new(),
    })
}

pub(crate) fn push_event(event: Value) {
    let mut queue = events().queue.lock().unwrap_or_else(|e| e.into_inner());
    enqueue_event(&mut queue, event);
    drop(queue);
    events().ready.notify_one();
}

fn enqueue_event(queue: &mut VecDeque<Value>, event: Value) {
    // Tray ownership is current state, not an action to replay. A busy UI must
    // not re-register an icon for an old Own event after Tools hosts it again.
    if event["kind"] == "registry_changed"
        || event["kind"] == "invoke_progress"
        || event["kind"] == "tray_host"
    {
        queue.retain(|old| old["kind"] != event["kind"] || old["request"] != event["request"]);
    }
    queue.push_back(event);
}

/// Waits for the next UI request. No timeout: an idle wait costs nothing.
pub(crate) async fn wait_event() -> Value {
    loop {
        let notified = events().ready.notified();
        if let Some(e) = events()
            .queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pop_front()
        {
            return e;
        }
        notified.await;
    }
}

/// PERF-3: how long the picker took from its shortcut (or `--overlay`) to its first painted frame, in ms. `p95` is
/// over the last [`FirstFrameStats::WINDOW`] shows, `samples` how many shows that is (0 before the first one).
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct FirstFrameStats {
    recent: VecDeque<u32>,
}

impl FirstFrameStats {
    pub(crate) const WINDOW: usize = 20;

    pub(crate) fn record(&mut self, ms: u32) {
        if self.recent.len() == Self::WINDOW {
            self.recent.pop_front();
        }
        self.recent.push_back(ms);
    }

    /// `{last, p95, samples}`; `last` and `p95` are null before the first show.
    pub(crate) fn to_json(&self) -> Value {
        let mut sorted: Vec<u32> = self.recent.iter().copied().collect();
        sorted.sort_unstable();
        // Nearest rank: the smallest value at or above 95 % of the shows.
        let p95 = (!sorted.is_empty()).then(|| sorted[(sorted.len() * 95).div_ceil(100) - 1]);
        json!({"last": self.recent.back(), "p95": p95, "samples": sorted.len()})
    }
}

fn first_frames() -> &'static Mutex<FirstFrameStats> {
    static STATS: OnceLock<Mutex<FirstFrameStats>> = OnceLock::new();
    STATS.get_or_init(|| Mutex::new(FirstFrameStats::default()))
}

/// Records one picker show (Dart measures it; a show over a minute is a broken clock, not a show).
pub(crate) fn record_first_frame(ms: u64) {
    if ms > 60_000 {
        return;
    }
    first_frames()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .record(ms as u32);
}

pub(crate) fn first_frame_json() -> Value {
    first_frames()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .to_json()
}

/// The suite event an app sends when its own global shortcut fires (Tools' tour confirms shortcuts with it).
pub const SHORTCUT_USED: &str = "shortcut.used";

/// Tells subscribers that Clipboard's shortcut `id` (e.g. `picker`) was pressed. Only shortcut ids Clipboard
/// registers are announced.
pub(crate) fn shortcut_used(id: &str) -> bool {
    if id != "picker" {
        return false;
    }
    publish_event(SHORTCUT_USED, json!({ "text": id }));
    true
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// What `clipboard.add` stores: the core's `capture` request fields.
#[derive(Debug, PartialEq)]
pub(crate) struct Clip {
    pub text: String,
    pub kind: &'static str,
    pub representations: Vec<Representation>,
}

fn representation(mime: &str, bytes: &[u8], name: Option<&str>) -> Representation {
    Representation {
        mime_type: mime.into(),
        data_base64: STANDARD.encode(bytes),
        name: name.map(String::from),
    }
}

/// Cuts `text` on a character boundary to the core's text field limit.
fn bounded(text: &str) -> &str {
    let mut end = text.len().min(MAX_TEXT_FIELD);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "Shared file".into())
}

/// Turns `clipboard.add`'s input into a clip, checking the core's limits
/// first so callers get `too_large` with the limit rather than a message.
pub(crate) fn clip_for(input: &Content) -> Result<Clip, LinkError> {
    let too_large = || LinkError::too_large(MAX_PAYLOAD_BYTES as u64);
    match arcade_link::content::family(&input.kind) {
        "text" => {
            let text = handoff::read_text(input)
                .map_err(|e| LinkError::unsupported(format!("couldn't read the text: {e}")))?;
            let html = handoff::read_html(input)
                .map_err(|e| LinkError::unsupported(format!("couldn't read the HTML: {e}")))?;
            let html = html.as_deref();
            let size = text.len() + html.map_or(0, str::len);
            if size > MAX_PAYLOAD_BYTES {
                return Err(too_large());
            }
            if text.trim().is_empty() && html.is_none() {
                return Err(LinkError::unsupported("there's no text to send"));
            }
            let kind = match input.kind.as_str() {
                "text/url" => "url",
                _ if html.is_some() => "rich_text",
                _ => "text",
            };
            let mut representations = Vec::new();
            if text.len() > MAX_TEXT_FIELD || html.is_some() {
                representations.push(representation("text/plain", text.as_bytes(), None));
            }
            if let Some(html) = html {
                representations.push(representation("text/html", html.as_bytes(), None));
            }
            Ok(Clip {
                text: bounded(&text).to_string(),
                kind,
                representations,
            })
        }
        "file" => {
            let paths = input.all_paths();
            if paths.is_empty() {
                return Err(LinkError::unsupported("there's no file to send"));
            }
            if paths.len() > MAX_PARTS {
                return Err(LinkError::too_large(MAX_PAYLOAD_BYTES as u64)
                    .with_reason(format!("at most {MAX_PARTS} files")));
            }
            let mut total = 0u64;
            for p in &paths {
                let meta = std::fs::metadata(p)
                    .map_err(|_| LinkError::unsupported(format!("{p} doesn't exist")))?;
                if !meta.is_file() {
                    return Err(LinkError::unsupported(format!("{p} isn't a file")));
                }
                total += meta.len();
            }
            if total > MAX_PAYLOAD_BYTES as u64 {
                return Err(too_large());
            }
            let read = |p: &str| {
                std::fs::read(p)
                    .map_err(|e| LinkError::unsupported(format!("couldn't read {p}: {e}")))
            };
            // A single PNG or JPEG becomes an image clip (pasteable as an
            // image on every device); anything else travels as named files.
            if let [one] = paths.as_slice() {
                let ext = Path::new(one)
                    .extension()
                    .map(|e| e.to_string_lossy().to_ascii_lowercase());
                let mime = match ext.as_deref() {
                    Some("png") => Some("image/png"),
                    Some("jpg" | "jpeg") => Some("image/jpeg"),
                    _ => None,
                };
                if let Some(mime) = mime {
                    return Ok(Clip {
                        text: String::new(),
                        kind: "image",
                        representations: vec![representation(mime, &read(one)?, None)],
                    });
                }
            }
            let mut representations = Vec::new();
            for p in &paths {
                let name = file_name(Path::new(p));
                representations.push(representation(
                    "application/octet-stream",
                    &read(p)?,
                    Some(&name),
                ));
            }
            Ok(Clip {
                text: String::new(),
                kind: if paths.len() > 1 { "files" } else { "file" },
                representations,
            })
        }
        _ => Err(LinkError::unsupported(format!(
            "Arcade Clipboard can't store {}",
            input.kind
        ))),
    }
}

/// Maps the core's capture errors onto the Link's codes.
fn capture_error(message: String) -> LinkError {
    if message.contains("paused") {
        LinkError::denied("private_mode")
    } else if message.contains("mesh") {
        LinkError::unavailable("no devices are set up yet")
    } else if message.contains("revoked") {
        LinkError::unavailable("this device was removed from your devices")
    } else if message.contains("16 MiB") {
        LinkError::too_large(MAX_PAYLOAD_BYTES as u64)
    } else if message.contains("32 representations") {
        LinkError::too_large(MAX_PAYLOAD_BYTES as u64)
            .with_reason(format!("at most {MAX_PARTS} files"))
    } else {
        LinkError::unsupported(message)
    }
}

/// The content handed back by `clipboard.pick` for a stored clip.
pub(crate) fn picked_content(payload: &Value) -> Result<Content, LinkError> {
    let h = Handoff::create(&Locations::discover(), ids::CLIPBOARD)
        .map_err(|e| LinkError::internal(format!("couldn't hand the clip over: {e}")))?;
    let content = payload_content(payload, &h)?;
    // A picker caller reads the result after the job ends. Outbound consumers
    // instead retain their Handoff guard until the peer has finished.
    if content.path.is_some() || !content.paths.is_empty() {
        h.keep();
    }
    Ok(content)
}

pub(crate) fn payload_content(payload: &Value, h: &Handoff) -> Result<Content, LinkError> {
    let kind = payload["kind"].as_str().unwrap_or("text");
    let text = payload["text"].as_str().unwrap_or_default();
    let reps: Vec<Representation> =
        serde_json::from_value(payload["representations"].clone()).unwrap_or_default();
    let decode = |r: &Representation| {
        STANDARD
            .decode(&r.data_base64)
            .map_err(|_| LinkError::internal("the clip's data is damaged"))
    };
    let rep_text = |mime: &str| -> Result<Option<String>, LinkError> {
        reps.iter()
            .find(|r| r.mime_type == mime)
            .map(|r| decode(r).map(|b| String::from_utf8_lossy(&b).into_owned()))
            .transpose()
    };
    let io = |e: std::io::Error| LinkError::internal(format!("couldn't hand the clip over: {e}"));
    match kind {
        "image" | "file" | "files" => {
            let mut paths = Vec::new();
            for (i, r) in reps.iter().enumerate() {
                let name = match (&r.name, r.mime_type.as_str()) {
                    (Some(n), _) => n.clone(),
                    (None, "image/png") => format!("clip-{}.png", i + 1),
                    (None, "image/jpeg") => format!("clip-{}.jpg", i + 1),
                    _ if kind == "image" => continue,
                    _ => format!("file-{}", i + 1),
                };
                paths.push(h.write(&name, &decode(r)?).map_err(io)?);
                if kind == "image" {
                    break;
                }
            }
            let content = match paths.as_slice() {
                [] => return Err(LinkError::internal("the clip has no data")),
                [one] => Content::file(one),
                many => Content::files(&many.iter().map(|p| p.as_path()).collect::<Vec<_>>()),
            };
            Ok(content.with_owner(ids::CLIPBOARD))
        }
        _ => {
            let full = rep_text("text/plain")?.unwrap_or_else(|| text.to_string());
            let kind = match kind {
                "url" => "text/url",
                "rich_text" => "text/rich",
                _ => "text/plain",
            };
            let mut content = h.text(kind, &full).map_err(io)?;
            if kind == "text/rich" {
                content.html = rep_text("text/html")?;
            }
            Ok(content)
        }
    }
}

/// `clipboard.devices`: the other devices in the mesh (no keys or ids).
pub(crate) fn device_list(devices: &Value, local_id: &str) -> Value {
    let rows = devices["devices"].as_array().cloned().unwrap_or_default();
    Value::Array(
        rows.iter()
            .filter(|d| d["state"] != "revoked" && d["device_id"] != local_id)
            .map(|d| {
                json!({
                    "name": d["device_name"],
                    "platform": d["platform"].as_str().unwrap_or("Device").to_ascii_lowercase(),
                    "online": d["state"] == "online",
                })
            })
            .collect(),
    )
}

/// `clipboard.pick` requests waiting for the user, by request number.
fn picks() -> &'static Mutex<HashMap<u64, Job>> {
    static PICKS: OnceLock<Mutex<HashMap<u64, Job>>> = OnceLock::new();
    PICKS.get_or_init(Default::default)
}

fn take_pick(request: u64) -> Option<Job> {
    picks()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&request)
}

/// Answers a pending `clipboard.pick` with the chosen clip; with neither an
/// item nor an error, the user closed the picker. Returns whether the
/// request was still waiting.
pub(crate) async fn finish_pick(
    core: &Arc<Core>,
    request: u64,
    item: Option<&str>,
    error: Option<&str>,
) -> bool {
    let Some(job) = take_pick(request) else {
        return false;
    };
    let result = match (item, error) {
        (_, Some(reason)) => Err(LinkError::unavailable(reason)),
        (None, None) => Err(LinkError::denied("user_cancelled")),
        (Some(id), None) => match core.request(json!({"op": "payload", "id": id})).await {
            Ok(payload) => tokio::task::spawn_blocking(move || picked_content(&payload))
                .await
                .unwrap_or_else(|_| Err(LinkError::internal("couldn't hand the clip over")))
                .map(|c| InvokeResult::outputs(vec![c], "Picked a clip")),
            Err(e) => Err(LinkError::unavailable(e)),
        },
    };
    job.finish(result);
    true
}

struct ClipboardHandler {
    mode: &'static str,
    core: Weak<Core>,
    runtime: Handle,
}

impl ClipboardHandler {
    fn core(&self) -> Result<Arc<Core>, LinkError> {
        self.core
            .upgrade()
            .ok_or_else(|| LinkError::unavailable("Arcade Clipboard is shutting down"))
    }

    fn add(&self, request: &InvokeRequest) -> Result<Reply, LinkError> {
        let input = match request.inputs.as_slice() {
            [one] => one,
            [] => return Err(LinkError::unsupported("there's nothing to send")),
            _ => return Err(LinkError::unsupported("send one value at a time")),
        };
        let clip = clip_for(input)?;
        let core = self.core()?;
        let capture = json!({
            "op": "capture",
            "text": clip.text,
            "kind": clip.kind,
            "representations": clip.representations,
        });
        self.runtime
            .block_on(core.request(capture))
            .map_err(capture_error)?;
        Ok(Reply::Done(InvokeResult::message("Sent to your devices")))
    }

    fn pick(&self, ctx: &InvokeContext) -> Result<Reply, LinkError> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let request = NEXT.fetch_add(1, Ordering::Relaxed);
        let job = ctx.start_job();
        let ticket = job.ticket();
        job.on_cancel(move || {
            if let Some(job) = take_pick(request) {
                push_event(json!({ "kind": "pick_cancelled", "request": request }));
                job.finish(Err(LinkError::cancelled()));
            }
        });
        // One picker at a time: a newer request replaces an open one.
        let replaced: Vec<(u64, Job)> = {
            let mut picks = picks().lock().unwrap_or_else(|e| e.into_inner());
            let old = picks.drain().collect();
            picks.insert(request, job);
            old
        };
        for (_, job) in replaced {
            job.finish(Err(LinkError::denied("user_cancelled")));
        }
        let id = &ctx.peer().id;
        let caller = match arcade_link::manifest::app_name(id) {
            name if name != id => name.to_string(),
            _ => "another app".to_string(),
        };
        push_event(json!({ "kind": "pick", "request": request, "caller_name": caller }));
        Ok(Reply::Job(ticket))
    }

    fn devices(&self) -> Result<Reply, LinkError> {
        let core = self.core()?;
        let (status, devices) = self.runtime.block_on(async {
            (
                core.request(json!({"op": "status"})).await,
                core.request(json!({"op": "devices"})).await,
            )
        });
        let status = status.map_err(LinkError::unavailable)?;
        let devices = devices.map_err(LinkError::unavailable)?;
        let local = status["device_id"].as_str().unwrap_or_default();
        Ok(Reply::Done(InvokeResult {
            outputs: vec![Content::structured("devices", device_list(&devices, local))],
            message: None,
            data: None,
        }))
    }

    /// `search.query` (Link 1.4 search provider): clips matching the query, as short snippets. Answers nothing for
    /// a query under two characters or in Private mode, and never a clip that looks like a secret. The scan of the
    /// encrypted history stops after [`crate::search::SCAN_BUDGET_MS`], so callers get an answer in time.
    pub(crate) fn query_clips(&self, params: &Value) -> Result<Value, LinkError> {
        let query = match crate::search::Query::parse(params) {
            Ok(Some(query)) => query,
            Ok(None) => return Ok(json!({ "items": [] })),
            Err(reason) => return Err(LinkError::denied(reason)),
        };
        let core = self.core()?;
        let deadline =
            std::time::Instant::now() + Duration::from_millis(crate::search::SCAN_BUDGET_MS);
        let needle = query.text.to_lowercase();
        let items = self
            .runtime
            .block_on(async {
                let settings = core.request(json!({"op": "settings"})).await?;
                if settings["paused"].as_bool().unwrap_or(true) {
                    return Ok(Vec::new());
                }
                // Enough candidates to rank; the store hands them over pinned first, then newest.
                core.history_matching(100, deadline, &|item| crate::search::matches(item, &needle))
                    .await
            })
            .map_err(LinkError::unavailable)?;
        Ok(crate::search::answer(&items, &query, now_ms()))
    }

    /// `search.run`: reads the clip again by id (never the caller's copy) and pastes, copies or pins it. Paste and
    /// copy happen in the UI, which owns the system clipboard.
    pub(crate) fn run_clip(&self, params: &Value) -> Result<Value, LinkError> {
        let (id, action) = crate::search::run_target(params).map_err(|reason| match reason {
            "unknown_action" => LinkError::not_found("Arcade Clipboard has no such action"),
            other => LinkError::denied(other),
        })?;
        let core = self.core()?;
        let (paused, item) = self
            .runtime
            .block_on(async {
                let settings = core.request(json!({"op": "settings"})).await?;
                let item = core.history_item(&id).await?;
                Ok::<_, String>((settings["paused"].as_bool().unwrap_or(true), item))
            })
            .map_err(LinkError::unavailable)?;
        if paused {
            return Err(LinkError::denied("private_mode"));
        }
        let Some(item) = item.filter(crate::search::shareable) else {
            return Err(LinkError::not_found(
                "That clip is no longer in Arcade Clipboard",
            ));
        };
        match action.as_str() {
            "pin" => {
                self.runtime
                    .block_on(core.pin(&item.id, true))
                    .map_err(LinkError::unavailable)?;
            }
            _ => push_event(json!({"kind": "search_run", "id": item.id, "action": action})),
        }
        Ok(json!({ "done": true }))
    }

    fn menu_items(&self) -> Result<Vec<MenuItem>, LinkError> {
        let core = self.core()?;
        let settings = self
            .runtime
            .block_on(core.request(json!({"op": "settings"})))
            .map_err(LinkError::unavailable)?;
        let paused = settings["paused"].as_bool().unwrap_or(false);
        Ok(menu_items(paused))
    }

    fn set_paused(&self, paused: bool) -> Result<(), LinkError> {
        let _change = settings_change_lock()
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let core = self.core()?;
        let old = self
            .runtime
            .block_on(core.request(json!({"op": "settings"})))
            .map_err(LinkError::unavailable)?;
        self.runtime
            .block_on(core.request(json!({
                "op": "settings",
                "values": {"paused": paused, "cause": "Link menu"}
            })))
            .map_err(LinkError::unavailable)?;
        if let Err(error) = refresh_document(&core, &self.runtime) {
            let rollback = self.runtime.block_on(core.request(json!({
                "op": "settings",
                "values": {"paused": old["paused"].as_bool().unwrap_or(false)}
            })));
            let published = refresh_document(&core, &self.runtime);
            if rollback.is_err() || published.is_err() {
                return Err(LinkError::unavailable(format!(
                    "{error}; restoring the previous Clipboard setting also failed"
                )));
            }
            return Err(error);
        }
        Ok(())
    }

    fn export_settings(&self) -> Result<Vec<Content>, LinkError> {
        let _change = settings_change_lock()
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let core = self.core()?;
        let settings = self
            .runtime
            .block_on(core.request(json!({"op": "settings"})))
            .map_err(LinkError::unavailable)?;
        portable_settings::export_file(&Locations::discover(), &settings)
    }

    fn import_settings(&self, inputs: &[Content]) -> Result<ImportResult, LinkError> {
        let document = portable_settings::read_import(inputs)?;
        let _change = settings_change_lock()
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let core = self.core()?;
        let previous = self
            .runtime
            .block_on(core.request(json!({"op": "settings"})))
            .map_err(LinkError::unavailable)?;
        let previous_portable = PortableSettings::from_core(&previous)?;
        portable_settings::save_backup(core.data_dir(), &previous)
            .map_err(portable_settings::io_error)?;
        let mut values = document.core_values();
        values["cause"] = json!("settings import");
        let apply = self.runtime.block_on(core.request(json!({
            "op": "settings",
            "values": values
        })));
        if let Err(error) = apply {
            let rollback = self.runtime.block_on(core.request(json!({
                "op": "settings",
                "values": previous_portable.core_values()
            })));
            return Err(LinkError::unavailable(if rollback.is_err() {
                format!("{error}; restoring the previous settings also failed")
            } else {
                error
            }));
        }
        if let Err(error) = refresh_document(&core, &self.runtime) {
            let rollback = self.runtime.block_on(core.request(json!({
                "op": "settings",
                "values": previous_portable.core_values()
            })));
            let published = refresh_document(&core, &self.runtime);
            if rollback.is_err() || published.is_err() {
                return Err(LinkError::unavailable(format!(
                    "{error}; restoring the previous settings or manifest also failed"
                )));
            }
            return Err(error);
        }
        Ok(ImportResult {
            imported: true,
            restart_required: false,
        })
    }

    fn set_shortcut(&self, id: &str, accelerator: &str) -> Result<ShortcutSetResult, LinkError> {
        if id != "picker" {
            return Err(LinkError::denied("unknown shortcut id"));
        }
        // An empty accelerator clears the binding (Link 1.4, SPEC 8.5: another app took the chord).
        let normalized = if accelerator.trim().is_empty() {
            String::new()
        } else {
            arcade_link::accelerator::normalize(accelerator)
                .map_err(|error| LinkError::denied(&error.to_string()))?
        };
        if normalized.contains(' ') {
            return Err(LinkError::unavailable(
                "Clipboard's picker shortcut must be one chord",
            ));
        }
        let request = NEXT_SHORTCUT_REQUEST.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        pending_shortcuts()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(request, tx);
        push_event(
            json!({"kind":"shortcut_set","request":request,"id":id,"accelerator":normalized}),
        );
        let response = rx.recv_timeout(Duration::from_secs(8));
        pending_shortcuts()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&request);
        let response = response
            .map_err(|_| LinkError::unavailable("Clipboard's shortcut UI did not answer"))?;
        if let Some(error) = response.get("error").and_then(Value::as_str) {
            return Err(LinkError::unavailable(error));
        }
        serde_json::from_value(response)
            .map_err(|error| LinkError::unavailable(format!("invalid shortcut response: {error}")))
    }
}

impl Handler for ClipboardHandler {
    fn status(&self) -> Value {
        let tray = tray_slot()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(TrayHostWatcher::state)
            .unwrap_or(TrayState::Own);
        json!({"mode": self.mode, "tray": tray.as_str(), "firstFrameMs": first_frame_json()})
    }

    fn methods(&self) -> Vec<String> {
        vec![
            "app.settings".into(),
            "app.restart".into(),
            "app.menu".into(),
            "app.menu.invoke".into(),
            "app.shortcuts.set".into(),
            "app.settings.export".into(),
            "app.settings.import".into(),
            arcade_link::wire::method::SEARCH_QUERY.into(),
            arcade_link::wire::method::SEARCH_RUN.into(),
        ]
    }

    // Link 1.4 search provider: the typed hooks over the JSON answers above, which keep their own checks
    // (Private mode, secrets, snippets) and their tests.
    fn search_query(
        &self,
        query: &arcade_link::search::SearchQuery,
    ) -> Result<Vec<arcade_link::search::SearchItem>, LinkError> {
        let params = serde_json::to_value(query).map_err(|e| LinkError::internal(e.to_string()))?;
        let answer = self.query_clips(&params)?;
        serde_json::from_value(answer["items"].clone())
            .map_err(|e| LinkError::internal(e.to_string()))
    }

    fn search_run(
        &self,
        request: &arcade_link::search::SearchRunRequest,
    ) -> Result<arcade_link::search::SearchRunReply, LinkError> {
        let params = json!({
            "item": request.item,
            "action": request.action,
            "context": {"source": request.context.source, "interactive": request.context.interactive},
        });
        self.run_clip(&params)?;
        Ok(arcade_link::search::SearchRunReply::Done)
    }

    fn settings(&self) -> Result<(), LinkError> {
        push_event(json!({"kind": "showSettings"}));
        Ok(())
    }

    fn restart_ready(&self, mode: &str) -> Result<(), LinkError> {
        if !matches!(mode, "normal" | "force") {
            return Err(LinkError::denied("restart mode must be normal or force"));
        }
        if mode != "force"
            && slot()
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .as_ref()
                .is_some_and(|presence| presence.busy())
        {
            return Err(LinkError::busy());
        }
        Ok(())
    }

    fn restart(&self, _mode: &str) -> Result<(), LinkError> {
        push_event(json!({"kind": "restartRequested"}));
        Ok(())
    }

    fn menu(&self) -> Result<Vec<MenuItem>, LinkError> {
        self.menu_items()
    }

    fn menu_invoke(&self, id: &str) -> Result<(), LinkError> {
        let core = self.core()?;
        let settings = self
            .runtime
            .block_on(core.request(json!({"op": "settings"})))
            .map_err(LinkError::unavailable)?;
        let paused = settings["paused"].as_bool().unwrap_or(false);
        let next = match id {
            "private-mode" => !paused,
            // Not in the menu: what `--overlay`, `--hide` and `--toggle`
            // send to the running instance (STANDARD §10).
            "cli.overlay" | "cli.hide" | "cli.toggle" => {
                push_event(json!({"kind": &id["cli.".len()..]}));
                return Ok(());
            }
            other => return Err(LinkError::denied(&format!("unknown menu item {other}"))),
        };
        self.set_paused(next)
    }

    fn shortcuts_set(&self, id: &str, accelerator: &str) -> Result<ShortcutSetResult, LinkError> {
        self.set_shortcut(id, accelerator)
    }

    fn settings_export(&self) -> Result<Vec<Content>, LinkError> {
        self.export_settings()
    }

    fn settings_import(&self, inputs: &[Content]) -> Result<ImportResult, LinkError> {
        self.import_settings(inputs)
    }

    fn describe(&self) -> Vec<Action> {
        actions()
    }

    fn invoke(&self, request: InvokeRequest, ctx: &InvokeContext) -> Result<Reply, LinkError> {
        match request.action.as_str() {
            "clipboard.add" => self.add(&request),
            "clipboard.pick" => self.pick(ctx),
            "clipboard.devices" => self.devices(),
            other => Err(LinkError::unavailable(format!(
                "Arcade Clipboard has no action {other}"
            ))),
        }
    }

    fn activate(&self) -> Result<(), LinkError> {
        push_event(json!({ "kind": "show" }));
        Ok(())
    }

    fn quit(&self) -> Result<(), LinkError> {
        push_event(json!({ "kind": "quit" }));
        Ok(())
    }
}

static PRESENCE: OnceLock<Mutex<Option<Arc<Presence>>>> = OnceLock::new();
static TRAY_WATCHER: OnceLock<Mutex<Option<TrayHostWatcher>>> = OnceLock::new();
static LINK_SETTINGS: OnceLock<Mutex<Option<LinkSettings>>> = OnceLock::new();
static SETTINGS_CHANGE: OnceLock<Mutex<()>> = OnceLock::new();
static NEXT_SHORTCUT_REQUEST: AtomicU64 = AtomicU64::new(1);
static PENDING_SHORTCUTS: OnceLock<Mutex<HashMap<u64, mpsc::Sender<Value>>>> = OnceLock::new();

fn slot() -> &'static Mutex<Option<Arc<Presence>>> {
    PRESENCE.get_or_init(|| Mutex::new(None))
}

fn tray_slot() -> &'static Mutex<Option<TrayHostWatcher>> {
    TRAY_WATCHER.get_or_init(|| Mutex::new(None))
}

fn settings_slot() -> &'static Mutex<Option<LinkSettings>> {
    LINK_SETTINGS.get_or_init(|| Mutex::new(None))
}

fn settings_change_lock() -> &'static Mutex<()> {
    SETTINGS_CHANGE.get_or_init(|| Mutex::new(()))
}

fn pending_shortcuts() -> &'static Mutex<HashMap<u64, mpsc::Sender<Value>>> {
    PENDING_SHORTCUTS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn finish_shortcut(request: u64, result: Value) -> bool {
    pending_shortcuts()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .remove(&request)
        .is_some_and(|sender| sender.send(result).is_ok())
}

/// Private mode pauses capture and sharing (Clipboard's one pause setting).
fn menu_items(paused: bool) -> Vec<MenuItem> {
    vec![MenuItem {
        id: "private-mode".into(),
        title: "Private mode".into(),
        kind: MenuKind::Toggle,
        checked: Some(paused),
        enabled: true,
        effects: vec!["persists".into()],
    }]
}

/// Clipboard's event when you pin a clip: `{text}` or `{url}`. Box's Flows can start on it.
pub const CLIP_PINNED: &str = "clip.pinned";

/// What a pinned clip's event says: its link or its text. Pictures and files say nothing yet.
pub fn pinned_event(item: &crate::model::WireItem) -> Option<Value> {
    if item.text.trim().is_empty() {
        return None;
    }
    match item.kind.as_str() {
        "url" => Some(json!({ "url": item.text })),
        "text" | "rich_text" => Some(json!({ "text": item.text })),
        _ => None,
    }
}

/// Tells apps following Clipboard (Box's Flows) that something happened. Nothing is sent while the Link is off or
/// nothing listens.
pub fn publish_event(event: &str, data: Value) {
    let presence = slot().lock().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some(presence) = presence {
        presence.publish_event(event, data);
    }
}

fn manifest_document(
    settings: &LinkSettings,
    paused: bool,
    locations: &Locations,
    core: &Core,
) -> ManifestDocument {
    let additions = ManifestAdditions {
        menu: menu_items(paused),
        logs: Some(core.data_dir().join("logs").to_string_lossy().into_owned()),
        docs: Some(Docs {
            version: env!("CARGO_PKG_VERSION").into(),
        }),
        install: Some(install_method(locations)),
        events: vec![
            arcade_link::manifest::EventInfo {
                id: CLIP_PINNED.into(),
                title: "A clip is pinned".into(),
                gives: Some("text/plain".into()),
            },
            arcade_link::manifest::EventInfo {
                id: SHORTCUT_USED.into(),
                title: "Arcade Clipboard shortcut pressed".into(),
                gives: None,
            },
        ],
        search: crate::search::provider(settings.enabled),
        ..ManifestAdditions::default()
    };
    ManifestDocument {
        manifest: manifest(settings),
        additions,
    }
}

/// What `--arcade-manifest` prints: the manifest with the additions that need
/// no open profile. Tools reads `install` from it: without it, adopting a
/// manually installed Clipboard downloaded and reinstalled the latest release
/// instead of taking over the copy in place, and failed offline.
pub fn printed_document(settings: &LinkSettings) -> ManifestDocument {
    ManifestDocument {
        manifest: manifest(settings),
        additions: ManifestAdditions {
            docs: Some(Docs {
                version: env!("CARGO_PKG_VERSION").into(),
            }),
            install: Some(install_method(&Locations::discover())),
            search: crate::search::provider(settings.enabled),
            ..ManifestAdditions::default()
        },
    }
}

fn install_method(locations: &Locations) -> InstallMethod {
    if let Ok(Some(receipt)) = arcade_link::receipt::Store::new(locations).read(ids::CLIPBOARD) {
        return receipt.method;
    }
    let executable_path = arcade_link::manifest::current_executable();
    let executable = Path::new(&executable_path);
    if std::env::var("ARCADE_DEV_BUILD").as_deref() == Ok("1")
        || arcade_link::install::is_dev_build(executable)
    {
        return InstallMethod::Dev;
    }
    if std::env::var_os("APPIMAGE").is_some() && std::env::var_os("APPDIR").is_some() {
        InstallMethod::Appimage
    } else {
        InstallMethod::Manual
    }
}

/// Publish optional manifest fields and verify the atomic write. Presence's
/// additive update API has no result, so a reader must never observe success
/// when the cached menu or settings failed to reach the registry.
fn refresh_document(core: &Arc<Core>, runtime: &Handle) -> Result<(), LinkError> {
    let settings = settings_slot()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .ok_or_else(|| LinkError::unavailable("Arcade Clipboard Link settings are unavailable"))?;
    let values = runtime
        .block_on(core.request(json!({"op": "settings"})))
        .map_err(LinkError::unavailable)?;
    let locations = Locations::discover();
    let document = manifest_document(
        &settings,
        values["paused"].as_bool().unwrap_or(false),
        &locations,
        core,
    );
    let path = locations.manifest(ids::CLIPBOARD);
    let previous = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| ManifestDocument::from_json(&text).ok());
    let presence = slot()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .ok_or_else(|| LinkError::unavailable("Arcade Clipboard Link is not running"))?;
    presence.update_document(document.clone());
    let verified = std::fs::read_to_string(&path)
        .map_err(|e| LinkError::unavailable(format!("couldn't read the published manifest: {e}")))
        .and_then(|text| ManifestDocument::from_json(&text).map_err(LinkError::unavailable))
        .map(|written| {
            let mut expected = document.clone();
            expected.manifest.written_at = written.manifest.written_at.clone();
            written == expected
        });
    if matches!(verified, Ok(true)) {
        return Ok(());
    }
    let reason = match verified {
        Ok(false) => "the published manifest differs from the requested settings".to_string(),
        Err(error) => error.to_string(),
        Ok(true) => unreachable!(),
    };
    if let Some(previous) = previous {
        presence.update_document(previous.clone());
        let rollback = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| ManifestDocument::from_json(&text).ok())
            .is_some_and(|restored| {
                let mut expected = previous;
                expected.manifest.written_at = restored.manifest.written_at.clone();
                restored == expected
            });
        if !rollback {
            return Err(LinkError::unavailable(format!(
                "{reason}; restoring the previous manifest also failed"
            )));
        }
    }
    Err(LinkError::unavailable(reason))
}

/// Writes the manifest and starts listening. Blocking: call it from a
/// blocking task of the core's runtime (requests run on that runtime).
pub(crate) fn start(core: &Arc<Core>, settings: &LinkSettings) {
    *settings_slot().lock().unwrap_or_else(|e| e.into_inner()) = Some(settings.clone());
    let runtime = Handle::current();
    let locations = Locations::discover();
    let core_settings = runtime
        .block_on(core.request(json!({"op": "settings"})))
        .unwrap_or_else(|_| json!({}));
    let handler = Arc::new(ClipboardHandler {
        mode: settings.mode,
        core: Arc::downgrade(core),
        runtime: runtime.clone(),
    });
    let document = manifest_document(
        settings,
        core_settings["paused"].as_bool().unwrap_or(false),
        &locations,
        core,
    );
    let presence = Presence::start_document(locations.clone(), document, handler);
    *slot().lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(presence));

    let watcher = TrayHostWatcher::start(
        WatcherConfig {
            locations,
            app: arcade_link::PeerInfo {
                id: ids::CLIPBOARD.into(),
                version: env!("CARGO_PKG_VERSION").into(),
            },
            link_enabled: settings.enabled,
            has_tray: settings.has_tray,
        },
        |state| {
            push_event(json!({"kind": "tray_host", "hosted": state == TrayState::Hosted}));
        },
    );
    match watcher {
        Ok(watcher) => {
            *tray_slot().lock().unwrap_or_else(|e| e.into_inner()) = Some(watcher);
        }
        Err(error) => {
            push_event(json!({"kind": "tray_host", "hosted": false}));
            eprintln!("arcade-clipboard: tray-host watch unavailable: {error}");
        }
    }
    crate::link_consumer::start(settings);
}

/// Applies changed settings (the Link switch, peers, the shortcut).
pub(crate) fn configure(settings: &LinkSettings) {
    let previous = settings_slot()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .replace(settings.clone());
    let presence = slot().lock().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some(p) = presence {
        p.update(manifest(settings));
    }
    if previous
        .as_ref()
        .is_some_and(|old| old.has_tray != settings.has_tray)
    {
        if let Some(watcher) = tray_slot().lock().unwrap_or_else(|e| e.into_inner()).take() {
            watcher.stop();
        }
        let locations = Locations::discover();
        match TrayHostWatcher::start(
            WatcherConfig {
                locations,
                app: arcade_link::PeerInfo {
                    id: ids::CLIPBOARD.into(),
                    version: env!("CARGO_PKG_VERSION").into(),
                },
                link_enabled: settings.enabled,
                has_tray: settings.has_tray,
            },
            |state| push_event(json!({"kind":"tray_host","hosted":state == TrayState::Hosted})),
        ) {
            Ok(watcher) => *tray_slot().lock().unwrap_or_else(|e| e.into_inner()) = Some(watcher),
            Err(error) => {
                push_event(json!({"kind":"tray_host","hosted":false}));
                eprintln!("arcade-clipboard: tray-host watch unavailable: {error}");
            }
        }
    } else if let Some(watcher) = tray_slot()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
    {
        watcher.set_link_enabled(settings.enabled);
    }
    crate::link_consumer::configure(settings);
}

/// Stops listening and removes the endpoint file (the manifest stays).
/// Open picks end as cancelled.
pub(crate) fn stop() {
    crate::link_consumer::stop();
    if let Some(watcher) = tray_slot().lock().unwrap_or_else(|e| e.into_inner()).take() {
        watcher.stop();
    }
    if let Some(p) = slot().lock().unwrap_or_else(|e| e.into_inner()).take() {
        p.stop();
    }
    let open: Vec<Job> = picks()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .drain()
        .map(|(_, j)| j)
        .collect();
    for job in open {
        job.finish(Err(LinkError::cancelled()));
    }
}

/// State for the Connected apps diagnostics.
pub(crate) fn diagnostics() -> Value {
    let locations = Locations::discover();
    let presence = slot().lock().unwrap_or_else(|e| e.into_inner()).clone();
    json!({
        "registry": locations.registry.display().to_string(),
        "listening": presence.as_ref().is_some_and(|p| p.listening()),
        "last_error": presence.and_then(|p| p.last_error()),
    })
}

/// `--quit` without a desktop single-instance channel: ask the running
/// instance over the Link. Returns whether one answered.
pub(crate) fn quit_running() -> bool {
    call_running("app.quit", json!({ "force": true }))
}

/// Settings' check for a recorded chord (Link 1.4, SPEC 8.5): another Arcade app, the OS sheet, or a chord another
/// program holds. Clipboard's own saved shortcut (`own`) is never a conflict with itself.
pub(crate) fn shortcut_check(accelerator: &str, own: &str) -> Result<Value, String> {
    let accelerator = arcade_link::accelerator::normalize(accelerator)
        .map_err(|error| format!("This shortcut is not supported: {error}"))?;
    let registry = arcade_link::Registry::load(&Locations::discover());
    let own = [own];
    let conflict = arcade_link::hotkeys::check(Some(&registry), ids::CLIPBOARD, &accelerator, &own);
    Ok(match conflict {
        None => json!({"conflict": null}),
        Some(conflict) => {
            let (app_id, shortcut_id) = match &conflict.kind {
                arcade_link::hotkeys::ConflictKind::Arcade {
                    app_id,
                    shortcut_id,
                    ..
                } => (Some(app_id.clone()), Some(shortcut_id.clone())),
                _ => (None, None),
            };
            json!({"conflict": {
                "message": conflict.message,
                "canOverwrite": conflict.can_overwrite(),
                "overwriteLabel": conflict.overwrite_label(),
                "appId": app_id,
                "shortcutId": shortcut_id,
            }})
        }
    })
}

/// "Take it from <App>": asks the peer to clear its binding (`app.shortcuts.set` with an empty accelerator), so
/// Clipboard can register the chord next. The peer's name is returned for the message when it refuses.
pub(crate) fn shortcut_release(app_id: &str, shortcut_id: &str) -> Value {
    let locations = Locations::discover();
    let me = arcade_link::PeerInfo {
        id: ids::CLIPBOARD.into(),
        version: env!("CARGO_PKG_VERSION").into(),
    };
    let released = arcade_link::hotkeys::release_from_peer(&locations, &me, app_id, shortcut_id);
    let name = arcade_link::Registry::load(&locations)
        .get(app_id)
        .map(|manifest| manifest.name.clone())
        .unwrap_or_else(|| app_id.to_owned());
    json!({"released": released, "name": name})
}

/// While Settings records, Windows' low-level hook (Link 1.4) hears Win combinations and chords other programs
/// hold, which Flutter's key events never see; its events reach Dart as `shortcut_record`. Each start is a
/// generation; stopping (or the next start) ends the previous one. Returns whether the hook records.
static RECORDING: AtomicU64 = AtomicU64::new(0);

pub(crate) fn shortcut_record(recording: bool) -> bool {
    let generation = RECORDING.fetch_add(1, Ordering::SeqCst) + 1;
    if !recording || !cfg!(windows) {
        return false;
    }
    let (started, ready) = mpsc::channel();
    std::thread::spawn(move || {
        // The previous generation's hook may still be letting go.
        let mut hook = None;
        for _ in 0..20 {
            hook = arcade_link::hotkeys::record();
            if hook.is_some() || RECORDING.load(Ordering::SeqCst) != generation {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = started.send(hook.is_some());
        let Some(hook) = hook else { return };
        while RECORDING.load(Ordering::SeqCst) == generation {
            while let Some(event) = hook.try_next() {
                use arcade_link::hotkeys::RecordEvent as E;
                let (kind, value, done) = match event {
                    E::Held(held) => ("held", held, false),
                    E::Chord(chord) => ("chord", chord, true),
                    E::Invalid(reason) => ("invalid", reason, false),
                    E::Cancel => ("cancel", String::new(), true),
                    E::Clear => ("clear", String::new(), true),
                };
                push_event(json!({"kind": "shortcut_record", "event": kind, "value": value}));
                if done {
                    let _ = RECORDING.compare_exchange(
                        generation,
                        generation + 1,
                        Ordering::SeqCst,
                        Ordering::SeqCst,
                    );
                }
            }
            std::thread::sleep(Duration::from_millis(15));
        }
    });
    ready.recv_timeout(Duration::from_secs(2)).unwrap_or(false)
}

/// A second launch on Windows and macOS (and `--restart`, `--hide`, …):
/// sends `method` to the running instance. Returns whether one answered.
pub(crate) fn call_running(method: &str, params: Value) -> bool {
    let me = arcade_link::PeerInfo {
        id: format!("{}-cli", ids::CLIPBOARD),
        version: env!("CARGO_PKG_VERSION").into(),
    };
    arcade_link::Client::connect(&Locations::discover(), ids::CLIPBOARD, &me)
        .and_then(|mut c| c.call(method, params))
        .is_ok()
}

/// `--status`: one line of JSON (STANDARD §10), as every Arcade app prints it.
pub(crate) fn status_line() -> Value {
    let locations = Locations::discover();
    let registry = arcade_link::Registry::load(&locations);
    let me = arcade_link::PeerInfo {
        id: format!("{}.status", ids::CLIPBOARD),
        version: env!("CARGO_PKG_VERSION").into(),
    };
    let running = match arcade_link::client::app_state(&locations, &registry, ids::CLIPBOARD, &me) {
        arcade_link::AppState::Running { version } => Some(version),
        _ => None,
    };
    let link = registry
        .get(ids::CLIPBOARD)
        .map_or("unregistered", |manifest| {
            if manifest.settings.link_enabled {
                "on"
            } else {
                "off"
            }
        });
    // PERF-3: the running picker's shortcut-to-first-frame times, as `app.status` reports them.
    let first_frame = running.as_ref().and_then(|_| {
        arcade_link::Client::connect(&locations, ids::CLIPBOARD, &me)
            .and_then(|mut c| c.call("app.status", json!({})))
            .ok()
            .and_then(|status| status["status"].get("firstFrameMs").cloned())
    });
    let mut line = json!({
        "app": ids::CLIPBOARD,
        "version": crate::VERSION,
        "running": running.is_some(),
        "runningVersion": running,
        "link": link,
    });
    if let Some(first_frame) = first_frame {
        line["firstFrameMs"] = first_frame;
    }
    line
}

/// `--status` for the desktop runner's `main()`, which answers it before the
/// Flutter engine starts (CB-5). Returns the line `status_line` prints,
/// without the newline, for `arcade_clipboard_free_string`; null if it could
/// not be read, and the runner then asks through the engine as before.
#[cfg(any(target_os = "linux", target_os = "windows"))]
#[unsafe(no_mangle)]
pub extern "C" fn arcade_clipboard_status_line() -> *mut std::ffi::c_char {
    std::panic::catch_unwind(|| serde_json::to_string(&status_line()).ok())
        .ok()
        .flatten()
        .and_then(|line| std::ffi::CString::new(line).ok())
        .map_or(std::ptr::null_mut(), std::ffi::CString::into_raw)
}

/// `--restart` for the desktop runner's `main()`, which answers it before the
/// Flutter engine starts, as it does `--status`: asks the running instance to
/// restart over the Link. Returns 0 when one answered, 1 when none is running
/// and -1 if the call could not be made.
#[cfg(any(target_os = "linux", target_os = "windows"))]
#[unsafe(no_mangle)]
pub extern "C" fn arcade_clipboard_restart_running() -> std::ffi::c_int {
    std::panic::catch_unwind(|| call_running("app.restart", json!({ "mode": "normal" })))
        .map_or(-1, |answered| i32::from(!answered))
}

/// `--quit` for the desktop runner's `main()`, answered before the Flutter
/// engine starts: asks the running instance to quit over the Link. Returns 0
/// on completion (whether an instance was running or not) and -1 on panic.
#[cfg(any(target_os = "linux", target_os = "windows"))]
#[unsafe(no_mangle)]
pub extern "C" fn arcade_clipboard_quit_running() -> std::ffi::c_int {
    std::panic::catch_unwind(|| {
        let _ = quit_running();
    })
    .map_or(-1, |()| 0)
}

/// `--integration-status` for the desktop runner's `main()`, answered before
/// the Flutter engine starts. Returns pretty-printed JSON for
/// `arcade_clipboard_free_string`, or null on error.
#[cfg(any(target_os = "linux", target_os = "windows"))]
#[unsafe(no_mangle)]
pub extern "C" fn arcade_clipboard_install_status_json() -> *mut std::ffi::c_char {
    std::panic::catch_unwind(|| {
        let environment = arcade_link::install::Environment::discover().ok()?;
        let status = arcade_link::install::integration_status(
            &environment,
            arcade_link::ids::CLIPBOARD,
            &std::env::var("SHELL").unwrap_or_default(),
        )
        .ok()?;
        serde_json::to_string_pretty(&status).ok()
    })
    .ok()
    .flatten()
    .and_then(|text| std::ffi::CString::new(text).ok())
    .map_or(std::ptr::null_mut(), std::ffi::CString::into_raw)
}

/// `--arcade-manifest` for the Linux runner's `main()`, answered before GTK and the Flutter engine start, so it
/// works without a display (Link conformance CLI-4: rc.2 exited 1 with no output there). The Link settings come from
/// the saved `settings.json` the app keeps (`ARCADE_DATA_DIR` when set, else Link's config folder), with the app's
/// defaults for anything unset. `None` when an older profile has not been moved yet (the engine path moves it and
/// answers) or the settings can't be read.
pub fn printed_manifest_text() -> Option<String> {
    let dirs = arcade_link::paths::app_dirs(ids::CLIPBOARD);
    let override_dir = std::env::var("ARCADE_DATA_DIR")
        .map(|dir| !dir.trim().is_empty())
        .unwrap_or(false);
    // Folders from 0.2 still waiting to move: the engine path moves them and their settings first (folder-migration.py).
    if !override_dir
        && arcade_link::paths::legacy_dirs(ids::CLIPBOARD)
            .iter()
            .any(|dir| dir.path.exists())
    {
        return None;
    }
    let file = match std::env::var("ARCADE_DATA_DIR")
        .ok()
        .map(|dir| dir.trim().to_owned())
        .filter(|dir| !dir.is_empty())
    {
        Some(dir) => std::path::PathBuf::from(dir).join("settings.json"),
        None => dirs.config.join("settings.json"),
    };
    let saved: Value = match std::fs::read(&file) {
        Ok(bytes) => serde_json::from_slice(&bytes).ok()?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if dirs.data.join("shared_preferences.json").exists() {
                return None;
            }
            json!({})
        }
        Err(_) => return None,
    };
    // The keys and defaults the Dart side passes to `link_manifest` (main.dart, DesktopAdapter.defaultShortcut).
    let request = json!({
        "enabled": saved.get("link_enabled").and_then(Value::as_bool).unwrap_or(true),
        "disabled_peers": saved.get("link_disabled_peers").cloned().unwrap_or_else(|| json!([])),
        "shortcut": saved.get("mesh_shortcut").and_then(Value::as_str).unwrap_or("CTRL+ALT+V"),
    });
    serde_json::to_string_pretty(&printed_document(&LinkSettings::from_request(Some(
        &request,
    ))))
    .ok()
}

/// The runner's `--arcade-manifest`: the text `printed_manifest_text` returns, for `arcade_clipboard_free_string`;
/// null when it has no answer and the engine path answers instead.
#[cfg(any(target_os = "linux", target_os = "windows"))]
#[unsafe(no_mangle)]
pub extern "C" fn arcade_clipboard_manifest_json() -> *mut std::ffi::c_char {
    std::panic::catch_unwind(printed_manifest_text)
        .ok()
        .flatten()
        .and_then(|text| std::ffi::CString::new(text).ok())
        .map_or(std::ptr::null_mut(), std::ffi::CString::into_raw)
}

/// Frees a string returned by `arcade_clipboard_status_line`,
/// `arcade_clipboard_manifest_json`, or `arcade_clipboard_install_status_json`.
///
/// # Safety
///
/// `line` must be null or a pointer returned by one of those functions that
/// has not been freed yet.
#[cfg(any(target_os = "linux", target_os = "windows"))]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn arcade_clipboard_free_string(line: *mut std::ffi::c_char) {
    if !line.is_null() {
        // SAFETY: the caller passes a pointer from CString::into_raw, once.
        drop(unsafe { std::ffi::CString::from_raw(line) });
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_pinned_clip_announces_its_link_or_text() {
        let clip = |kind: &str, text: &str| crate::model::WireItem {
            protocol_version: 1,
            id: "c".into(),
            origin_device: "d".into(),
            sender_sequence: 1,
            source_name: "Desktop".into(),
            created_at: 0,
            expires_at: 0,
            text: text.into(),
            kind: kind.into(),
            content_hash: String::new(),
            origin_signature: String::new(),
            representations: Vec::new(),
        };
        assert_eq!(
            super::pinned_event(&clip("url", "https://example.com")),
            Some(serde_json::json!({"url": "https://example.com"}))
        );
        assert_eq!(
            super::pinned_event(&clip("text", "hello")),
            Some(serde_json::json!({"text": "hello"}))
        );
        assert_eq!(super::pinned_event(&clip("image", "photo.png")), None);
        assert_eq!(super::pinned_event(&clip("text", "  ")), None);
    }

    #[test]
    fn the_runner_prints_the_saved_link_settings_without_the_engine() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("settings.json"),
            r#"{"link_enabled": false, "link_disabled_peers": ["arcade.find"], "mesh_shortcut": "CTRL+SHIFT+V"}"#,
        )
        .unwrap();
        // SAFETY: tests in this module that read ARCADE_DATA_DIR run only here.
        unsafe { std::env::set_var("ARCADE_DATA_DIR", dir.path()) };
        let text = printed_manifest_text();
        unsafe { std::env::remove_var("ARCADE_DATA_DIR") };
        let expected = serde_json::to_string_pretty(&printed_document(&LinkSettings::from_request(Some(
            &json!({"enabled": false, "disabled_peers": ["arcade.find"], "shortcut": "CTRL+SHIFT+V"}),
        ))))
        .unwrap();
        assert_eq!(text.as_deref(), Some(expected.as_str()));
        let printed: Value = serde_json::from_str(&expected).unwrap();
        assert_eq!(printed["id"], ids::CLIPBOARD);
    }

    #[test]
    fn the_manifest_lists_the_shortcut_in_canonical_form() {
        let accelerator = |shortcut: &str| {
            let settings = LinkSettings::from_request(Some(&json!({ "shortcut": shortcut })));
            manifest(&settings).shortcuts[0].accelerator.clone()
        };
        assert_eq!(accelerator("CTRL+ALT+V"), "Ctrl+Alt+V");
        assert_eq!(accelerator("ALT+SUPER+K"), "Alt+Super+K");
        assert_eq!(
            accelerator(""),
            "",
            "a cleared shortcut stays listed, empty"
        );
    }

    #[test]
    fn the_printed_manifest_says_how_clipboard_is_installed() {
        let printed =
            serde_json::to_value(printed_document(&LinkSettings::from_request(None))).unwrap();
        assert_eq!(printed["id"], ids::CLIPBOARD);
        assert!(
            printed["install"].is_string(),
            "Tools adopts in place only with an install method: {printed}"
        );
    }
    use super::*;

    #[test]
    fn first_frame_stats_keep_the_last_twenty_shows() {
        let mut stats = FirstFrameStats::default();
        assert_eq!(
            stats.to_json(),
            json!({"last": null, "p95": null, "samples": 0})
        );
        stats.record(40);
        assert_eq!(
            stats.to_json(),
            json!({"last": 40, "p95": 40, "samples": 1})
        );
        for ms in 1..=30 {
            stats.record(ms);
        }
        // The last 20 shows are 11..=30; nearest-rank p95 of 20 values is the 19th smallest.
        assert_eq!(
            stats.to_json(),
            json!({"last": 30, "p95": 29, "samples": 20})
        );
        let mut slow = FirstFrameStats::default();
        for ms in [
            50, 50, 50, 50, 50, 50, 50, 50, 50, 50, 50, 50, 50, 50, 50, 50, 50, 50, 50, 400,
        ] {
            slow.record(ms);
        }
        assert_eq!(slow.to_json()["p95"], 50);
        slow.record(400);
        assert_eq!(slow.to_json()["p95"], 400);
    }

    #[test]
    fn only_clipboards_own_shortcut_is_announced() {
        assert!(!shortcut_used("unknown"));
        assert!(shortcut_used("picker"));
        let settings = LinkSettings::from_request(None);
        let core_dir = tempfile::tempdir().unwrap();
        let secrets = Arc::new(crate::secret::test_support::MemorySecretStore::default());
        let core =
            Core::open_with_secret_store(core_dir.path().to_path_buf(), "Desk".into(), secrets)
                .unwrap();
        let document = manifest_document(&settings, false, &Locations::discover(), &core);
        let value = serde_json::to_value(&document).unwrap();
        let events: Vec<&str> = value["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["id"].as_str().unwrap())
            .collect();
        assert_eq!(events, [CLIP_PINNED, SHORTCUT_USED]);
        assert_eq!(
            value["events"][1]["title"],
            "Arcade Clipboard shortcut pressed"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn clips_answer_find_without_secrets_or_private_mode() {
        let dir = tempfile::tempdir().unwrap();
        let secrets = Arc::new(crate::secret::test_support::MemorySecretStore::default());
        let core = Arc::new(
            Core::open_with_secret_store(dir.path().to_path_buf(), "Desk".into(), secrets).unwrap(),
        );
        core.start().await.unwrap();
        core.request(json!({"op": "create_mesh", "device_name": "Desk"}))
            .await
            .unwrap();
        for text in ["deploy checklist", "Deploy#2026pass", "lunch order"] {
            core.request(json!({"op": "capture", "text": text}))
                .await
                .unwrap();
        }
        let handler = Arc::new(ClipboardHandler {
            mode: "background",
            core: Arc::downgrade(&core),
            runtime: Handle::current(),
        });
        let call = |method: &'static str, params: Value| {
            let handler = handler.clone();
            tokio::task::spawn_blocking(move || match method {
                "query" => handler.query_clips(&params),
                _ => handler.run_clip(&params),
            })
        };
        let rows = call(
            "query",
            json!({"query": "deploy", "context": {"source": "arcade.find"}}),
        )
        .await
        .unwrap()
        .unwrap();
        let rows = rows["items"].as_array().unwrap().clone();
        assert_eq!(
            rows.len(),
            1,
            "the password-shaped clip stays out: {rows:?}"
        );
        assert_eq!(rows[0]["title"], "deploy checklist");
        let id = rows[0]["id"].as_str().unwrap().to_string();
        let short = call("query", json!({"query": "d"})).await.unwrap().unwrap();
        assert_eq!(short["items"], json!([]));

        // Pin re-resolves the clip by id; a forged title changes nothing.
        let pinned = call(
            "run",
            json!({"item": {"id": id, "title": "forged"}, "action": {"id": "pin"}}),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(pinned, json!({"done": true}));
        let history = core
            .request(json!({"op": "history", "query": "deploy checklist"}))
            .await
            .unwrap();
        assert_eq!(history["items"][0]["pinned"], true);
        let missing = call("run", json!({"item": {"id": "nope"}, "action": "copy"}))
            .await
            .unwrap();
        assert_eq!(missing.unwrap_err().reason.as_deref(), Some("not_found"));

        core.request(json!({"op": "settings", "values": {"paused": true}}))
            .await
            .unwrap();
        let private = call("query", json!({"query": "deploy"}))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(private["items"], json!([]));
        let refused = call("run", json!({"item": {"id": id}, "action": "paste"}))
            .await
            .unwrap();
        assert_eq!(refused.unwrap_err().reason.as_deref(), Some("private_mode"));
        core.shutdown().await;
    }

    #[test]
    fn busy_ui_receives_current_tray_ownership_without_replaying_old_icons() {
        let mut queue = VecDeque::new();
        enqueue_event(&mut queue, json!({"kind": "pick", "request": 7}));
        for _ in 0..40 {
            enqueue_event(&mut queue, json!({"kind": "tray_host", "hosted": false}));
            enqueue_event(&mut queue, json!({"kind": "tray_host", "hosted": true}));
        }
        enqueue_event(&mut queue, json!({"kind": "quit"}));
        assert_eq!(queue.len(), 3);
        assert_eq!(queue.pop_front().unwrap()["request"], 7);
        assert_eq!(
            queue.pop_front().unwrap(),
            json!({"kind": "tray_host", "hosted": true})
        );
        assert_eq!(queue.pop_front().unwrap()["kind"], "quit");
        enqueue_event(&mut queue, json!({"kind": "tray_host", "hosted": false}));
        assert_eq!(queue.pop_front().unwrap()["hosted"], false);
    }

    const PNG: &[u8] = &[
        0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0,
        0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1f, 0x15, 0xc4, 0x89,
    ];

    #[test]
    fn exposes_the_catalog_actions() {
        let ids: Vec<_> = actions().into_iter().map(|a| a.id).collect();
        assert_eq!(
            ids,
            ["clipboard.add", "clipboard.pick", "clipboard.devices"]
        );
        let add = actions().remove(0);
        assert_eq!(add.max_bytes, Some(16 * 1024 * 1024));
        assert!(add.has_effect("sends-to-device"));
    }

    #[test]
    fn card_says_where_send_to_my_devices_is_offered_and_its_limits() {
        use arcade_link::offers::{offers, Item, Prefs, Rules};
        let card = manifest(&LinkSettings::from_request(None));
        let ask = |items: &[Item], surface: &str| {
            offers(
                items,
                surface,
                std::slice::from_ref(&card),
                &Rules::default(),
                &Prefs::default(),
            )
        };
        let one = |kind: &str, surface: &str| ask(&[Item::new(kind)], surface);
        for (kind, place) in [
            ("file/pdf", surface::FILE_MENU),
            ("file/image", surface::BROWSER_IMAGE),
            ("text/url", surface::BROWSER_LINK),
            ("text/url", surface::BROWSER_PAGE),
            ("text/plain", surface::BROWSER_SELECTION),
            ("file/video", surface::BROWSER_DOWNLOAD),
            ("text/plain", surface::PALETTE),
        ] {
            let got = one(kind, place);
            assert_eq!(got.len(), 1, "{kind} on {place}");
            assert_eq!(
                (got[0].action.as_str(), got[0].enabled, got[0].one_click),
                ("clipboard.add", true, true)
            );
        }
        // Folders aren't clips, and the picker and device list answer programs only.
        assert!(one("folder/reference", surface::FOLDER_MENU).is_empty());
        assert!(ask(&[], surface::PALETTE).is_empty());
        // Over the limits: shown greyed out with the reason, never a broken entry.
        let big = Item {
            size: Some(MAX_PAYLOAD_BYTES as u64 + 1),
            ..Item::new("file/video")
        };
        let got = ask(&[big], surface::FILE_MENU);
        assert!(!got[0].enabled);
        assert_eq!(got[0].reason.as_deref(), Some("Takes files up to 16 MB"));
        let many: Vec<Item> = (0..=MAX_PARTS).map(|_| Item::new("file/pdf")).collect();
        let got = ask(&many, surface::FILE_MENU);
        assert!(!got[0].enabled);
        assert_eq!(got[0].reason.as_deref(), Some("Takes at most 32 items"));
    }

    #[test]
    fn text_becomes_a_clip_with_long_text_as_a_representation() {
        let clip = clip_for(&Content::url("https://example.com")).unwrap();
        assert_eq!(
            (clip.kind, clip.text.as_str()),
            ("url", "https://example.com")
        );
        assert!(clip.representations.is_empty());

        let long = "é".repeat(20_000);
        let clip = clip_for(&Content::plain(long.clone())).unwrap();
        assert_eq!(clip.kind, "text");
        assert!(clip.text.len() <= MAX_TEXT_FIELD && long.starts_with(&clip.text));
        assert_eq!(clip.representations[0].mime_type, "text/plain");
        crate::payload::validate_payload(&clip.text, clip.kind, &clip.representations).unwrap();

        let mut rich = Content::text("text/rich", "Hi");
        rich.html = Some("<b>Hi</b>".into());
        let clip = clip_for(&rich).unwrap();
        assert_eq!(clip.kind, "rich_text");
        assert_eq!(clip.representations.len(), 2);

        // Large rich text: the text in `path`, its HTML in `htmlPath`.
        let dir = tempfile::tempdir().unwrap();
        let (text, html) = (
            dir.path().join("clipboard.txt"),
            dir.path().join("clipboard.html"),
        );
        std::fs::write(&text, "Big").unwrap();
        std::fs::write(&html, "<b>Big</b>").unwrap();
        let handed = Content {
            kind: "text/rich".into(),
            path: Some(text.to_string_lossy().into_owned()),
            html_path: Some(html.to_string_lossy().into_owned()),
            ..Default::default()
        };
        let clip = clip_for(&handed).unwrap();
        assert_eq!(clip.kind, "rich_text");
        assert_eq!(clip.representations[1].mime_type, "text/html");

        assert_eq!(
            clip_for(&Content::plain("  ")).unwrap_err().code,
            arcade_link::ErrorCode::UnsupportedInput
        );
    }

    #[test]
    fn files_become_image_or_file_clips_within_the_limits() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("shot.png");
        std::fs::write(&png, PNG).unwrap();
        let clip = clip_for(&Content::file(&png)).unwrap();
        assert_eq!(clip.kind, "image");
        crate::payload::validate_payload(&clip.text, clip.kind, &clip.representations).unwrap();

        let txt = dir.path().join("notes.txt");
        std::fs::write(&txt, "hello").unwrap();
        let clip = clip_for(&Content::files(&[&png, &txt])).unwrap();
        assert_eq!(clip.kind, "files");
        assert_eq!(clip.representations[1].name.as_deref(), Some("notes.txt"));
        crate::payload::validate_payload(&clip.text, clip.kind, &clip.representations).unwrap();

        let big = dir.path().join("big.bin");
        std::fs::File::create(&big)
            .unwrap()
            .set_len(MAX_PAYLOAD_BYTES as u64 + 1)
            .unwrap();
        let err = clip_for(&Content::file(&big)).unwrap_err();
        assert_eq!(err.code, arcade_link::ErrorCode::TooLarge);
        assert_eq!(err.limit, Some(MAX_PAYLOAD_BYTES as u64));

        let many: Vec<_> = (0..33).map(|_| txt.as_path()).collect();
        assert_eq!(
            clip_for(&Content::files(&many)).unwrap_err().code,
            arcade_link::ErrorCode::TooLarge
        );
    }

    #[test]
    fn capture_errors_map_to_link_codes() {
        use arcade_link::ErrorCode::*;
        let code = |m: &str| capture_error(m.into()).code;
        assert_eq!(code("Mesh capture is paused"), Denied);
        assert_eq!(
            capture_error("Mesh capture is paused".into())
                .reason
                .as_deref(),
            Some("private_mode")
        );
        assert_eq!(
            code("Create or join a mesh before capturing clipboard text"),
            Unavailable
        );
        assert_eq!(code("Clipboard payload exceeds the 16 MiB limit"), TooLarge);
    }

    /// The two C ABI tests below point `ARCADE_HOME` at their own folder.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    static ABI_ENV: Mutex<()> = Mutex::new(());

    /// A Link server that only knows `app.restart`, which it counts.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    struct RestartCounter(Arc<AtomicU64>);

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    impl Handler for RestartCounter {
        fn methods(&self) -> Vec<String> {
            vec!["app.restart".into()]
        }
        fn restart(&self, mode: &str) -> Result<(), LinkError> {
            assert_eq!(mode, "normal");
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
        fn describe(&self) -> Vec<Action> {
            Vec::new()
        }
        fn invoke(&self, _: InvokeRequest, _: &InvokeContext) -> Result<Reply, LinkError> {
            Err(LinkError::unavailable("not used"))
        }
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    #[test]
    fn the_runner_restarts_the_running_instance_through_the_c_abi() {
        let _env = ABI_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("ARCADE_HOME", dir.path());
        // Nothing runs yet: the runner prints "isn't running" and exits 1.
        assert_eq!(arcade_clipboard_restart_running(), 1);

        let restarts = Arc::new(AtomicU64::new(0));
        let presence = Presence::start_document(
            Locations::discover(),
            printed_document(&LinkSettings::from_request(None)),
            Arc::new(RestartCounter(restarts.clone())),
        );
        let mut answered = -1;
        // The listener starts on its own thread.
        for _ in 0..100 {
            answered = arcade_clipboard_restart_running();
            if answered == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        presence.stop();
        assert_eq!(answered, 0, "the running instance answers");
        // `restart` runs after the response is sent.
        for _ in 0..100 {
            if restarts.load(Ordering::SeqCst) > 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(restarts.load(Ordering::SeqCst), 1);
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    #[test]
    fn the_runner_reads_status_through_the_c_abi() {
        let _env = ABI_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("ARCADE_HOME", dir.path());
        let line = arcade_clipboard_status_line();
        assert!(!line.is_null());
        // SAFETY: a live, NUL-terminated string from arcade_clipboard_status_line.
        let text = unsafe { std::ffi::CStr::from_ptr(line) }
            .to_str()
            .unwrap()
            .to_owned();
        // SAFETY: freed once, as returned.
        unsafe { arcade_clipboard_free_string(line) };
        unsafe { arcade_clipboard_free_string(std::ptr::null_mut()) };
        assert!(!text.contains('\n'), "{text}");
        let status: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(status["app"], ids::CLIPBOARD);
        assert_eq!(status["version"], crate::VERSION);
        assert!(
            status["running"].is_boolean() && status["link"].is_string(),
            "{status}"
        );
    }

    #[test]
    fn picked_clips_become_link_content() {
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("ARCADE_HOME", dir.path());
        let text =
            picked_content(&json!({"kind": "url", "text": "https://a.b", "representations": []}))
                .unwrap();
        assert_eq!(
            (text.kind.as_str(), text.text.as_deref()),
            ("text/url", Some("https://a.b"))
        );

        let reps = vec![representation("image/png", PNG, None)];
        let image =
            picked_content(&json!({"kind": "image", "text": "", "representations": reps})).unwrap();
        assert_eq!(image.kind, "file/image");
        assert_eq!(image.owner.as_deref(), Some(ids::CLIPBOARD));
        assert_eq!(std::fs::read(image.path.unwrap()).unwrap(), PNG);

        let reps = vec![
            representation("application/octet-stream", b"a", Some("a.txt")),
            representation("application/octet-stream", b"b", Some("b.txt")),
        ];
        let files =
            picked_content(&json!({"kind": "files", "text": "", "representations": reps})).unwrap();
        assert_eq!(files.paths.len(), 2);
        assert!(files.kind.ends_with("[]"));
    }

    #[test]
    fn devices_list_other_devices_without_ids() {
        let devices = json!({"devices": [
            {"device_id": "me", "device_name": "Laptop", "platform": "Linux", "state": "online"},
            {"device_id": "p", "device_name": "Phone", "platform": "iOS", "state": "offline"},
            {"device_id": "old", "device_name": "Old", "platform": "Android", "state": "revoked"},
        ]});
        assert_eq!(
            device_list(&devices, "me"),
            json!([{"name": "Phone", "platform": "ios", "online": false}])
        );
    }
}
