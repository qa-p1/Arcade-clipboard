//! Clipboard's sounds (Arcade Link SPEC §8.8): a copy, a clip reaching or arriving from another device, a paste
//! from history, pinning and deleting, and pairing a device. Link's player applies every rule (off, volume, the
//! OS's own sound settings and Do Not Disturb, bursts, at most one "synced" every 4 s); Clipboard only says what
//! happened. Phones have no Arcade Link, so there the player is silent.

use serde_json::Value;

/// Clipboard's own Sounds choices from the app's settings; `None` follows the choice made for all Arcade apps.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SoundSetting {
    pub enabled: Option<bool>,
    pub volume: Option<u8>,
    pub frequent: Option<bool>,
}

impl SoundSetting {
    /// The setting from `{"enabled": .., "volume": .., "frequent": ..}`; a missing or unreadable value follows
    /// the suite.
    pub fn from_json(value: &Value) -> SoundSetting {
        SoundSetting {
            enabled: value.get("enabled").and_then(Value::as_bool),
            volume: value
                .get("volume")
                .and_then(Value::as_u64)
                .filter(|v| *v <= 100)
                .map(|v| v as u8),
            frequent: value.get("frequent").and_then(Value::as_bool),
        }
    }
}

/// The sounds the Flutter app reports itself; everything else is heard from the core.
pub fn app_event(name: &str) -> Option<&'static str> {
    match name {
        "paste" => Some("clipboard.paste"),
        _ => None,
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod player {
    use super::SoundSetting;
    use arcade_link::sound::{AppOverride, Sounds};
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex, OnceLock};

    /// Clipboard's player, started on the first sound: the app waiting in the background never loads the sound
    /// library until something makes a sound.
    #[derive(Clone)]
    pub struct Player {
        cell: Arc<OnceLock<Sounds>>,
        app: Arc<Mutex<AppOverride>>,
        start: Arc<dyn Fn() -> Sounds + Send + Sync>,
    }

    impl Player {
        /// The player through the system's sound output; it adds Clipboard to the Windows Sound panel when it
        /// starts.
        pub fn system(data: PathBuf) -> Player {
            Player::new(Arc::new(move || {
                let id = arcade_link::ids::CLIPBOARD;
                let _ = arcade_link::sound::register(id, "Arcade Clipboard", &data);
                Sounds::start(id, &arcade_link::Locations::discover())
            }))
        }

        pub fn new(start: Arc<dyn Fn() -> Sounds + Send + Sync>) -> Player {
            Player {
                cell: Arc::new(OnceLock::new()),
                app: Arc::new(Mutex::new(AppOverride::default())),
                start,
            }
        }

        pub fn play(&self, event_id: &str) {
            self.cell
                .get_or_init(|| {
                    let s = (self.start)();
                    s.set_override(*self.app.lock().unwrap_or_else(|e| e.into_inner()));
                    s
                })
                .play(event_id);
        }

        /// Settings changed: the next sound follows the new choices.
        pub fn set(&self, s: &SoundSetting) {
            let app = AppOverride {
                enabled: s.enabled,
                volume: s.volume.map(|v| v.min(100)),
                frequent: s.frequent,
            };
            *self.app.lock().unwrap_or_else(|e| e.into_inner()) = app;
            if let Some(sounds) = self.cell.get() {
                sounds.set_override(app);
            }
        }

        #[cfg(test)]
        pub fn sync(&self) {
            if let Some(s) = self.cell.get() {
                s.sync();
            }
        }
    }
}

#[cfg(any(target_os = "android", target_os = "ios"))]
mod player {
    use super::SoundSetting;
    use std::path::PathBuf;

    /// Phones make no Arcade sounds.
    #[derive(Clone, Default)]
    pub struct Player;

    impl Player {
        pub fn system(_data: PathBuf) -> Player {
            Player
        }
        pub fn play(&self, _event_id: &str) {}
        pub fn set(&self, _s: &SoundSetting) {}
    }
}

pub use player::Player;

#[cfg(all(test, not(any(target_os = "android", target_os = "ios"))))]
pub mod testing {
    use super::Player;
    use arcade_link::sound::testing::Recorder;
    use arcade_link::sound::{Options, OsGates, Sounds};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    /// A player that records what it would play, outside the startup quiet window.
    pub fn recorder(os: fn() -> OsGates) -> (Recorder, Player) {
        let rec = Recorder::default();
        let r = rec.clone();
        let p = Player::new(Arc::new(move || {
            let dir = tempfile::tempdir().unwrap().keep();
            let options = Options {
                started: Instant::now() - Duration::from_secs(5),
                os,
                ..Options::default()
            };
            Sounds::with(
                "arcade.clipboard",
                &arcade_link::Locations::under(&dir),
                Box::new(r.clone()),
                options,
            )
        }));
        (rec, p)
    }

    pub fn clips(rec: &Recorder) -> Vec<String> {
        rec.events().into_iter().map(|e| e.0).collect()
    }
}

#[cfg(all(test, not(any(target_os = "android", target_os = "ios"))))]
mod tests {
    use super::testing::{clips, recorder};
    use super::*;
    use arcade_link::sound::OsGates;
    use serde_json::json;
    use std::time::Duration;

    fn gap() {
        std::thread::sleep(Duration::from_millis(110));
    }

    #[test]
    fn copy_burst_decays_and_received_is_silent_under_dnd() {
        let (rec, p) = recorder(OsGates::default);
        for _ in 0..10 {
            p.play("clipboard.copy");
            std::thread::sleep(Duration::from_millis(200));
        }
        p.sync();
        let events = rec.events();
        assert!(events.len() >= 9, "{events:?}");
        assert!(
            events.last().unwrap().1 < events[0].1,
            "repeated copies get quieter: {events:?}"
        );
        let dnd = || OsGates {
            dnd: true,
            ..OsGates::default()
        };
        let (rec, p) = recorder(dnd);
        p.play("clipboard.received");
        gap();
        p.play("clipboard.paste");
        p.sync();
        assert_eq!(
            clips(&rec),
            ["select"],
            "a clip from another device is silent under Do Not Disturb"
        );
    }

    #[test]
    fn synced_plays_at_most_once_every_four_seconds() {
        let (rec, p) = recorder(OsGates::default);
        for _ in 0..5 {
            p.play("clipboard.synced");
            gap();
        }
        p.sync();
        assert_eq!(clips(&rec), ["synced"]);
    }

    #[test]
    fn settings_and_bad_values_follow_the_suite() {
        assert_eq!(SoundSetting::from_json(&json!({})), SoundSetting::default());
        assert_eq!(
            SoundSetting::from_json(&json!({"enabled": false, "volume": 75, "frequent": true})),
            SoundSetting {
                enabled: Some(false),
                volume: Some(75),
                frequent: Some(true)
            }
        );
        assert_eq!(
            SoundSetting::from_json(&json!({"enabled": "no", "volume": 400, "frequent": 1})),
            SoundSetting::default()
        );
        assert_eq!(app_event("paste"), Some("clipboard.paste"));
        assert_eq!(
            app_event("clipboard.delete"),
            None,
            "the app can't play other sounds"
        );
        let (rec, p) = recorder(OsGates::default);
        p.set(&SoundSetting {
            enabled: Some(false),
            ..SoundSetting::default()
        });
        p.play("clipboard.pin");
        p.sync();
        assert!(clips(&rec).is_empty());
    }
}
