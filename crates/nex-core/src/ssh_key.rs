//! The question about the host key of an SSH server that is not known yet.
//!
//! * `ssh` runs with `StrictHostKeyChecking=ask`, and asks through its
//!   `SSH_ASKPASS`: NotepadEX itself, started for that ([`relay`]). That
//!   process hands the question to the NotepadEX that started `ssh`, over a
//!   loopback socket with a token only its own children get, and waits for
//!   the answer ([`next`], [`answer`]).
//! * `ssh` writes an accepted key into `known_hosts` itself, so
//!   `~/.ssh/config` (aliases, other files, jump hosts) counts as in a
//!   terminal. A key that changed is refused without a question.
//! * Without a window to ask in, and with an `ssh` older than 8.4 (which has
//!   no `SSH_ASKPASS_REQUIRE`), a server that is not known is refused.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::process::Command;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::thread::ThreadId;
use std::time::Duration;

/// Where the NotepadEX that asks listens: `port token`.
const ASKER_ENV: &str = "NOTEPADEX_SSH_ASKER";
/// The server as the user wrote it.
const SERVER_ENV: &str = "NOTEPADEX_SSH_SERVER";
/// Set when the window's thread started `ssh`: it cannot show a question
/// while it waits for `ssh`, so `ssh` is not kept waiting.
const NO_WAIT_ENV: &str = "NOTEPADEX_SSH_NO_WAIT";

/// How long `ssh` waits for the answer. Servers hang up on a login after
/// two minutes. The question stays, and a later answer counts for the next
/// connection.
const WAIT: Duration = Duration::from_secs(110);
/// More than any question of `ssh` has.
const LONGEST: u64 = 16 * 1024;

/// What `ssh` says about a server it does not know.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    /// The server as the user wrote it. The key can be that of a jump host
    /// on the way to it.
    pub server: String,
    /// The host whose key it is, with its address, as `ssh` names it.
    pub host: String,
    /// `ED25519`, `RSA`...
    pub kind: String,
    /// `SHA256:...`
    pub fingerprint: String,
    /// What else `ssh` says: the names the same key is known by.
    pub note: String,
}

impl Question {
    /// Reads the question of `ssh` about a new host; none for any other.
    fn parse(server: &str, prompt: &str) -> Option<Question> {
        if !prompt.contains("continue connecting") {
            return None;
        }
        let (_, rest) = prompt.split_once("authenticity of host '")?;
        let (host, rest) = rest.split_once("' can't be established")?;
        let mut lines = rest.lines().map(str::trim).skip(1);
        let line = lines.find(|l| l.contains(" key fingerprint is"))?;
        let (kind, print) = line.split_once(" key fingerprint is")?;
        let fingerprint = print.trim_start_matches(':').trim().trim_end_matches('.');
        if host.is_empty() || !fingerprint.contains(':') {
            return None;
        }
        let note: Vec<&str> = lines
            .take_while(|l| !l.starts_with("Are you sure"))
            .filter(|l| !l.is_empty() && !l.contains("not known by any other names"))
            .collect();
        Some(Question {
            server: server.to_string(),
            host: host.to_string(),
            kind: kind.to_string(),
            fingerprint: fingerprint.to_string(),
            note: note.join("\n"),
        })
    }

    /// Whether `other` is about the same key of the same host.
    fn same(&self, other: &Question) -> bool {
        self.host == other.host && self.fingerprint == other.fingerprint
    }
}

struct Open {
    question: Question,
    /// The connections that wait for the answer.
    waiting: Vec<Sender<bool>>,
}

struct Window {
    thread: ThreadId,
    wake: Box<dyn Fn() + Send>,
}

struct State {
    window: Option<Window>,
    open: Vec<Open>,
    /// The answers of this run. A yes is kept by `ssh` in `known_hosts`
    /// too, unless it cannot write there; a no only holds until the user
    /// connects again ([`ask_again`]).
    answers: Vec<(Question, bool)>,
}

static STATE: Mutex<State> = Mutex::new(State {
    window: None,
    open: Vec::new(),
    answers: Vec::new(),
});

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// There is a window that asks: the thread this is called on shows
/// [`next`] when `wake` is called.
pub fn begin(wake: impl Fn() + Send + 'static) {
    state().window = Some(Window {
        thread: std::thread::current().id(),
        wake: Box::new(wake),
    });
}

/// The question to show.
pub fn next() -> Option<Question> {
    state().open.first().map(|o| o.question.clone())
}

/// The user's answer to `question`. False when no connection waits for it
/// any more: it counts for the next one.
pub fn answer(question: &Question, yes: bool) -> bool {
    let mut s = state();
    s.answers.retain(|(q, _)| !q.same(question));
    s.answers.push((question.clone(), yes));
    let mut heard = false;
    s.open.retain(|o| {
        let same = o.question.same(question);
        if same {
            for w in &o.waiting {
                heard |= w.send(yes).is_ok();
            }
        }
        !same
    });
    heard
}

/// The user connects to a server: what was refused before is asked again.
pub fn ask_again() {
    state().answers.retain(|(_, yes)| *yes);
}

/// Whether `ssh` can ask about a server it does not know.
pub(crate) fn can_ask() -> bool {
    state().window.is_some() && asks_programs() && listener().is_some()
}

/// Whether this is the thread that shows the questions.
pub(crate) fn on_window() -> bool {
    let here = std::thread::current().id();
    state().window.as_ref().is_some_and(|w| w.thread == here)
}

/// Whether `ssh` is one that asks `SSH_ASKPASS` and never a terminal or a
/// console that nobody sees.
fn asks_programs() -> bool {
    static NEW: OnceLock<bool> = OnceLock::new();
    *NEW.get_or_init(|| {
        let mut cmd = Command::new(crate::ssh::ssh_program());
        cmd.arg("-V").stdin(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let Ok(out) = cmd.output() else {
            return false;
        };
        version(&String::from_utf8_lossy(&out.stderr)).is_some_and(|v| v >= (8, 4))
    })
}

/// `OpenSSH_9.6p1 ...`, `OpenSSH_for_Windows_8.1p1, ...` -> (9, 6), (8, 1).
fn version(said: &str) -> Option<(u32, u32)> {
    let (_, rest) = said.split_once("OpenSSH_")?;
    let rest = rest.strip_prefix("for_Windows_").unwrap_or(rest);
    let (major, rest) = rest.split_once('.')?;
    let minor: String = rest.chars().take_while(char::is_ascii_digit).collect();
    Some((major.parse().ok()?, minor.parse().ok()?))
}

/// Where this NotepadEX listens for the questions: the port and the token.
fn listener() -> Option<&'static (u16, String)> {
    static LISTENER: OnceLock<Option<(u16, String)>> = OnceLock::new();
    LISTENER
        .get_or_init(|| {
            let mut random = [0u8; 32];
            getrandom::fill(&mut random).ok()?;
            let token: String = random.iter().map(|b| format!("{b:02x}")).collect();
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).ok()?;
            let port = listener.local_addr().ok()?.port();
            let expected = token.clone();
            std::thread::Builder::new()
                .name("ssh questions".into())
                .spawn(move || {
                    for stream in listener.incoming().flatten() {
                        let expected = expected.clone();
                        std::thread::spawn(move || {
                            let _ = serve(stream, &expected);
                        });
                    }
                })
                .ok()?;
            Some((port, token))
        })
        .as_ref()
}

/// What the `ssh` that connects to `server` hands on to [`relay`].
pub(crate) fn env(server: &str) -> Vec<(String, String)> {
    let Some((port, token)) = listener() else {
        return Vec::new();
    };
    let mut env = vec![
        (ASKER_ENV.to_string(), format!("{port} {token}")),
        (SERVER_ENV.to_string(), server.to_string()),
    ];
    if on_window() {
        env.push((NO_WAIT_ENV.to_string(), "1".to_string()));
    }
    env
}

/// One question: the token, `wait` or `no-wait` and the server, a line
/// each, then what `ssh` said.
fn serve(mut stream: TcpStream, token: &str) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut text = Vec::new();
    (&mut stream).take(LONGEST).read_to_end(&mut text)?;
    let text = String::from_utf8_lossy(&text);
    let mut parts = text.splitn(4, '\n');
    let mut part = || parts.next().unwrap_or_default();
    if part() != token {
        return Ok(());
    }
    let wait = part() == "wait";
    let server = part();
    let yes = Question::parse(server, part()).is_some_and(|q| ask(q, wait));
    stream.write_all(if yes { b"yes" } else { b"no" })
}

/// Asks the user, once for all connections that meet the same key.
fn ask(question: Question, wait: bool) -> bool {
    let (tx, rx) = channel();
    {
        let mut s = state();
        if let Some((_, yes)) = s.answers.iter().find(|(q, _)| q.same(&question)) {
            return *yes;
        }
        let waiting = if wait { vec![tx] } else { Vec::new() };
        match s.open.iter_mut().find(|o| o.question.same(&question)) {
            Some(o) => o.waiting.extend(waiting),
            None => s.open.push(Open { question, waiting }),
        }
        match &s.window {
            Some(w) => (w.wake)(),
            None => return false,
        }
    }
    wait && rx.recv_timeout(WAIT).unwrap_or(false)
}

/// In the process that `ssh` started to ask `prompt`: the user's answer
/// about a new host. No to all else, and when nobody can be asked.
pub fn relay(prompt: &str) -> bool {
    let var = |name: &str| std::env::var(name).unwrap_or_default();
    let ask = || -> Option<String> {
        let asker = var(ASKER_ENV);
        let (port, token) = asker.split_once(' ')?;
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port.parse().ok()?)).ok()?;
        let wait = if var(NO_WAIT_ENV).is_empty() {
            "wait"
        } else {
            "no-wait"
        };
        let server = var(SERVER_ENV);
        let text = format!("{token}\n{wait}\n{server}\n{prompt}");
        stream.write_all(text.as_bytes()).ok()?;
        stream.shutdown(Shutdown::Write).ok()?;
        let mut answer = String::new();
        stream.read_to_string(&mut answer).ok()?;
        Some(answer)
    };
    ask().as_deref() == Some("yes")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_question_of_ssh() {
        let q = Question::parse(
            "me@prod",
            "The authenticity of host 'example.com (192.0.2.7)' can't be established.\n\
             ED25519 key fingerprint is SHA256:abc+/9.\n\
             This key is not known by any other names.\n\
             Are you sure you want to continue connecting (yes/no/[fingerprint])? ",
        )
        .unwrap();
        assert_eq!(q.host, "example.com (192.0.2.7)");
        assert_eq!(
            (q.kind.as_str(), q.fingerprint.as_str()),
            ("ED25519", "SHA256:abc+/9")
        );
        assert_eq!(q.note, "");
        // as newer versions write it, with a key known by another name
        let q = Question::parse(
            "h",
            "The authenticity of host '[h]:2222 ([::1]:2222)' can't be established.\n\
             RSA key fingerprint is: SHA256:xyz\n\
             This host key is known by the following other names/addresses:\n    \
             ~/.ssh/known_hosts:4: old.example.com\n\
             Are you sure you want to continue connecting (yes/no/[fingerprint])? ",
        )
        .unwrap();
        assert_eq!(q.host, "[h]:2222 ([::1]:2222)");
        assert_eq!(q.fingerprint, "SHA256:xyz");
        assert!(q.note.ends_with("~/.ssh/known_hosts:4: old.example.com"));
        for other in [
            "Accept updated hostkeys? (yes/no): ",
            "me@h's password: ",
            "",
        ] {
            assert_eq!(Question::parse("h", other), None);
        }
    }

    #[test]
    fn versions_of_ssh() {
        assert_eq!(
            version("OpenSSH_9.6p1 Ubuntu-3, OpenSSL 3.0.13"),
            Some((9, 6))
        );
        assert_eq!(
            version("OpenSSH_for_Windows_8.1p1, LibreSSL 3.0.2"),
            Some((8, 1))
        );
        assert_eq!(version("OpenSSH_10.2p1"), Some((10, 2)));
        assert_eq!(version("usage: ssh"), None);
    }
}
