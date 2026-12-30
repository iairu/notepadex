//! The fence on another computer: an SSH server, a WSL distro or a dev
//! container. What starts a program there starts it with a shell script, and
//! [`Limits::there`] puts that script inside the fence.
//!
//! The system there has to keep the rules, so a small program of ours
//! (`src/bin/nex-fence-there.rs`, for Linux) is copied to the server first
//! and is this same crate: it finds out what is there, closes the rest and
//! runs the script. `linux/there.rs` is what it does. It answers for the
//! sites too: the proxy of such code runs on the server.
//!
//! A [`Helper`] is a language server or an agent there: it gets what it
//! would get on this computer, by the settings of this one.
//!
//! NotepadEX copies the program while the script waits for it, and stays in
//! touch with it ([`changed`], [`take_in`]): the user may allow a site to
//! what runs already, and hears of those that were refused.

use crate::log::{self, Outcome};
use crate::{Folder, Guest, Kind, Limits, Needs, Sites};
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::OnceLock;

/// Where the program and what it writes are, in the home folder there. The
/// code it runs never opens this folder.
pub(crate) const FOLDER: &str = ".local/share/notepadex/fence";

/// How long a script waits for the program to arrive, in seconds.
const WAIT: u32 = 60;

/// Whether this process is the program on the server.
pub(crate) static HERE: AtomicBool = AtomicBool::new(false);

/// Said on the server when it runs without limits.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) const FREE: &str = "NotepadEX: this runs without limits";

/// That [`Limits`] are for code on a server.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnServer {
    /// It does not run where the limits cannot be kept up. Without this it
    /// runs without them there, and says so.
    pub must: bool,
    /// Whether it runs without limits when the project is the home folder
    /// or one around it (terminals and notebooks).
    pub not_at_home: bool,
}

/// A language server, an agent or an MCP server on a server. The paths are
/// those there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Helper {
    pub kind: Kind,
    pub id: String,
    /// What the user is told that it is called.
    pub name: String,
    /// Its path, or its name on the `PATH`.
    pub program: PathBuf,
    pub needs: Needs,
    /// What the user opened to every program.
    pub folders: Vec<Folder>,
    /// The sites it may connect to; any without. It does not start where
    /// that cannot be kept up, and runs without limits where only the files
    /// cannot be closed, as on this computer.
    pub sites: Option<Vec<String>>,
}

impl Helper {
    /// Its name in the log and for [`changed`].
    pub fn key(&self) -> String {
        crate::key(self.kind, &self.id)
    }

    /// A script that runs `script`, which starts the program, inside the
    /// fence on the server: as [`Limits::there`].
    pub fn there(&self, script: &str) -> String {
        start(
            &Request {
                what: What::Helper(self.clone()),
                own: own().into(),
                script: script.into(),
            },
            self.sites.is_some(),
            true,
        )
    }
}

/// What a server can do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Support {
    /// Whether files can be closed, or why not.
    pub files: Result<(), String>,
    /// Whether code can be limited to some sites, or why not.
    pub sites: Result<(), String>,
    /// As [`crate::code_sites_hold`].
    pub sites_hold: bool,
    /// As [`crate::services_closed`].
    pub services_closed: bool,
    /// The home folder.
    pub home: String,
}

impl Support {
    /// A server that can do nothing of it.
    pub fn none(why: &str) -> Support {
        Support {
            files: Err(why.into()),
            sites: Err(why.into()),
            sites_hold: false,
            services_closed: false,
            home: String::new(),
        }
    }

    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) fn to_line(&self) -> String {
        json!({
            "files": self.files.as_ref().err(),
            "sites": self.sites.as_ref().err(),
            "sitesHold": self.sites_hold,
            "servicesClosed": self.services_closed,
            "home": self.home,
        })
        .to_string()
    }

    /// The answer of the program to [`check`].
    pub fn parse(output: &str) -> Option<Support> {
        // (a login shell may greet before it)
        let line = output.lines().rev().find(|l| l.starts_with('{'))?;
        let v: Value = serde_json::from_str(line).ok()?;
        let result = |v: &Value| v.as_str().map_or(Ok(()), |e| Err(e.to_string()));
        Some(Support {
            files: result(v.get("files")?),
            sites: result(v.get("sites")?),
            sites_hold: v["sitesHold"] == true,
            services_closed: v["servicesClosed"] == true,
            home: v["home"].as_str()?.to_string(),
        })
    }

    /// Whether the code of `limits` runs without them there.
    pub fn frees(&self, limits: &Limits) -> bool {
        let Some(on) = &limits.server else {
            return false;
        };
        let home = |p: &PathBuf| {
            let p = p.to_string_lossy();
            let p = p.trim_end_matches('/');
            let rest = self.home.strip_prefix(p);
            !self.home.is_empty() && rest.is_some_and(|r| r.is_empty() || r.starts_with('/'))
        };
        (on.not_at_home && limits.projects.iter().any(home)) || (!on.must && self.files.is_err())
    }
}

/// Names this NotepadEX to the program, so that each hears of its own code
/// only. The next run has the same name: terminals outlive this one.
fn own() -> &'static str {
    static OWN: OnceLock<String> = OnceLock::new();
    OWN.get_or_init(|| {
        use std::hash::{BuildHasher, Hasher};
        let n = || {
            let state = std::collections::hash_map::RandomState::new();
            state.build_hasher().finish()
        };
        let new = format!("{:016x}{:016x}", n(), n());
        crate::data().and_then(|d| kept(&d, &new)).unwrap_or(new)
    })
}

/// The name in `dir`, our folder, which is `new` when there is none yet.
fn kept(dir: &Path, new: &str) -> Option<String> {
    let file = dir.join("name");
    let read = || {
        let name = std::fs::read_to_string(&file).ok()?;
        let fine = name.len() == new.len() && name.bytes().all(|b| b.is_ascii_hexdigit());
        fine.then_some(name)
    };
    if let Some(name) = read() {
        return Some(name);
    }
    // whole or not at all: another window may do the same
    std::fs::create_dir_all(dir).ok()?;
    let part = dir.join(format!("name-{new}"));
    std::fs::write(&part, new).ok()?;
    let _ = std::fs::hard_link(&part, &file);
    let name = read().or_else(|| {
        std::fs::rename(&part, &file).ok()?;
        read()
    });
    let _ = std::fs::remove_file(&part);
    name
}

pub(crate) fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    })
}

fn encode(text: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(text)
}

// ----- the program ---------------------------------------------------------------

/// The program for a system that `uname -sm` says is `system`. Empty where
/// this build has none.
pub fn program(system: &str) -> Option<&'static [u8]> {
    static BUILT_IN: [&[u8]; 2] = [
        include_bytes!(concat!(env!("OUT_DIR"), "/linux-x64")),
        include_bytes!(concat!(env!("OUT_DIR"), "/linux-arm64")),
    ];
    static FOUND: [OnceLock<Vec<u8>>; 2] = [const { OnceLock::new() }; 2];
    let i = match system.split_whitespace().collect::<Vec<_>>()[..] {
        ["Linux", "x86_64" | "amd64"] => 0,
        ["Linux", "aarch64" | "arm64"] => 1,
        _ => return None,
    };
    if !BUILT_IN[i].is_empty() {
        return Some(BUILT_IN[i]);
    }
    // a development build
    Some(FOUND[i].get_or_init(|| {
        let dir = std::env::var_os("NOTEPADEX_FENCE").map(PathBuf::from);
        let file = dir.map(|d| d.join(["linux-x64", "linux-arm64"][i]));
        file.and_then(|f| std::fs::read(f).ok()).unwrap_or_default()
    }))
}

/// Its name on a server: another version has another.
fn file_name(system: &str) -> String {
    match program(system) {
        Some(p) if !p.is_empty() => format!("run-{:016x}", hash(p)),
        _ => String::new(),
    }
}

/// Sets `$f` to the path of the program, to nothing where there is none.
fn find() -> String {
    format!(
        "case \"$(uname -s) $(uname -m)\" in \
         'Linux x86_64'|'Linux amd64') f={}; k=1;; \
         'Linux aarch64'|'Linux arm64') f={}; k=1;; \
         *) f=; k=;; esac; \
         [ -z \"$f\" ] || f=\"${{HOME:-/root}}/{FOLDER}/$f\"; ",
        file_name("Linux x86_64"),
        file_name("Linux aarch64"),
    )
}

/// A script that says `NEX:system=` with `uname -sm`, and `NEX:there` when
/// the program is there already.
pub fn look() -> String {
    format!(
        "{}printf '\\nNEX:system=%s\\n' \"$(uname -sm)\"; \
         if [ -n \"$f\" ] && [ -x \"$f\" ]; then echo NEX:there; fi",
        find()
    )
}

/// A script that keeps its input as the program.
pub fn install() -> String {
    format!(
        "{}[ -n \"$f\" ] || exit 1; umask 077; mkdir -p \"${{f%/*}}\" && \
         cat > \"$f.$$\" && chmod 700 \"$f.$$\" && mv -f \"$f.$$\" \"$f\"",
        find()
    )
}

/// A script that says what the server can do ([`Support::parse`]).
pub fn check() -> String {
    format!("{}exec \"$f\" check", find())
}

/// A script that stays in touch: it takes the lines of [`changed`] and
/// writes those of [`take_in`], until its input ends.
pub fn follow() -> String {
    format!("{}exec \"$f\" follow {}", find(), own())
}

/// Says to a server which sites the code of project `id`, or the
/// [`Helper`] with this key, may connect to now, `None` for any.
pub fn changed(id: &str, sites: Option<&[String]>) -> String {
    format!("{}\n", json!({ "id": id, "sites": sites }))
}

/// Takes in what a server says about a connection of the code of a project
/// or of a [`Helper`] (by its key) that is `known`: into the log, and to the user when it was refused.
pub fn take_in(line: &str, known: impl Fn(&str) -> bool) {
    let Ok(mut v) = serde_json::from_str::<Value>(line) else {
        return;
    };
    let Some(id) = v["id"].as_str().map(|id| format!("there-{id}")) else {
        return;
    };
    v["id"] = id.into();
    // the end of one has no program
    if v.get("program").is_some() {
        let program = v["program"].as_str().unwrap_or_default();
        let (kind, id) = program.split_once(':').unwrap_or_default();
        let of = match kind == Kind::Code.key() {
            true => id,
            false => program,
        };
        if !known(of) {
            return;
        }
        let Some(c) = log::parse(&v) else { return };
        if c.outcome == Outcome::Refused {
            crate::refused(c);
        }
    }
    if let Some(file) = crate::log_file() {
        log::append(&file, &v);
    }
}

// ----- a start -------------------------------------------------------------------

/// Whom the fence is for.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum What {
    Code(Limits),
    Helper(Helper),
}

/// What the program is asked to run.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Request {
    pub what: What,
    /// [`own`]
    pub own: String,
    pub script: String,
}

impl Request {
    fn to_text(&self) -> String {
        let l = match &self.what {
            What::Code(l) => l,
            What::Helper(h) => return self.helper_to_text(h),
        };
        let on = l.server.clone().unwrap_or_default();
        let text = |p: &PathBuf| p.to_string_lossy().into_owned();
        json!({
            "projects": l.projects.iter().map(text).collect::<Vec<_>>(),
            "folders": (l.folders.iter())
                .map(|f| json!({ "path": text(&f.path), "write": f.write }))
                .collect::<Vec<_>>(),
            "tools": l.tools,
            "sites": l.sites.as_ref()
                .map(|s| json!({ "id": s.id, "name": s.name, "list": s.list })),
            "must": on.must,
            "notAtHome": on.not_at_home,
            "guest": l.guest.as_ref().map(|g| &g.id),
            "own": self.own,
            "script": self.script,
        })
        .to_string()
    }

    fn helper_to_text(&self, h: &Helper) -> String {
        let texts = |l: &[PathBuf]| -> Vec<String> {
            l.iter().map(|p| p.to_string_lossy().into_owned()).collect()
        };
        json!({
            "helper": {
                "kind": h.kind.key(),
                "id": h.id,
                "name": h.name,
                "program": h.program.to_string_lossy(),
                "write": texts(&h.needs.write),
                "read": texts(&h.needs.read),
                "tools": h.needs.tools,
                "named": h.needs.named,
                "folders": (h.folders.iter())
                    .map(|f| json!({ "path": f.path.to_string_lossy(), "write": f.write }))
                    .collect::<Vec<_>>(),
                "sites": h.sites,
            },
            "own": self.own,
            "script": self.script,
        })
        .to_string()
    }

    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) fn parse(encoded: &str) -> Option<Request> {
        let text = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .ok()?;
        let v: Value = serde_json::from_slice(&text).ok()?;
        let texts = |v: &Value| -> Option<Vec<String>> {
            let list = v.as_array()?.iter();
            list.map(|s| Some(s.as_str()?.to_string())).collect()
        };
        let folder = |f: &Value| {
            Some(Folder {
                path: f["path"].as_str()?.into(),
                write: f["write"].as_bool()?,
            })
        };
        let tool = |t: &Value| Some((t[0].as_str()?.to_string(), t[1].as_str()?.to_string()));
        let (own, script) = (v["own"].as_str()?.into(), v["script"].as_str()?.into());
        let h = &v["helper"];
        if h.is_object() {
            let paths = |v: &Value| -> Option<Vec<PathBuf>> {
                Some(texts(v)?.into_iter().map(Into::into).collect())
            };
            let helper = Helper {
                kind: Kind::of(h["kind"].as_str()?)?,
                id: h["id"].as_str()?.into(),
                name: h["name"].as_str()?.into(),
                program: h["program"].as_str()?.into(),
                needs: Needs {
                    write: paths(&h["write"])?,
                    read: paths(&h["read"])?,
                    tools: (h["tools"].as_array()?.iter())
                        .map(tool)
                        .collect::<Option<_>>()?,
                    named: texts(&h["named"])?,
                },
                folders: (h["folders"].as_array()?.iter())
                    .map(folder)
                    .collect::<Option<_>>()?,
                sites: match &h["sites"] {
                    Value::Null => None,
                    s => Some(texts(s)?),
                },
            };
            let what = What::Helper(helper);
            return Some(Request { what, own, script });
        }
        let sites = match &v["sites"] {
            Value::Null => None,
            s => Some(Sites {
                id: s["id"].as_str()?.into(),
                name: s["name"].as_str()?.into(),
                list: texts(&s["list"])?,
            }),
        };
        Some(Request {
            what: What::Code(Limits {
                projects: texts(&v["projects"])?.into_iter().map(Into::into).collect(),
                folders: (v["folders"].as_array()?.iter())
                    .map(folder)
                    .collect::<Option<_>>()?,
                tools: (v["tools"].as_array()?.iter())
                    .map(tool)
                    .collect::<Option<_>>()?,
                sites,
                server: Some(OnServer {
                    must: v["must"].as_bool()?,
                    not_at_home: v["notAtHome"].as_bool()?,
                }),
                guest: match &v["guest"] {
                    Value::Null => None,
                    id => Some(Guest {
                        id: id.as_str()?.into(),
                        tty: None,
                    }),
                },
            }),
            own,
            script,
        })
    }
}

impl Limits {
    /// A script that runs `script` inside the fence on the server, for its
    /// `/bin/sh`. What `script` sets counts inside only, so the project's
    /// variables and folders belong into it, and the user's login shell
    /// around this.
    pub fn there(&self, script: &str) -> String {
        let request = Request {
            what: What::Code(self.clone()),
            own: own().into(),
            script: script.into(),
        };
        start(
            &request,
            self.server.as_ref().is_some_and(|s| s.must),
            false,
        )
    }
}

/// A script that has the program run `request`. Unless it `must` have
/// limits, it runs without them on a system that the program is not for,
/// and a `helper` also where the program could not be copied to.
fn start(request: &Request, must: bool, helper: bool) -> String {
    let free = |why: &str| {
        format!(
            "echo '{FREE}{why}' >&2; \
             s=$(printf %s {0} | base64 -d 2>/dev/null || printf %s {0} | base64 -D) && \
             [ -n \"$s\" ] || exit 126; exec /bin/sh -c \"$s\"",
            encode(&request.script)
        )
    };
    let see = if helper {
        "File > Program Access"
    } else {
        "Run > Restricted Mode"
    };
    let what = if helper {
        "The limits for programs do"
    } else {
        "Restricted Mode does"
    };
    // a system the program is not for
    let other = if must {
        format!("echo 'NotepadEX: {what} not work on this system, only on Linux with an x64 or ARM64 processor. See {see}.' >&2; exit 126")
    } else {
        free(", which only Linux with an x64 or ARM64 processor can keep up.")
    };
    let missing = if helper && !must {
        free(": the program that keeps them up could not be copied to this system.")
    } else {
        format!(
            "echo 'NotepadEX: the program that keeps up {} is not on this system, and could not be copied to it.' >&2; exit 126",
            if helper { "the limits" } else { "Restricted Mode" }
        )
    };
    format!(
        "{}if [ -z \"$k\" ]; then {other}; fi; i=0; \
         while [ -n \"$f\" ] && ! [ -x \"$f\" ] && [ $i -lt {WAIT} ]; do sleep 1; i=$((i+1)); done; \
         if [ -z \"$f\" ] || ! [ -x \"$f\" ]; then {missing}; fi; \
         exec \"$f\" run {}",
        find(),
        encode(&request.to_text())
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits() -> Limits {
        Limits {
            projects: vec!["/srv/it's".into()],
            folders: vec![Folder {
                path: "/data".into(),
                write: true,
            }],
            tools: vec![("PATH".into(), "/opt/x/bin".into())],
            sites: Some(Sites {
                id: "sftp://me@host/srv/it's".into(),
                name: "Code of it's".into(),
                list: vec!["example.com".into()],
            }),
            server: Some(OnServer {
                must: true,
                not_at_home: false,
            }),
            guest: None,
        }
    }

    #[test]
    fn the_name_stays() {
        let dir = std::env::temp_dir().join(format!("nex-fence-name-{}", std::process::id()));
        let (a, b) = ("0".repeat(32), "1".repeat(32));
        assert_eq!(kept(&dir, &a), Some(a.clone()));
        assert_eq!(kept(&dir, &b), Some(a));
        // what is no name is replaced
        std::fs::write(dir.join("name"), "../x").unwrap();
        assert_eq!(kept(&dir, &b), Some(b));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn requests_arrive_whole() {
        let r = Request {
            what: What::Code(limits()),
            own: "me".into(),
            script: "echo 'a b' \"$HOME\"\n".into(),
        };
        assert_eq!(Request::parse(&encode(&r.to_text())), Some(r.clone()));
        let mut l = limits();
        l.sites = None;
        l.guest = Some(Guest {
            id: "/srv/it's".into(),
            tty: None,
        });
        let mut any = r;
        any.what = What::Code(l);
        assert_eq!(Request::parse(&encode(&any.to_text())), Some(any.clone()));
        for sites in [None, Some(vec!["example.com".to_string()])] {
            any.what = What::Helper(Helper {
                kind: Kind::Server,
                id: "rust-analyzer".into(),
                name: "rust-analyzer".into(),
                program: "/usr/bin/rust-analyzer".into(),
                needs: Needs {
                    write: vec!["/srv/it's".into()],
                    read: vec!["/srv/lib".into()],
                    tools: vec![("JAVA_HOME".into(), "/opt/java".into())],
                    named: vec!["--x=/y".into()],
                },
                folders: limits().folders,
                sites,
            });
            assert_eq!(Request::parse(&encode(&any.to_text())), Some(any.clone()));
        }
        assert_eq!(Request::parse("e30="), None);
    }

    #[test]
    fn what_a_server_can_do() {
        let mut s = Support {
            files: Ok(()),
            sites: Err("too old".into()),
            sites_hold: false,
            services_closed: true,
            home: "/home/me".into(),
        };
        let said = format!("Welcome {{\n{}\n", s.to_line());
        assert_eq!(Support::parse(&said), Some(s.clone()));
        assert_eq!(Support::parse("nothing"), None);

        let mut l = limits();
        assert!(!s.frees(&l));
        l.server = Some(OnServer {
            must: true,
            not_at_home: true,
        });
        assert!(!s.frees(&l));
        for home in ["/home/me", "/home/", "/"] {
            l.projects = vec![home.into()];
            assert!(s.frees(&l), "{home}");
        }
        for other in ["/home/me/x", "/home/m"] {
            l.projects = vec![other.into()];
            assert!(!s.frees(&l), "{other}");
        }
        s.files = Err("no".into());
        assert!(!s.frees(&l));
        l.server = Some(OnServer::default());
        assert!(s.frees(&l));
    }
}
