//! Which package updates this copy of NotepadEX, and putting it in place.
//!
//! | How NotepadEX was installed | Package | How it is installed |
//! |---|---|---|
//! | Windows installer | `.msi` | Windows Installer, which asks for permission |
//! | Windows, portable | `.zip` | its files replace the ones in the folder |
//! | macOS | `.zip` | the application is replaced |
//! | Windows, by winget | none | `winget upgrade` ([`WINGET`]) |
//! | Linux, `.deb` | `.deb` | `dpkg`, which asks for the password |
//! | Linux, `.tar.gz` | `.tar.gz` | the program is replaced |
//! | Linux, AppImage | `.AppImage` | the file is replaced and keeps its name |
//!
//! All of it happens after NotepadEX was quit. One that was started again
//! at that moment is not disturbed: its file is renamed, not overwritten.
//! The old files get the ending [`OLD`] and are deleted once the new version
//! has started well. Until then [`put_back`] returns to them.

use std::path::{Path, PathBuf};

/// Why a copy that winget installed is not updated from here: winget knows
/// which version it installed, and updates it.
pub const WINGET: &str = "it was installed with winget";
/// What updates it.
pub const WINGET_COMMAND: &str = "winget upgrade iairu.notepadex";

const OLD: &str = "nex-old";
const NEW: &str = "nex-new";

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Kind {
    Msi,
    WindowsZip,
    MacApp,
    LinuxTar,
    AppImage,
    Deb,
}

impl Kind {
    /// The package's file name in the release, as the scripts in
    /// `.github/scripts` and `installer/build.sh` name it. A copy that is
    /// already installed looks for the name it knows, so after a rename the
    /// release needs the package under both (see `release.yml`).
    pub fn file_name(self, version: &str) -> String {
        match self {
            Kind::Msi => format!("NotepadEX-{version}-windows-x64.msi"),
            Kind::WindowsZip => format!("NotepadEX-{version}-windows-x64.zip"),
            Kind::MacApp => format!("NotepadEX-{version}-macos-universal.zip"),
            Kind::LinuxTar => format!("NotepadEX-{version}-linux-x64.tar.gz"),
            Kind::AppImage => format!("NotepadEX-{version}-linux-x64.AppImage"),
            Kind::Deb => format!("notepadex_{version}_amd64.deb"),
        }
    }

    /// The files an update replaces are renamed. (Windows Installer and
    /// `dpkg` delete them.)
    pub fn keeps_old_files(self) -> bool {
        !matches!(self, Kind::Msi | Kind::Deb)
    }

    /// How the copy of NotepadEX at `exe` was installed, or why it cannot
    /// be updated from here.
    pub fn of(exe: &Path) -> Result<Kind, &'static str> {
        const FOLDER: &str = "its folder cannot be written to";
        let dir = exe.parent().ok_or(FOLDER)?;
        if dir.join(".fingerprint").is_dir() {
            return Err("it is a development build");
        }
        if cfg!(target_os = "macos") {
            let app = bundle(exe).ok_or("it does not run from NotepadEX.app")?;
            // opened from the .dmg, or by macOS from a copy it made
            return match app.parent() {
                Some(d) if writable(d) => Ok(Kind::MacApp),
                _ => Err("move NotepadEX.app to the Applications folder first"),
            };
        }
        if !cfg!(target_arch = "x86_64") {
            return Err("there are no packages for this processor");
        }
        if cfg!(windows) {
            if dir.join("NotepadEX-ContextMenu.msix").is_file() {
                #[cfg(windows)]
                if super::installer::by_winget() {
                    return Err(WINGET);
                }
                return Ok(Kind::Msi);
            }
            return writable(dir).then_some(Kind::WindowsZip).ok_or(FOLDER);
        }
        if cfg!(target_os = "linux") {
            if crate::appimage::file() == Some(exe) {
                return writable(dir).then_some(Kind::AppImage).ok_or(FOLDER);
            }
            if exe == Path::new("/usr/bin/notepadex")
                && Path::new("/var/lib/dpkg/info/notepadex.list").is_file()
            {
                return Ok(Kind::Deb);
            }
            return writable(dir).then_some(Kind::LinuxTar).ok_or(FOLDER);
        }
        Err("there are no packages for this system")
    }
}

/// The `NotepadEX.app` that holds the program.
fn bundle(exe: &Path) -> Option<PathBuf> {
    exe.ancestors()
        .find(|p| p.extension().is_some_and(|e| e == "app"))
        .map(Path::to_path_buf)
}

fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".notepadex-{}.{NEW}", std::process::id()));
    let ok = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

/// `path` with another ending added: `notepadex.exe.nex-old`.
fn with(path: &Path, ending: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".");
    name.push(ending);
    path.with_file_name(name)
}

fn remove(path: &Path) {
    let _ = match path.symlink_metadata() {
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path),
        Err(_) => return,
    };
}

/// Puts every `<file>.nex-new` in the place of its `<file>`. When one
/// cannot be replaced, all of them are as they were.
fn swap(files: &[PathBuf]) -> Result<(), String> {
    let mut done: Vec<&PathBuf> = Vec::new();
    let mut failed = None;
    for f in files {
        let old = with(f, OLD);
        remove(&old);
        let had = f.symlink_metadata().is_ok();
        let r = if had {
            std::fs::rename(f, &old)
        } else {
            Ok(())
        };
        let r = r.and_then(|()| {
            std::fs::rename(with(f, NEW), f).inspect_err(|_| {
                if had {
                    let _ = std::fs::rename(&old, f);
                }
            })
        });
        match r {
            Ok(()) => done.push(f),
            Err(e) => {
                failed = Some(format!("{}: {e}", f.display()));
                break;
            }
        }
    }
    let Some(e) = failed else { return Ok(()) };
    for f in done {
        let old = with(f, OLD);
        // out of the way first: Windows does not delete a running program
        let _ = std::fs::rename(f, with(f, NEW));
        let _ = std::fs::rename(&old, f);
    }
    for f in files {
        remove(&with(f, NEW));
    }
    Err(e)
}

/// The files with one of the `endings` that belong to the copy of NotepadEX at `exe`.
fn leftovers(exe: &Path, endings: &[&str]) -> Vec<PathBuf> {
    fn walk(dir: &Path, deep: bool, endings: &[&str], found: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = e.path();
            if path
                .extension()
                .is_some_and(|x| endings.iter().any(|e| x == *e))
            {
                found.push(path);
            } else if deep && e.file_name() == "bin" && path.is_dir() {
                walk(&path, false, endings, found);
            }
        }
    }
    let mut found = Vec::new();
    if let Some(dir) = target(exe).parent() {
        walk(dir, cfg!(windows), endings, &mut found);
    }
    found
}

/// What an update replaces: the program, or the application on macOS.
fn target(exe: &Path) -> PathBuf {
    bundle(exe).unwrap_or_else(|| exe.to_path_buf())
}

/// Whether the previous version is still here.
pub fn has_old_files(exe: &Path) -> bool {
    with(&target(exe), OLD).exists()
}

/// Puts the version that an update replaced back. The files of the newer one
/// get the ending [`NEW`] and are deleted later: it may be running. When one
/// cannot be put back, all of them are as they were.
pub fn put_back(exe: &Path) -> Result<(), String> {
    let target = target(exe);
    // another program's leftovers in the same folder are not touched
    let files: Vec<PathBuf> = if cfg!(windows) {
        let old = leftovers(exe, &[OLD]);
        old.iter().map(|f| f.with_extension("")).collect()
    } else {
        vec![target.clone()]
    };
    if !has_old_files(exe) {
        return Err("its files are gone".into());
    }
    let mut done: Vec<&PathBuf> = Vec::new();
    for f in &files {
        let (old, new) = (with(f, OLD), with(f, NEW));
        remove(&new);
        let had = f.symlink_metadata().is_ok();
        let r = if had {
            std::fs::rename(f, &new)
        } else {
            Ok(())
        };
        let r = r.and_then(|()| {
            std::fs::rename(&old, f).inspect_err(|_| {
                if had {
                    let _ = std::fs::rename(&new, f);
                }
            })
        });
        if let Err(e) = r {
            for d in done {
                let _ = std::fs::rename(d, with(d, OLD));
                let _ = std::fs::rename(with(d, NEW), d);
            }
            return Err(format!("{}: {e}", f.display()));
        }
        done.push(f);
    }
    Ok(())
}

/// Deletes what an update left beside the program at `exe`.
pub fn clean_up(exe: &Path) {
    for f in leftovers(exe, &[OLD, NEW]) {
        remove(&f);
    }
}

/// Installs `package` over the program at `exe`, which does not run. `back`:
/// it is an older version.
pub fn install(
    kind: Kind,
    package: &Path,
    exe: &Path,
    log: &Path,
    back: bool,
) -> Result<(), String> {
    match kind {
        Kind::Msi => msi(package, exe, log, back),
        Kind::WindowsZip => windows_zip(package, exe),
        Kind::MacApp => mac_app(package, exe),
        Kind::LinuxTar => linux_tar(package, exe),
        Kind::AppImage => app_image(package, exe),
        Kind::Deb => deb(package),
    }
}

/// The files of the portable package. They are in one folder there; the
/// program keeps the name it has here.
fn windows_zip(package: &Path, exe: &Path) -> Result<(), String> {
    let text = |e: &dyn std::fmt::Display| e.to_string();
    let dir = exe.parent().ok_or("no folder")?;
    let file = std::fs::File::open(package).map_err(|e| text(&e))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| text(&e))?;
    let mut files = Vec::new();
    let mut program = false;
    let mut unpack = || -> Result<(), String> {
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).map_err(|e| text(&e))?;
            if entry.is_dir() {
                continue;
            }
            let name = entry.enclosed_name().ok_or("a bad file name")?;
            let name: PathBuf = name.components().skip(1).collect();
            if name.as_os_str().is_empty() {
                continue;
            }
            let to = if name == Path::new("notepadex.exe") {
                program = true;
                exe.to_path_buf()
            } else {
                dir.join(name)
            };
            if let Some(d) = to.parent() {
                std::fs::create_dir_all(d).map_err(|e| text(&e))?;
            }
            files.push(to.clone());
            let mut out = std::fs::File::create(with(&to, NEW)).map_err(|e| text(&e))?;
            std::io::copy(&mut entry, &mut out).map_err(|e| text(&e))?;
            out.sync_all().map_err(|e| text(&e))?;
        }
        Ok(())
    };
    let mut r = unpack();
    if r.is_ok() && !program {
        r = Err("the package has no notepadex.exe".into());
    }
    if r.is_err() {
        for f in &files {
            remove(&with(f, NEW));
        }
        return r;
    }
    swap(&files)
}

/// The program of the `.tar.gz`; its launcher entry and icons stay.
fn linux_tar(package: &Path, exe: &Path) -> Result<(), String> {
    let new = with(exe, NEW);
    let unpack = || -> std::io::Result<bool> {
        let file = std::fs::File::open(package)?;
        let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(file));
        for entry in tar.entries()? {
            let mut entry = entry?;
            let program = entry.path()?.ends_with("target/release/notepadex");
            if !program || !entry.header().entry_type().is_file() {
                continue;
            }
            let mut out = std::fs::File::create(&new)?;
            std::io::copy(&mut entry, &mut out)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                out.set_permissions(std::fs::Permissions::from_mode(0o755))?;
            }
            out.sync_all()?;
            return Ok(true);
        }
        Ok(false)
    };
    match unpack() {
        Ok(true) => swap(&[exe.to_path_buf()]),
        Ok(false) => Err("the package has no program".into()),
        Err(e) => {
            remove(&new);
            Err(e.to_string())
        }
    }
}

/// The AppImage is the whole program. The old file is renamed, so one that
/// was started from it keeps running.
fn app_image(package: &Path, exe: &Path) -> Result<(), String> {
    let new = with(exe, NEW);
    let copy = || -> std::io::Result<()> {
        std::fs::copy(package, &new)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755))?;
        }
        std::fs::File::options().write(true).open(&new)?.sync_all()
    };
    match copy() {
        Ok(()) => swap(&[exe.to_path_buf()]),
        Err(e) => {
            remove(&new);
            Err(e.to_string())
        }
    }
}

fn mac_app(package: &Path, exe: &Path) -> Result<(), String> {
    let app = bundle(exe).ok_or("NotepadEX.app was not found")?;
    let new = with(&app, NEW);
    let unpacked = with(&app, &format!("unpacked.{NEW}"));
    remove(&new);
    remove(&unpacked);
    // ditto keeps what the signature covers
    let r = run(std::process::Command::new("/usr/bin/ditto")
        .args(["-x", "-k"])
        .arg(package)
        .arg(&unpacked))
    .and_then(|()| std::fs::rename(unpacked.join("NotepadEX.app"), &new).map_err(|e| e.to_string()))
    .and_then(|()| swap(&[app]));
    remove(&unpacked);
    r
}

fn deb(package: &Path) -> Result<(), String> {
    run(std::process::Command::new("pkexec")
        .args(["/usr/bin/dpkg", "-i"])
        .arg(package))
}

fn run(command: &mut std::process::Command) -> Result<(), String> {
    let name = command.get_program().to_string_lossy().into_owned();
    let out = command
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("{name}: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    // pkexec: the password was not given
    if name == "pkexec" && matches!(out.status.code(), Some(126 | 127)) {
        return Err("the administrator's password was not given".into());
    }
    let said = String::from_utf8_lossy(&out.stderr).trim().to_string();
    Err(if said.is_empty() {
        format!("{name}: {}", out.status)
    } else {
        said
    })
}

#[cfg(windows)]
fn msi(package: &Path, exe: &Path, log: &Path, back: bool) -> Result<(), String> {
    use std::os::windows::process::CommandExt as _;
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let folder = exe.parent().unwrap_or(exe).display().to_string();
    // msiexec reads its command line itself: a value is quoted, not the
    // whole argument. A folder's closing backslash would escape the quote.
    // MSIRMSHUTDOWN=2: it closes only programs that asked Windows to start
    // them again, so never a NotepadEX that was started in the meantime. Not
    // MSIRESTARTMANAGERCONTROL=Disable: without the Restart Manager, Windows
    // Installer looks through every program that runs as soon as something
    // has one of the files open, which can take minutes. The removal of
    // the old version, an installation of its own, gets MSIRMSHUTDOWN too.
    // The package refuses to replace a newer version unless it is told to.
    // amus: older files replace newer ones.
    let older = if back {
        " NEX_GO_BACK=1 REINSTALLMODE=amus"
    } else {
        ""
    };
    let properties = format!(
        "INSTALLFOLDER=\"{}\" MSIRMSHUTDOWN=2{older}",
        folder.trim_end_matches('\\'),
    );
    let heading = if back {
        "NotepadEX returns to the previous version"
    } else {
        "NotepadEX is being updated"
    };
    // the same as /norestart
    let quiet = format!("{properties} REBOOT=ReallySuppress");
    let code = match super::windows_installer::install(package, &quiet, log, heading) {
        Some(code) => code as i32,
        None => std::process::Command::new(PathBuf::from(root).join(r"System32\msiexec.exe"))
            .raw_arg(format!(
                "/i \"{}\" /passive /norestart /l*v \"{}\" {properties}",
                package.display(),
                log.display(),
            ))
            .status()
            .map_err(|e| e.to_string())?
            .code()
            .unwrap_or(1),
    };
    match code {
        // 3010, 1641: installed, Windows wants a restart
        0 | 3010 | 1641 => Ok(()),
        1602 => Err("the installation was cancelled".into()),
        1618 => Err("another installation was running".into()),
        1625 => Err("this computer's rules do not allow it".into()),
        c => Err(format!(
            "Windows Installer stopped with error {c}. Its log is {}",
            log.display()
        )),
    }
}

#[cfg(not(windows))]
fn msi(_: &Path, _: &Path, _: &Path, _: bool) -> Result<(), String> {
    Err("Windows only".into())
}
