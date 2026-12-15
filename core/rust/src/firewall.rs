//! A firewall on the mesh owner's computer is the usual reason a phone can't
//! reach it to pair: CachyOS, for one, turns ufw on with incoming connections
//! denied. The invite then shows the one command that lets phones in.

use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Firewall {
    Ufw,
    Firewalld,
}

/// The firewall that is on, if any. Read without root: ufw's own config and
/// systemd's view of firewalld.
#[cfg(target_os = "linux")]
pub(crate) fn active() -> Option<Firewall> {
    if std::fs::read_to_string("/etc/ufw/ufw.conf").is_ok_and(|text| ufw_enabled(&text)) {
        return Some(Firewall::Ufw);
    }
    let firewalld = arcade_link::process::command("systemctl")
        .args(["is-active", "--quiet", "firewalld"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    firewalld.then_some(Firewall::Firewalld)
}

/// Whether ufw.conf turns ufw on at boot (`ENABLED=yes`, what `ufw enable` writes).
pub(crate) fn ufw_enabled(config: &str) -> bool {
    config.lines().any(|line| {
        let line = line.trim();
        let Some((key, value)) = line.split_once('=') else {
            return false;
        };
        key.trim() == "ENABLED" && value.trim().trim_matches('"').eq_ignore_ascii_case("yes")
    })
}

/// What the invite shows: the tool, the listener port and the command that
/// opens that one TCP port.
pub(crate) fn hint(firewall: Firewall, port: u16) -> Value {
    let (tool, command) = match firewall {
        Firewall::Ufw => (
            "ufw",
            format!("sudo ufw allow {port}/tcp comment 'Arcade Clipboard'"),
        ),
        Firewall::Firewalld => (
            "firewalld",
            format!(
                "sudo firewall-cmd --permanent --add-port={port}/tcp && sudo firewall-cmd --reload"
            ),
        ),
    };
    json!({"tool": tool, "port": port, "command": command})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ufw_counts_as_on_only_when_its_config_enables_it() {
        assert!(ufw_enabled("# comment\nENABLED=yes\nLOGLEVEL=low\n"));
        assert!(ufw_enabled("ENABLED = \"yes\"\n"));
        assert!(!ufw_enabled("ENABLED=no\n"));
        assert!(!ufw_enabled("# ENABLED=yes\n"));
        assert!(!ufw_enabled(""));
    }

    #[test]
    fn hint_names_the_tool_the_port_and_a_command_that_opens_only_it() {
        let ufw = hint(Firewall::Ufw, 47123);
        assert_eq!(ufw["tool"], "ufw");
        assert_eq!(ufw["port"], 47123);
        assert_eq!(
            ufw["command"],
            "sudo ufw allow 47123/tcp comment 'Arcade Clipboard'"
        );
        let firewalld = hint(Firewall::Firewalld, 47123);
        assert_eq!(firewalld["tool"], "firewalld");
        assert_eq!(
            firewalld["command"],
            "sudo firewall-cmd --permanent --add-port=47123/tcp && sudo firewall-cmd --reload"
        );
    }
}
