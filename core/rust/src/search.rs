//! Clipboard as a live search provider for Arcade Find's root search (Link 1.4 search provider, protocol 1).
//!
//! Clips are private, so this answers far less than the picker shows: only queries of two or more characters,
//! nothing at all in Private mode, never a clip that looks like a password, key or token (or that a password manager
//! marked), and only a short snippet of each clip. `search.run` reads the clip again from the store and never trusts
//! the caller's copy. The ranking Clipboard keeps for its own picker stays on this computer: a row's `score` uses
//! only whether the clip is pinned, how well it matches and how recently it was copied.

use crate::model::HistoryItem;
use serde_json::{json, Value};

/// Shortest query Clipboard answers (contract: >= 2 characters).
pub(crate) const MIN_QUERY_CHARS: usize = 2;
/// Rows asked for when the caller says nothing, and the most it may ask for.
pub(crate) const DEFAULT_LIMIT: usize = 8;
pub(crate) const MAX_LIMIT: usize = 20;
/// Callers wait 120 ms at most; the encrypted history is scanned for at most this long.
pub(crate) const SCAN_BUDGET_MS: u64 = 60;
/// A title is one line of at most this many characters; a subtitle stays short.
const TITLE_CHARS: usize = 80;

/// The manifest's `search` field while Link is on: a live provider, section "Clips", kind `clip`.
pub(crate) fn provider(link_enabled: bool) -> Option<arcade_link::search::SearchProvider> {
    link_enabled.then(|| arcade_link::search::SearchProvider::live("Clips", &["clip"]))
}

#[cfg(test)]
pub(crate) fn manifest_field() -> Value {
    serde_json::to_value(provider(true)).unwrap()
}

/// MIME types that password managers and the system put on secrets they copy. Clipboard doesn't keep such clips
/// today; this keeps one out of the provider even if an older build or another device stored it.
const CONCEALED_TYPES: &[&str] = &[
    "x-kde-passwordmanagerhint",
    "org.nspasteboard.concealedtype",
    "org.nspasteboard.transienttype",
    "excludeclipboardcontentfrommonitorprocessing",
    "canincludeinclipboardhistory",
    "application/x-arcade-sensitive",
];

/// A validated `search.query` request.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Query {
    pub text: String,
    pub limit: usize,
}

impl Query {
    /// `None` when there's nothing to answer (too short); `Err` for malformed params.
    pub(crate) fn parse(params: &Value) -> Result<Option<Query>, &'static str> {
        let text = match params.get("query") {
            Some(Value::String(text)) => text.trim().to_string(),
            _ => return Err("invalid_params"),
        };
        let limit = match params.get("limit") {
            None | Some(Value::Null) => DEFAULT_LIMIT,
            Some(v) => v
                .as_u64()
                .ok_or("invalid_params")?
                .clamp(1, MAX_LIMIT as u64) as usize,
        };
        if text.chars().count() < MIN_QUERY_CHARS {
            return Ok(None);
        }
        Ok(Some(Query { text, limit }))
    }
}

/// The clip's id and action from a `search.run` request (the clip is looked up again by id).
pub(crate) fn run_target(params: &Value) -> Result<(String, String), &'static str> {
    let item = params.get("item").ok_or("invalid_params")?;
    let id = item
        .as_str()
        .or_else(|| item.get("id").and_then(Value::as_str))
        .filter(|id| !id.is_empty() && id.len() <= 128)
        .ok_or("invalid_params")?;
    let action = match params.get("action") {
        Some(Value::String(a)) => a.as_str(),
        Some(a) => a
            .get("id")
            .and_then(Value::as_str)
            .ok_or("invalid_params")?,
        None => "paste",
    };
    if !matches!(action, "paste" | "copy" | "pin") {
        return Err("unknown_action");
    }
    Ok((id.to_string(), action.to_string()))
}

/// Whether a clip may ever appear in another app's search.
pub(crate) fn shareable(item: &HistoryItem) -> bool {
    if item
        .representations
        .iter()
        .any(|r| CONCEALED_TYPES.contains(&r.mime_type.to_ascii_lowercase().as_str()))
    {
        return false;
    }
    !looks_secret(&item.text)
}

/// A password, key or token: kept out of the provider. Errs on hiding a clip.
pub(crate) fn looks_secret(text: &str) -> bool {
    let t = text.trim();
    if t.is_empty() {
        return false;
    }
    if t.contains("PRIVATE KEY-----")
        || t.contains("BEGIN OPENSSH PRIVATE KEY")
        || t.contains("BEGIN PGP PRIVATE")
    {
        return true;
    }
    // One token, no spaces: the shape of passwords, API keys and session tokens.
    if t.chars().any(char::is_whitespace) || t.len() < 8 || t.len() > 512 {
        return false;
    }
    const PREFIXES: &[&str] = &[
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "github_pat_",
        "glpat-",
        "sk-",
        "sk_live_",
        "sk_test_",
        "rk_live_",
        "pk_live_",
        "xoxb-",
        "xoxp-",
        "xoxa-",
        "xapp-",
        "AKIA",
        "ASIA",
        "AIza",
        "ya29.",
        "hf_",
        "npm_",
        "pypi-",
        "shpat_",
        "SG.",
        "eyJ",
    ];
    if PREFIXES.iter().any(|p| t.starts_with(p)) {
        return true;
    }
    let lower = t.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("file:")
        || t.starts_with('/')
    {
        return false;
    }
    let has_lower = t.chars().any(|c| c.is_ascii_lowercase());
    let has_upper = t.chars().any(|c| c.is_ascii_uppercase());
    let has_digit = t.chars().any(|c| c.is_ascii_digit());
    let has_symbol = t.chars().any(|c| c.is_ascii_punctuation());
    let classes = [has_lower, has_upper, has_digit, has_symbol]
        .iter()
        .filter(|b| **b)
        .count();
    // "Tr0ub4dor&3", "aB3xK9pQ2mZ7": mixed classes in one word read as a password.
    if t.len() >= 10 && classes >= 3 && has_digit {
        return true;
    }
    // Long hex or base64 runs (hashes, keys): 32+ characters of letters and digits mixed.
    t.len() >= 32
        && has_digit
        && (has_lower || has_upper)
        && t.chars()
            .all(|c| c.is_ascii_alphanumeric() || "+/=_-".contains(c))
}

/// How well `item` matches `needle` (lowercase): 3 starts with it, 2 a word starts with it, 1 contains it, 0 no.
fn match_quality(item: &HistoryItem, needle: &str) -> u8 {
    let mut best = 0;
    let mut candidates: Vec<&str> = vec![item.text.as_str()];
    candidates.extend(
        item.representations
            .iter()
            .filter_map(|r| r.name.as_deref()),
    );
    for haystack in candidates {
        let lower = haystack.to_lowercase();
        let Some(pos) = lower.find(needle) else {
            continue;
        };
        let quality = if lower.trim_start().starts_with(needle) {
            3
        } else if pos == 0
            || !lower[..pos]
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric)
        {
            2
        } else {
            1
        };
        best = best.max(quality);
    }
    best
}

/// The clips this provider may answer for `needle` (lowercase): matching text or file name, shareable.
pub(crate) fn matches(item: &HistoryItem, needle: &str) -> bool {
    match_quality(item, needle) > 0 && shareable(item)
}

/// The provider's own 0-100 ranking: match quality, pinned, and recency (half-life 14 days).
pub(crate) fn score(item: &HistoryItem, needle: &str, now: i64) -> u8 {
    let quality = f64::from(match_quality(item, needle)) * 20.0; // 20, 40, 60
    let age_days = ((now - item.created_at).max(0) as f64) / 86_400_000.0;
    let recency = 30.0 * 0.5f64.powf(age_days / 14.0);
    let pinned = if item.pinned { 10.0 } else { 0.0 };
    (quality + recency + pinned).round().clamp(0.0, 100.0) as u8
}

fn kind_label(kind: &str) -> &'static str {
    match kind {
        "url" => "Link",
        "image" => "Image",
        "file" | "files" => "File",
        "rich_text" => "Formatted text",
        _ => "Text",
    }
}

/// A snippet: the first non-empty line, at most [`TITLE_CHARS`] characters.
fn snippet(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or_default();
    let mut out: String = line.chars().take(TITLE_CHARS).collect();
    if line.chars().count() > TITLE_CHARS {
        out.push('…');
    }
    out
}

fn title(item: &HistoryItem) -> String {
    let text = snippet(&item.text);
    if !text.is_empty() {
        return text;
    }
    let names: Vec<&str> = item
        .representations
        .iter()
        .filter_map(|r| r.name.as_deref())
        .collect();
    match names.as_slice() {
        [] => kind_label(&item.kind).to_string(),
        [one] => snippet(one),
        [first, rest @ ..] => format!("{} and {} more", snippet(first), rest.len()),
    }
}

fn subtitle(item: &HistoryItem, now: i64) -> String {
    let age = (now - item.created_at).max(0) / 1000;
    let when = match age {
        0..=59 => "just now".to_string(),
        60..=3599 => format!("{} min ago", age / 60),
        3600..=86_399 => format!("{} h ago", age / 3600),
        _ => format!("{} d ago", age / 86_400),
    };
    let pinned = if item.pinned { "Pinned · " } else { "" };
    format!("{pinned}{} · copied {when}", kind_label(&item.kind))
}

/// One SearchItem for a clip: a snippet, never the whole clip.
pub(crate) fn search_item(item: &HistoryItem, needle: &str, now: i64) -> Value {
    json!({
        "id": item.id,
        "title": title(item),
        "subtitle": subtitle(item, now),
        "kind": "clip",
        "score": score(item, needle, now),
        "actions": [
            {"id": "paste", "title": "Paste", "default": true, "effects": ["clipboard"]},
            {"id": "copy", "title": "Copy", "effects": ["clipboard"]},
            {"id": "pin", "title": "Pin", "effects": ["persists", "sends-to-device"]},
        ],
    })
}

/// The `search.query` answer: the best `limit` rows by score.
pub(crate) fn answer(items: &[HistoryItem], query: &Query, now: i64) -> Value {
    let needle = query.text.to_lowercase();
    let mut rows: Vec<(u8, &HistoryItem)> = items
        .iter()
        .filter(|i| matches(i, &needle))
        .map(|i| (score(i, &needle, now), i))
        .collect();
    // Stable: equal scores keep the store's order (pinned, then newest).
    rows.sort_by_key(|row| std::cmp::Reverse(row.0));
    rows.truncate(query.limit);
    json!({"items": rows.into_iter().map(|(_, i)| search_item(i, &needle, now)).collect::<Vec<_>>()})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::payload::RepresentationInfo;

    const NOW: i64 = 1_800_000_000_000;

    fn clip(id: &str, text: &str, kind: &str, age_days: i64, pinned: bool) -> HistoryItem {
        HistoryItem {
            id: id.into(),
            origin_device: "d".into(),
            source_name: "Device".into(),
            created_at: NOW - age_days * 86_400_000,
            expires_at: 0,
            text: text.into(),
            preview: text.into(),
            kind: kind.into(),
            pinned,
            size: text.len(),
            representations: vec![],
        }
    }

    #[test]
    fn short_queries_and_bad_params_are_not_answered() {
        assert_eq!(Query::parse(&json!({"query": "a"})), Ok(None));
        assert_eq!(Query::parse(&json!({"query": " a "})), Ok(None));
        assert_eq!(Query::parse(&json!({})), Err("invalid_params"));
        assert_eq!(Query::parse(&json!({"query": 3})), Err("invalid_params"));
        assert_eq!(
            Query::parse(&json!({"query": "ab", "limit": "x"})),
            Err("invalid_params")
        );
        assert_eq!(
            Query::parse(&json!({"query": "ab"})),
            Ok(Some(Query {
                text: "ab".into(),
                limit: 8
            }))
        );
        assert_eq!(
            Query::parse(&json!({"query": "ab", "limit": 500}))
                .unwrap()
                .unwrap()
                .limit,
            MAX_LIMIT
        );
        assert_eq!(
            Query::parse(&json!({"query": "ab", "limit": 0}))
                .unwrap()
                .unwrap()
                .limit,
            1
        );
    }

    #[test]
    fn secrets_never_leave() {
        for secret in [
            "ghp_abcdefghijklmnopqrstuvwxyz0123456789",
            "sk-proj-abc123DEF456",
            "AKIAIOSFODNN7EXAMPLE",
            "Tr0ub4dor&3x",
            "aB3xK9pQ2mZ7",
            "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.abc",
            "-----BEGIN RSA PRIVATE KEY-----\nMIIE...",
            "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
        ] {
            assert!(looks_secret(secret), "{secret} should be hidden");
        }
        for plain in [
            "meeting notes for tuesday",
            "https://example.com/Path/To/Page?id=42",
            "hello",
            "/home/me/Docs/Report2026.pdf",
            "cargo test -p arcade_core",
            "CamelCaseIdentifier",
        ] {
            assert!(!looks_secret(plain), "{plain} is not a secret");
        }
        let mut hinted = clip("1", "hunter two", "text", 0, false);
        hinted.representations.push(RepresentationInfo {
            mime_type: "x-kde-passwordmanagerhint".into(),
            size: 6,
            name: None,
        });
        assert!(!shareable(&hinted));
    }

    #[test]
    fn rows_are_snippets_ranked_by_match_pin_and_recency() {
        let long = format!("{}\nsecond line", "x".repeat(200));
        let items = vec![
            clip("old", "notes about the deploy", "text", 60, false),
            clip("new", "deploy checklist", "text", 0, false),
            clip("pin", "the deploy key is in the vault", "text", 30, true),
            clip("pw", "Deploy#2026pass", "text", 0, false),
            clip("long", &long, "text", 0, false),
            clip("none", "unrelated", "text", 0, false),
        ];
        let out = answer(
            &items,
            &Query {
                text: "Deploy".into(),
                limit: 8,
            },
            NOW,
        );
        let ids: Vec<&str> = out["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["new", "pin", "old"]);
        let first = &out["items"][0];
        assert_eq!(first["kind"], "clip");
        assert_eq!(first["title"], "deploy checklist");
        assert_eq!(first["subtitle"], "Text · copied just now");
        assert_eq!(first["actions"][0]["id"], "paste");
        assert_eq!(first["actions"][0]["default"], true);
        let actions: Vec<&str> = first["actions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["id"].as_str().unwrap())
            .collect();
        assert_eq!(actions, ["paste", "copy", "pin"]);
        assert!(out["items"][1]["subtitle"]
            .as_str()
            .unwrap()
            .starts_with("Pinned · "));
        let xs = answer(
            &items,
            &Query {
                text: "xxx".into(),
                limit: 8,
            },
            NOW,
        );
        let title = xs["items"][0]["title"].as_str().unwrap();
        assert_eq!(title.chars().count(), TITLE_CHARS + 1);
        assert!(!title.contains("second line"));
        let limited = answer(
            &items,
            &Query {
                text: "deploy".into(),
                limit: 1,
            },
            NOW,
        );
        assert_eq!(limited["items"].as_array().unwrap().len(), 1);
        for row in out["items"].as_array().unwrap() {
            assert!(row["score"].as_u64().unwrap() <= 100);
        }
    }

    #[test]
    fn file_clips_match_by_name() {
        let mut files = clip("f", "", "files", 1, false);
        for name in ["report.pdf", "photo.png"] {
            files.representations.push(RepresentationInfo {
                mime_type: "application/octet-stream".into(),
                size: 1,
                name: Some(name.into()),
            });
        }
        let out = answer(
            &[files],
            &Query {
                text: "repo".into(),
                limit: 8,
            },
            NOW,
        );
        assert_eq!(out["items"][0]["title"], "report.pdf and 1 more");
        assert_eq!(out["items"][0]["subtitle"], "File · copied 1 d ago");
    }

    #[test]
    fn run_requests_name_a_clip_and_a_known_action() {
        assert_eq!(
            run_target(&json!({"item": {"id": "c1", "title": "forged"}, "action": {"id": "copy"}})),
            Ok(("c1".into(), "copy".into()))
        );
        assert_eq!(
            run_target(&json!({"item": "c1", "action": "pin"})),
            Ok(("c1".into(), "pin".into()))
        );
        assert_eq!(
            run_target(&json!({"item": {"id": "c1"}})),
            Ok(("c1".into(), "paste".into()))
        );
        assert_eq!(
            run_target(&json!({"item": {"id": "c1"}, "action": "delete"})),
            Err("unknown_action")
        );
        assert_eq!(run_target(&json!({"item": {}})), Err("invalid_params"));
        assert_eq!(run_target(&json!({})), Err("invalid_params"));
    }

    #[test]
    fn the_manifest_names_a_live_clips_section() {
        assert_eq!(
            manifest_field(),
            json!({"mode": "live", "title": "Clips", "kinds": ["clip"]})
        );
    }
}
