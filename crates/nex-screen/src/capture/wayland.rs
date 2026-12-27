//! Wayland: the ScreenCast portal of the desktop asks the user what to
//! show, and gives a stream of PipeWire. `gst-launch-1.0`, which comes with
//! GStreamer, turns it into plain pictures: the desktops use GStreamer for
//! the same, so it is there on most of them.

use crate::{fit, Frame};
use std::collections::HashMap;
use std::io::Read;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::process::CommandExt as _;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const CAST: &str = "org.freedesktop.portal.ScreenCast";
/// How long the user may take to answer the desktop.
const PATIENCE: Duration = Duration::from_secs(180);
const NEEDED: &str = "gst-launch-1.0 and GStreamer's PipeWire plugin are needed on Wayland \
                      (packages gstreamer1.0-tools and gstreamer1.0-pipewire, or \
                      gstreamer1 and pipewire-gstreamer)";
/// Pictures a second.
const RATE: u32 = 10;

type Results = HashMap<String, OwnedValue>;

fn dbus(e: zbus::Error) -> String {
    match e {
        zbus::Error::MethodError(name, ..) if name.contains("Unknown") => {
            "this desktop has no portal for sharing the screen (xdg-desktop-portal)".into()
        }
        e => format!("the desktop does not share the screen: {e}"),
    }
}

/// The parts of the portal that are needed.
struct Portal {
    bus: Connection,
    next: u32,
}

impl Portal {
    fn token(&mut self) -> String {
        self.next += 1;
        format!("notepadex{}_{}", std::process::id(), self.next)
    }

    fn cast(&self) -> Result<Proxy<'static>, String> {
        Proxy::new(&self.bus, PORTAL, PATH, CAST).map_err(dbus)
    }

    /// Calls a method that answers with a signal, and waits for that.
    fn ask<B>(&mut self, method: &str, token: &str, body: &B) -> Result<Results, String>
    where
        B: serde::Serialize + zbus::zvariant::DynamicType,
    {
        // the signal is listened for before it can come
        let me = self.bus.unique_name().map(|n| n.replace('.', "_"));
        let me = me.unwrap_or_default();
        let request = format!("{PATH}/request/{}/{token}", me.trim_start_matches(':'));
        let answers = Proxy::new(&self.bus, PORTAL, request, "org.freedesktop.portal.Request")
            .and_then(|p| p.receive_signal("Response"))
            .map_err(dbus)?;
        self.cast()?.call_method(method, body).map_err(dbus)?;
        let (send, answer) = std::sync::mpsc::channel();
        // (a thread, as nobody may ever answer)
        std::thread::spawn(move || {
            let mut answers = answers;
            let _ = send.send(answers.next());
        });
        let Ok(Some(m)) = answer.recv_timeout(PATIENCE) else {
            return Err("the desktop did not answer".into());
        };
        let (code, results): (u32, Results) = m.body().deserialize().map_err(dbus)?;
        match code {
            0 => Ok(results),
            1 => Err("you chose nothing to show".into()),
            _ => Err("the desktop did not share the screen".into()),
        }
    }
}

/// The user's choice, which the desktop shows as shared until this is
/// dropped.
struct Choice {
    bus: Connection,
    session: OwnedObjectPath,
    node: u32,
    size: (usize, usize),
    remote: OwnedFd,
}

impl Drop for Choice {
    fn drop(&mut self) {
        let session = Proxy::new(
            &self.bus,
            PORTAL,
            self.session.as_ref(),
            "org.freedesktop.portal.Session",
        );
        if let Ok(p) = session {
            let _ = p.call_method("Close", &());
        }
    }
}

fn choose() -> Result<Choice, String> {
    let bus = Connection::session().map_err(dbus)?;
    let mut portal = Portal { bus, next: 0 };
    let (request, session) = (portal.token(), portal.token());
    let options = HashMap::from([
        ("handle_token", Value::from(request.as_str())),
        ("session_handle_token", Value::from(session.as_str())),
    ]);
    let made = portal.ask("CreateSession", &request, &(options,))?;
    let session = made
        .get("session_handle")
        .and_then(|h| String::try_from(h.clone()).ok())
        .and_then(|h| OwnedObjectPath::try_from(h).ok())
        .ok_or("the desktop did not share the screen")?;
    let request = portal.token();
    let options = HashMap::from([
        ("handle_token", Value::from(request.as_str())),
        // a screen or a window, one of them
        ("types", Value::from(3u32)),
        ("multiple", Value::from(false)),
        // the pointer is part of the picture
        ("cursor_mode", Value::from(2u32)),
    ]);
    portal.ask("SelectSources", &request, &(&session, options))?;
    let request = portal.token();
    let options = HashMap::from([("handle_token", Value::from(request.as_str()))]);
    let mut started = portal.ask("Start", &request, &(&session, "", options))?;
    let streams = started
        .remove("streams")
        .map(Vec::<(u32, Results)>::try_from);
    let Some(Ok(streams)) = streams else {
        return Err("the desktop did not share the screen".into());
    };
    let Some((node, about)) = streams.into_iter().next() else {
        return Err("you chose nothing to show".into());
    };
    let size = about.get("size").cloned();
    let size = size.and_then(|s| <(i32, i32)>::try_from(s).ok());
    let (w, h) = size.unwrap_or((1920, 1080));
    let options: HashMap<&str, Value> = HashMap::new();
    let remote = portal
        .cast()?
        .call_method("OpenPipeWireRemote", &(&session, options))
        .map_err(dbus)?;
    let remote: zbus::zvariant::OwnedFd = remote.body().deserialize().map_err(dbus)?;
    Ok(Choice {
        bus: portal.bus,
        session,
        node,
        size: fit(w.max(1) as usize, h.max(1) as usize),
        remote: remote.into(),
    })
}

/// What the reader has: the newest picture, or why there are no more.
type Newest = Arc<Mutex<Result<Option<Frame>, String>>>;

pub struct Eye {
    program: Child,
    newest: Newest,
    _choice: Option<Choice>,
}

impl Eye {
    pub fn open() -> Result<Eye, String> {
        let there = Command::new("gst-inspect-1.0")
            .args(["--exists", "pipewiresrc"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if !there.is_ok_and(|s| s.success()) {
            return Err(NEEDED.into());
        }
        let choice = choose()?;
        let fd = choice.remote.as_raw_fd();
        let source = format!("pipewiresrc fd={fd} path={} do-timestamp=true", choice.node);
        let mut eye = Eye::run(&source, choice.size, Some(fd))?;
        eye._choice = Some(choice);
        Ok(eye)
    }

    /// Runs GStreamer with this source; it gets the open file `fd`.
    fn run(source: &str, (width, height): (usize, usize), fd: Option<i32>) -> Result<Eye, String> {
        let form = format!("video/x-raw,format=RGBx,width={width},height={height}");
        let rate = format!("max-rate={RATE}");
        let mut program = Command::new("gst-launch-1.0");
        program.arg("-q").args(source.split(' ')).args([
            "!",
            "videorate",
            "drop-only=true",
            &rate,
            "!",
            "videoconvert",
            "!",
            "videoscale",
            "!",
            &form,
            "!",
            "fdsink",
            "fd=1",
            "sync=false",
        ]);
        program
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if let Some(fd) = fd {
            // SAFETY: only fcntl is called between fork and exec, which is
            // allowed there. It keeps the file open in the new program.
            unsafe {
                program.pre_exec(move || {
                    if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }
        let mut program = program.spawn().map_err(|_| NEEDED)?;
        let newest: Newest = Arc::new(Mutex::new(Ok(None)));
        let (mut out, theirs) = (program.stdout.take().expect("piped"), newest.clone());
        std::thread::Builder::new()
            .name("screen-read".into())
            .spawn(move || loop {
                let mut pixels = vec![0; width * height * 4];
                let read = out.read_exact(&mut pixels);
                let Ok(mut newest) = theirs.lock() else {
                    return;
                };
                if read.is_err() {
                    *newest = Err("the desktop stopped sharing the screen".into());
                    return;
                }
                *newest = Ok(Some(Frame {
                    width,
                    height,
                    pixels,
                }));
            })
            .map_err(|e| e.to_string())?;
        Ok(Eye {
            program,
            newest,
            _choice: None,
        })
    }

    pub fn look(&mut self) -> Result<Option<Frame>, String> {
        let Ok(mut newest) = self.newest.lock() else {
            return Err("the desktop stopped sharing the screen".into());
        };
        match &mut *newest {
            Ok(f) => Ok(f.take()),
            Err(why) => Err(why.clone()),
        }
    }
}

impl Drop for Eye {
    fn drop(&mut self) {
        let _ = self.program.kill();
        let _ = self.program.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A signal with one more header field, of this code.
    fn signal_with_field(code: u8) -> zbus::Result<zbus::Message> {
        use zbus::zvariant::serialized::{Context, Data};
        use zbus::zvariant::LE;
        let mut fields = Vec::new();
        for (code, kind, text) in [(1, b'o', "/a"), (2, b's', "a.b"), (3, b's', "C")] {
            fields.extend([code, 1, kind, 0, text.len() as u8, 0, 0, 0]);
            fields.extend(text.bytes());
            fields.push(0);
            fields.resize(fields.len().next_multiple_of(8), 0);
        }
        fields.extend([code, 1, b'y', 0, 7]);
        // little-endian, a signal, no flags, version 1, no body, number 1
        let mut bytes = vec![b'l', 4, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0];
        bytes.extend((fields.len() as u32).to_le_bytes());
        bytes.extend(fields);
        bytes.resize(bytes.len().next_multiple_of(8), 0);
        // SAFETY: the bytes are a message as D-Bus describes it.
        unsafe { zbus::Message::from_bytes(Data::new(bytes, Context::new_dbus(LE, 0))) }
    }

    /// RUSTSEC-2026-0724 (crates/notepadex/vendor/zbus/NOTEPADEX.md): zbus
    /// stopped reading from D-Bus at such a message.
    #[test]
    fn unknown_header_fields_are_ignored() {
        for code in [10, 200] {
            let message = signal_with_field(code).unwrap();
            let header = message.header();
            assert_eq!(header.member().unwrap().as_str(), "C");
            assert_eq!(header.path().unwrap().as_str(), "/a");
        }
        assert!(signal_with_field(0).is_err());
    }

    /// The pipeline, with a picture of GStreamer's in place of the
    /// desktop's. Only where GStreamer is.
    #[test]
    fn pictures_come_out_of_gstreamer() {
        let there = Command::new("gst-launch-1.0").arg("--version").output();
        if there.is_err() {
            return;
        }
        let mut eye = Eye::run("videotestsrc pattern=red", (320, 200), None).unwrap();
        let start = std::time::Instant::now();
        let frame = loop {
            if let Some(f) = eye.look().unwrap() {
                break f;
            }
            assert!(start.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(frame.pixels.len(), 320 * 200 * 4);
        let red = &frame.pixels[320 * 100 * 4..][..3];
        assert!(red[0] > 200 && red[1] < 40 && red[2] < 40, "{red:?}");
    }
}
