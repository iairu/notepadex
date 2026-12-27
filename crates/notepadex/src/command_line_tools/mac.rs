//! The commands on macOS: two small scripts in `/usr/local/bin`, which is on
//! every shell's `PATH` there. They are scripts and not links, because a
//! program started through a link does not find its own `NotepadEX.app`.
//!
//! That folder mostly belongs to root (with Homebrew on an Intel Mac to the
//! user), or is not there yet: macOS then asks for an administrator, in its
//! own window. NotepadEX never sees the password.
//!
//! Only the question for an administrator needs macOS, so the tests run on
//! Linux too.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const FOLDER: &str = "/usr/local/bin";
const NAMES: [&str; 2] = ["notepadex", "nex"];
/// In every script written here: a file without it is not NotepadEX's.
const MARK: &str = "# Written by NotepadEX: Preferences > MISC. > Command Line";

/// `text` as one word of a shell.
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// The line of a script that names the program it starts.
fn program_line(exe: &str) -> String {
    format!("program={}", quoted(exe))
}

/// What a command does. The window leaves the terminal free, as on Windows
/// and in WSL, and stays when the terminal is closed; what answers in the
/// terminal waits.
fn script(exe: &str) -> String {
    format!(
        r#"#!/bin/sh
{MARK}
{}
if [ ! -x "$program" ]; then
  echo "NotepadEX is no longer at $program. Start it and turn the commands on again in Preferences > MISC." >&2
  exit 1
fi
case "$1" in
  --mcp-stdio | -action=* | --command-line-tools) exec "$program" "$@" ;;
esac
nohup "$program" "$@" </dev/null >/dev/null 2>&1 &
"#,
        program_line(exe)
    )
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Found {
    Nothing,
    /// Written here, for this program or for one that was elsewhere.
    Ours,
    /// Another program's.
    Other,
}

fn found(file: &Path) -> Found {
    if file.symlink_metadata().is_err() {
        return Found::Nothing;
    }
    match std::fs::read_to_string(file) {
        Ok(text) if text.lines().any(|l| l == MARK) => Found::Ours,
        _ => Found::Other,
    }
}

/// Whether `notepadex` in `folder` starts the program `exe`.
pub fn installed(folder: &Path, exe: &str) -> bool {
    let file = folder.join(NAMES[0]);
    let line = program_line(exe);
    found(&file) == Found::Ours
        && std::fs::read_to_string(&file).is_ok_and(|t| t.lines().any(|l| l == line))
}

/// The shell commands that put the scripts into `folder` or take them out;
/// `None` when there is nothing to do.
fn steps(folder: &Path, exe: &str, on: bool) -> Result<Option<String>, String> {
    let dir = folder.to_str().ok_or("the folder has an odd name")?;
    let mut steps = Vec::new();
    for name in NAMES {
        let path = format!("{dir}/{name}");
        let file = quoted(&path);
        match (found(Path::new(&path)), on) {
            // nvi has a `nex` too: that one stays
            (Found::Other, true) if name == NAMES[0] => {
                return Err(format!("{path} is another program's"));
            }
            (Found::Other, _) | (Found::Nothing, false) => {}
            (Found::Ours, false) => steps.push(format!("rm -f {file}")),
            // -C: never through a link that somebody put there meanwhile
            (_, true) => steps.push(format!(
                "rm -f {file}\nprintf %s {} > {file}\nchmod 755 {file}",
                quoted(&script(exe))
            )),
        }
    }
    if steps.is_empty() {
        return Ok(None);
    }
    let make = if on {
        format!("mkdir -p {}\n", quoted(dir))
    } else {
        String::new()
    };
    Ok(Some(format!(
        "set -eC\numask 022\n{make}{}",
        steps.join("\n")
    )))
}

/// Why commands for the program at `exe` would soon lead nowhere: it runs
/// from the .dmg, or from the copy macOS makes of a downloaded program that
/// was not moved.
fn passing(exe: &str) -> bool {
    exe.starts_with("/Volumes/") || exe.contains("/AppTranslocation/")
}

fn writable(folder: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(path) = std::ffi::CString::new(folder.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: the path ends with a nul
    unsafe { libc::access(path.as_ptr(), libc::W_OK | libc::X_OK) == 0 }
}

/// Installs the commands into `folder` or removes them. Waits for the
/// person when an administrator is needed: not for the window's thread.
pub fn set(folder: &Path, exe: &str, on: bool) -> Result<(), String> {
    if on && passing(exe) {
        return Err("move NotepadEX.app to the Applications folder first".into());
    }
    let Some(steps) = steps(folder, exe, on)? else {
        return Ok(());
    };
    let mut command = if writable(folder) {
        let mut c = Command::new("/bin/sh");
        c.args(["-c", &steps]);
        c
    } else {
        let mut c = Command::new("/usr/bin/osascript");
        // the steps are an argument, not a part of the AppleScript
        c.args([
            "-e",
            "on run argv",
            "-e",
            "do shell script (item 1 of argv) with prompt (item 2 of argv) with administrator privileges",
            "-e",
            "end run",
            &steps,
            if on {
                "NotepadEX wants to install the notepadex and nex commands."
            } else {
                "NotepadEX wants to remove the notepadex and nex commands."
            },
        ]);
        c
    };
    let out = command
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    let said = String::from_utf8_lossy(&out.stderr);
    // -128: Cancel was clicked, which is an answer and not an error
    if out.status.success() || said.contains("(-128)") {
        Ok(())
    } else {
        Err(said.trim().to_string())
    }
}

/// The program, when it runs from an application bundle.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn program() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    exe.parent()?.ends_with("Contents/MacOS").then_some(exe)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// Gone after the test.
    struct Folder(PathBuf);

    impl Folder {
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A folder with a space and a quote in its name, and a program in it
    /// that writes down its folder and arguments.
    fn place(name: &str) -> (Folder, PathBuf, String) {
        let dir = std::env::temp_dir().join(format!("nex-cli-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        let dir = Folder(dir);
        let app = dir.path().join("Ann's Apps");
        std::fs::create_dir(&app).unwrap();
        let exe = app.join("notepadex");
        let log = quoted(dir.path().join("log").to_str().unwrap());
        let text = format!(
            "#!/bin/sh\nfor a in \"$PWD\" \"$@\"; do echo \"$a\"; done > {log}.new\nmv {log}.new {log}\necho answer\n"
        );
        std::fs::write(&exe, text).unwrap();
        std::fs::set_permissions(&exe, PermissionsExt::from_mode(0o755)).unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        let exe = exe.to_str().unwrap().to_string();
        (dir, bin, exe)
    }

    #[test]
    fn the_commands_are_installed_start_the_program_and_go_again() {
        let (dir, bin, exe) = place("start");
        assert!(!installed(&bin, &exe));
        set(&bin, &exe, true).unwrap();
        // again: they are written anew
        set(&bin, &exe, true).unwrap();
        assert!(installed(&bin, &exe));
        assert!(!installed(&bin, "/Applications/Other.app/notepadex"));

        let work = dir.path().canonicalize().unwrap();
        let log = dir.path().join("log");
        for name in NAMES {
            let _ = std::fs::remove_file(&log);
            let out = Command::new(bin.join(name))
                .args(["-n3", "my notes.txt"])
                .current_dir(&work)
                .output()
                .unwrap();
            assert!(out.status.success());
            assert!(out.stdout.is_empty() && out.stderr.is_empty(), "{out:?}");
            let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while !log.exists() && std::time::Instant::now() < end {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            let want = format!("{}\n-n3\nmy notes.txt\n", work.display());
            assert_eq!(std::fs::read_to_string(&log).unwrap(), want);
        }
        // what talks to the terminal stays in it
        let out = Command::new(bin.join("nex")).arg("--mcp-stdio").output();
        assert_eq!(out.unwrap().stdout, b"answer\n");

        std::fs::remove_file(&exe).unwrap();
        let out = Command::new(bin.join("nex")).output().unwrap();
        assert_eq!(out.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&out.stderr).contains("no longer at"));

        set(&bin, &exe, false).unwrap();
        assert_eq!(std::fs::read_dir(&bin).unwrap().count(), 0);
        set(&bin, &exe, false).unwrap();
    }

    #[test]
    fn the_files_of_other_programs_stay() {
        let (_dir, bin, exe) = place("others");
        std::fs::write(bin.join("nex"), "nvi").unwrap();
        set(&bin, &exe, true).unwrap();
        set(&bin, &exe, false).unwrap();
        assert_eq!(std::fs::read_to_string(bin.join("nex")).unwrap(), "nvi");
        assert!(!bin.join("notepadex").exists());

        // a link that leads nowhere is somebody's too
        std::os::unix::fs::symlink("/nowhere", bin.join("notepadex")).unwrap();
        assert!(set(&bin, &exe, true).unwrap_err().contains("another"));
        set(&bin, &exe, false).unwrap();
        assert!(bin.join("notepadex").symlink_metadata().is_ok());
    }

    #[test]
    fn a_program_that_will_not_stay_there_gets_no_commands() {
        let (_dir, bin, _) = place("passing");
        for exe in [
            "/Volumes/NotepadEX 0.6.14/NotepadEX.app/Contents/MacOS/notepadex",
            "/private/var/folders/x/T/AppTranslocation/1/d/NotepadEX.app/Contents/MacOS/notepadex",
        ] {
            assert!(set(&bin, exe, true).unwrap_err().contains("Applications"));
        }
        assert!(!bin.join("notepadex").exists());
    }
}
