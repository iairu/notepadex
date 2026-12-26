//! macOS' own sandbox: a profile given to `sandbox-exec`, of which the last
//! line that fits counts.

use crate::{Access, Held, Rules};
use std::fmt::Write;
use std::path::Path;
use std::process::Command;

const PROGRAM: &str = "/usr/bin/sandbox-exec";

pub fn support() -> Result<(), String> {
    if !Path::new(PROGRAM).exists() {
        return Err(format!("{PROGRAM} is missing."));
    }
    Ok(())
}

pub fn command(program: &Path, rules: &Rules, only: Option<u16>, held: Held) -> Command {
    let mut profile = profile(rules, only);
    if held == Held::Guest {
        profile.push_str(SERVICES);
        profile.push_str(FOR_GUESTS);
        if only.is_none() {
            // (the names of sites are looked up there)
            profile.push_str(
                "(allow network-outbound (literal \"/private/var/run/mDNSResponder\"))\n",
            );
        }
    }
    if held == Held::Code {
        if only.is_some() {
            // its programs, its debugger and its tests talk to each other
            profile.push_str("(allow network-outbound (remote ip \"localhost:*\"))\n");
        }
        profile.push_str(SERVICES);
    }
    let mut cmd = Command::new(PROGRAM);
    cmd.arg("-p").arg(profile).arg(program);
    cmd
}

/// Closes what starts programs for others: launchd, `open`, Docker, the
/// keys of ssh-agent and other terminals.
const SERVICES: &str = r##"(deny job-creation)
(deny lsopen)
(deny network-outbound
    (literal "/private/var/run/docker.sock")
    (regex #"/\.docker/")
    (regex #"/\.colima/")
    (regex #"/\.orbstack/")
    (regex #"^/private/tmp/com\.apple\.launchd\.")
    (regex #"^/private/tmp/tmux-"))
"##;

/// Sockets that are files, the clipboard and the keychain.
const FOR_GUESTS: &str = r##"(deny network-outbound (remote unix-socket (subpath "/")))
(deny mach-lookup
    (global-name-regex #"^com\.apple\.pasteboard\.")
    (global-name "com.apple.SecurityServer")
    (global-name "com.apple.securityd.xpc"))
"##;

/// `only`: the port on this computer that is all it may connect to.
fn profile(rules: &Rules, only: Option<u16>) -> String {
    // (events would let it ask the Finder for files)
    let mut out = String::from(
        "(version 1)\n(allow default)\n(deny appleevent-send)\n(deny file-write* (subpath \"/\"))\n",
    );
    for (path, access) in rules.outside_in() {
        let path = path.to_string_lossy();
        let path = path.replace('\\', "\\\\").replace('"', "\\\"");
        // (it fits the place itself too, file or folder)
        let place = format!("(subpath \"{path}\")");
        let _ = match access {
            Access::Closed => writeln!(out, "(deny file-read* file-write* {place})"),
            Access::Read => writeln!(
                out,
                "(deny file-write* {place})\n(allow file-read* {place})"
            ),
            Access::Write => writeln!(out, "(allow file-read* file-write* {place})"),
        };
    }
    // Names, sizes and dates stay visible: programs look at the folders
    // above their own.
    out.push_str("(allow file-read-metadata (subpath \"/\"))\n");
    if let Some(port) = only {
        // Sockets that are files stay, but not the one that looks names up:
        // a name can carry what a program wants to send.
        let _ = write!(
            out,
            "(deny network-outbound)\n\
             (allow network-outbound (remote unix-socket (subpath \"/\")))\n\
             (deny network-outbound (literal \"/private/var/run/mDNSResponder\"))\n\
             (allow network-outbound (remote ip \"localhost:{port}\"))\n"
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inner_places_come_last() {
        let mut r = Rules::default();
        let dir = std::env::temp_dir();
        r.close(dir.parent().unwrap_or(&dir));
        r.insist(&dir, Access::Write);
        let p = profile(&r, None);
        assert!(!p.contains("network"));
        assert!(profile(&r, Some(81)).contains("\"localhost:81\""));
        let at = |s: &str| p.rfind(s).unwrap();
        assert!(at("(deny file-read* file-write*") < at("(allow file-read* file-write*"));
    }
}
