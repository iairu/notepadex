//! The desktop program's updater. It stays out of the way:
//!
//! - It looks for a newer release and downloads it in the background. The
//!   status bar shows how far that is; a click there says more.
//! - The update is installed only after NotepadEX was quit, however long
//!   that takes, and only when no other NotepadEX runs. NotepadEX starts
//!   itself as a helper for that ([`helper`]), which waits for it to end.
//!
//! - It downloads only what changed when it can ([`small`]), else the whole
//!   package.
//! - Once NotepadEX has a key ([`signature`]), a release is only offered
//!   when it is signed with it.
//!
//! Preferences > MISC. > Auto-updater: "Enable on NotepadEX startup" does
//! this while NotepadEX runs; with "Enable on NotepadEX exit" the helper
//! looks and downloads too, so nothing happens before NotepadEX is quit.
//!
//! A copy that winget installed is never updated from here: a newer release
//! is only announced, with the command that updates it ([`WINGET`]).
use super::install::{self, Kind, WINGET, WINGET_COMMAND};
use super::signature;
use super::small::{self, Small};
use crate::app::App;
use crate::status_popup;
use egui::RichText;
use serde::{Deserialize, Serialize};
use sha2::Digest as _;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const LATEST: &str = "https://api.github.com/repos/iairu/notepadex/releases/latest";
/// A release by its tag, which follows.
const BY_TAG: &str = "https://api.github.com/repos/iairu/notepadex/releases/tags/";
/// Where the packages of a release are. Nothing else is installed.
const DOWNLOADS: &str = "https://github.com/iairu/notepadex/releases/download/";
const CURRENT: &str = env!("CARGO_PKG_VERSION");
const TITLE: &str = "Update NotepadEX";
/// A window that is open for days looks again this often.
const AGAIN: Duration = Duration::from_secs(6 * 3600);
/// How often a window tries to become the one that looks for updates.
const TAKE_OVER: Duration = Duration::from_secs(60);
/// The argument that starts the helper, followed by the program to update.
const HELPER: &str = "--finish-update";
/// The helper looks for the update and downloads it first.
const LOOK: &str = "--look";
/// The helper starts NotepadEX again, with the arguments that follow.
const RESTART: &str = "--restart";

/// "1.2.3" > "1.2" and so on, by numbers.
pub fn newer(latest: &str, current: &str) -> bool {
    // 0.6.16-dev is before 0.6.16
    let parse = |v: &str| -> (Vec<u64>, bool) {
        let numbers = v.trim_start_matches(['v', 'V']).split(['.', '-', '+']);
        let numbers = numbers.map_while(|p| p.parse().ok()).collect();
        (numbers, !v.contains('-'))
    };
    parse(latest) > parse(current)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Package {
    pub name: String,
    pub url: String,
    pub size: u64,
    /// In hexadecimal.
    pub sha256: String,
    /// The signature was checked, and `sha256` is the signed one. Missing
    /// in what a version without signatures stored: that is not trusted.
    #[serde(default)]
    pub signed: bool,
    /// What to download instead, to make it from the installed version.
    #[serde(default)]
    pub small: Option<Small>,
}

impl Package {
    /// How much is downloaded.
    pub fn download(&self) -> u64 {
        self.small.as_ref().map_or(self.size, |s| s.size)
    }
}

/// A release on GitHub.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Release {
    /// "0.6.6", without the tag's v.
    pub version: String,
    /// Its page.
    pub page: String,
    pub packages: Vec<Package>,
}

impl Release {
    /// Reads GitHub's answer.
    pub fn parse(body: &serde_json::Value) -> Result<Release, String> {
        let tag = body["tag_name"].as_str().unwrap_or_default();
        let version = tag.trim_start_matches(['v', 'V']);
        // it becomes part of file names
        let good = |c: char| c.is_ascii_alphanumeric() || ".-+".contains(c);
        if version.is_empty() || !version.chars().all(good) {
            return Err("no release found".into());
        }
        let packages = body["assets"].as_array().into_iter().flatten();
        Ok(Release {
            version: version.to_string(),
            page: body["html_url"]
                .as_str()
                .filter(|u| u.starts_with("https://github.com/"))
                .unwrap_or(crate::view_ops::RELEASES)
                .to_string(),
            packages: packages
                .filter_map(|a| {
                    let url = a["browser_download_url"].as_str()?;
                    let sha256 = a["digest"].as_str()?.strip_prefix("sha256:")?;
                    url.starts_with(DOWNLOADS).then(|| Package {
                        name: a["name"].as_str().unwrap_or_default().to_string(),
                        url: url.to_string(),
                        size: a["size"].as_u64().unwrap_or(0),
                        sha256: sha256.to_ascii_lowercase(),
                        signed: false,
                        small: None,
                    })
                })
                .collect(),
        })
    }

    pub fn package(&self, kind: Kind) -> Option<&Package> {
        let name = kind.file_name(&self.version);
        self.packages
            .iter()
            .find(|p| p.name == name && (p.signed || !signature::required()))
    }

    /// Keeps only a package whose signature is good, with the SHA-256 that
    /// was signed: the one for `kind` if it has one, or another one, which
    /// shows that the release itself is genuine. `get` downloads a small
    /// text.
    pub fn check_signature(
        &mut self,
        kind: Option<Kind>,
        get: impl Fn(&str) -> Result<String, String>,
        checked: impl Fn(&str, &str, &str) -> Result<String, String>,
    ) -> Result<(), String> {
        let all = std::mem::take(&mut self.packages);
        let url = |name: String| all.iter().find(|p| p.name == name).map(|p| &p.url);
        let mine = kind.map(|k| k.file_name(&self.version));
        let mut order: Vec<&Package> = all.iter().collect();
        order.sort_by_key(|p| Some(&p.name) != mine.as_ref());
        let mut why = None;
        for p in order {
            let sums = format!("{}.sha256", p.name);
            let Some(signature) = url(format!("{sums}{}", signature::ENDING)) else {
                continue;
            };
            let Some(sums) = url(sums) else { continue };
            let sha256 = get(sums)
                .and_then(|sums| Ok((get(signature)?, sums)))
                .and_then(|(signature, sums)| checked(&p.name, &sums, &signature));
            match sha256 {
                Ok(sha256) => {
                    self.packages = vec![Package {
                        sha256,
                        signed: true,
                        ..p.clone()
                    }];
                    return Ok(());
                }
                Err(e) => why = why.or(Some(e)),
            }
        }
        Err(why.unwrap_or("it is not signed yet".into()))
    }
}

/// A package that was downloaded and is installed once NotepadEX was quit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ready {
    pub version: String,
    pub kind: Kind,
    pub file: PathBuf,
    pub sha256: String,
    /// As in [`Package`].
    #[serde(default)]
    pub signed: bool,
    /// The program it is for: another copy of NotepadEX leaves it alone.
    pub exe: PathBuf,
    /// Downloaded by the auto-updater, not from ? > Update NotepadEX.
    pub automatic: bool,
}

/// What the updater remembers, for every window and the next start:
/// `<config dir>/updates/state.json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Stored {
    /// "Skip This Version".
    pub skipped: Option<String>,
    /// The newest release that was found.
    pub latest: Option<Release>,
    pub ready: Option<Ready>,
    /// The version the helper installs or installed.
    pub installing: Option<String>,
    /// Why that failed.
    pub error: Option<String>,
    /// The version that could not be installed. It is not tried again
    /// until the user asks for it, so quitting does not nag.
    pub failed: Option<String>,
    /// What an update replaced, until the new version started well.
    pub previous: Option<Previous>,
    /// The version to return to: its package may be installed although it
    /// is older.
    pub back: Option<String>,
}

/// The version that was here before an update.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Previous {
    /// Not known when a version before 0.6.9 made the update.
    pub version: Option<String>,
    pub kind: Kind,
    pub exe: PathBuf,
}

impl Previous {
    /// For the user.
    pub fn name(&self) -> String {
        match &self.version {
            Some(v) => format!("v{v}"),
            None => "the previous version".into(),
        }
    }

    /// Its files are still here. Otherwise its package is downloaded.
    pub fn at_once(&self) -> bool {
        self.kind.keeps_old_files()
    }
}

impl Stored {
    fn path() -> PathBuf {
        dir().join("state.json")
    }

    pub fn read() -> Stored {
        Self::read_at(&Self::path())
    }

    pub fn read_at(path: &Path) -> Stored {
        std::fs::read(path)
            .ok()
            .and_then(|t| serde_json::from_slice(&t).ok())
            .unwrap_or_default()
    }

    pub fn edit(change: impl FnOnce(&mut Stored)) {
        Self::edit_at(&Self::path(), change);
    }

    pub fn edit_at(path: &Path, change: impl FnOnce(&mut Stored)) {
        let before = Self::read_at(path);
        let mut s = before.clone();
        change(&mut s);
        if s == before {
            return;
        }
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(text) = serde_json::to_vec_pretty(&s) {
            let _ = nex_core::safe_write::write(path, text);
        }
    }
}

/// `<config dir>/updates`: the downloads, on this computer only.
fn dir() -> PathBuf {
    crate::app::local_config_dir().join("updates")
}

/// The lock of the window that looks for updates, or of the helper while
/// it installs one: held by somebody whenever NotepadEX is in use.
fn take_lock() -> Option<std::fs::File> {
    let dir = dir();
    let _ = std::fs::create_dir_all(&dir);
    std::fs::File::create(dir.join("lock"))
        .ok()
        .filter(|f| f.try_lock().is_ok())
}

/// A download that is going on, shared with its thread.
#[derive(Default)]
pub struct Download {
    pub have: AtomicU64,
    /// Of all that is downloaded.
    pub size: AtomicU64,
    /// It is there, and the package is being made from it.
    pub making: AtomicBool,
    pub cancel: AtomicBool,
    pub done: Mutex<Option<Result<Got, String>>>,
}

impl Download {
    fn start(&self, size: u64) {
        self.have.store(0, Relaxed);
        self.size.store(size, Relaxed);
        self.making.store(false, Relaxed);
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Relaxed)
    }

    /// How much is there, of how much, and that as a part of one.
    fn progress(&self) -> (u64, u64, f32) {
        let size = self.size.load(Relaxed).max(1);
        let have = self.have.load(Relaxed).min(size);
        (have, size, have as f32 / size as f32)
    }
}

/// A package that was downloaded or made, and its SHA-256: the one of the
/// release or of its small update.
#[derive(Clone, Debug, PartialEq)]
pub struct Got {
    pub file: PathBuf,
    pub sha256: String,
}

pub enum Stage {
    /// "A new version is available", with the package for this copy or why
    /// there is none.
    Offer(Result<Kind, String>),
    Downloading(Kind, Arc<Download>),
    /// Downloaded: it is installed after NotepadEX was quit.
    Ready(Kind),
    Failed(String),
}

pub struct Update {
    pub release: Release,
    pub stage: Stage,
    /// Found by the auto-updater, nobody asked.
    pub automatic: bool,
}

/// The release, or why the check failed.
type Answer = Arc<Mutex<Option<Result<Release, String>>>>;

#[derive(Default)]
pub struct State {
    /// A check that is going on, and whether nobody asked for it.
    pending: Option<(Answer, bool)>,
    pub update: Option<Update>,
    /// The window of ? > Update NotepadEX is open. While it is not, the
    /// status bar shows the update.
    pub open: bool,
    /// Held by the window that looks for updates on its own, so that several
    /// windows do not all download the same one.
    lock: Option<std::fs::File>,
    next_try: Option<Instant>,
    next_check: Option<Instant>,
    /// The answer of the install wizard was taken over, and what the
    /// installer was told last: whether NotepadEX updates itself.
    #[cfg(windows)]
    told: Option<bool>,
    /// What the last update left was deleted.
    cleaned: bool,
    /// The release of the version to return to, asked for at GitHub.
    returning: Option<(Previous, Answer)>,
    /// The version whose download was cancelled in this run.
    dismissed: Option<String>,
    /// "Restart Now": NotepadEX quits to be updated and starts again. True
    /// once it is quitting: when it then stays open after all, it does not.
    restart: Option<bool>,
}

impl State {
    pub fn leaving(&self) -> bool {
        self.restart.is_some()
    }
}

fn agent(proxy: &str) -> Result<ureq::Agent, String> {
    let mut builder = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(20))
        // of one read: a download may take as long as it needs
        .timeout_read(Duration::from_secs(30))
        .user_agent("NotepadEX-updater");
    if !proxy.is_empty() {
        builder = builder.proxy(ureq::Proxy::new(proxy).map_err(|e| e.to_string())?);
    }
    // the test's server is on this computer
    #[cfg(test)]
    {
        builder = builder.try_proxy_from_env(false);
    }
    Ok(builder.build())
}

/// The newest release. When updates have to be signed, one that is newer
/// than this version comes with its checked package for the program at
/// `exe`; without a good signature it is an error.
fn fetch_latest(proxy: &str, exe: &Path) -> Result<Release, String> {
    let release = fetch_release(proxy, LATEST)?;
    if newer(&release.version, CURRENT) {
        trusted(release, proxy, exe)
    } else {
        Ok(release)
    }
}

/// `release` with its checked package for the program at `exe`, or why it
/// is not to be trusted. As it is while updates need no signature.
fn trusted(mut release: Release, proxy: &str, exe: &Path) -> Result<Release, String> {
    if signature::required() {
        let get = |url: &str| text_of(proxy, url, 4096);
        let all = release.clone();
        release
            .check_signature(Kind::of(exe).ok(), get, signature::checked)
            .map_err(|e| {
                format!(
                    "v{} was found, but it cannot be trusted: {e}. It was not downloaded. Try again later.",
                    release.version
                )
            })?;
        if let Ok(kind) = Kind::of(exe) {
            let name = kind.file_name(&release.version);
            if let Some(p) = release.packages.iter_mut().find(|p| p.name == name) {
                let get = |url: &str| text_of(proxy, url, small::LONGEST_LIST);
                p.small = small::find(&all, kind, exe, get, signature::checked);
            }
        }
    }
    Ok(release)
}

/// The release that GitHub describes at `url`. Its signature is not checked
/// yet ([`trusted`]).
fn fetch_release(proxy: &str, url: &str) -> Result<Release, String> {
    if crate::outside::kept_in("look up a version", "") {
        return Err("not in a test".into());
    }
    let text = agent(proxy)?
        .get(url)
        .set("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(20))
        .call()
        .map_err(|e| e.to_string())?
        .into_string()
        .map_err(|e| e.to_string())?;
    let body = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    Release::parse(&body)
}

/// Downloads a checksum, a signature or a list, up to `most` bytes of it.
pub fn text_of(proxy: &str, url: &str, most: u64) -> Result<String, String> {
    let mut text = String::new();
    agent(proxy)?
        .get(url)
        .timeout(Duration::from_secs(20))
        .call()
        .map_err(|e| e.to_string())?
        .into_reader()
        .take(most)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    Ok(text)
}

fn sha256_of(file: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(file)?;
    let mut hash = sha2::Sha256::new();
    let mut buf = vec![0; 1 << 16];
    loop {
        match file.read(&mut buf)? {
            0 => return Ok(hex(&hash.finalize())),
            n => hash.update(&buf[..n]),
        }
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Downloads `package` into `dir` and checks it, or makes it there from the
/// program at `exe` and what changed. One that is there already is not
/// downloaded again.
pub fn download(
    package: &Package,
    dir: &Path,
    exe: &Path,
    proxy: &str,
    d: &Download,
    progress: impl Fn(),
) -> Result<Got, String> {
    let to = dir.join(&package.name);
    let got = |sha256: &String| Got {
        file: to.clone(),
        sha256: sha256.clone(),
    };
    let makes = package.small.as_ref().map(|s| &s.makes);
    if let Ok(h) = sha256_of(&to) {
        if h == package.sha256 || Some(&h) == makes {
            return Ok(got(&h));
        }
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    // another window may download it too
    let part = |ending: &str| {
        let id = std::process::id();
        dir.join(format!("{}.{id}.{ending}", package.name))
    };
    if let Some(small) = &package.small {
        let (patch, made) = (part("patch"), part("made"));
        d.start(small.size);
        let r = fetch(&small.url, &small.sha256, &patch, proxy, d, &progress)
            .and_then(|()| {
                d.making.store(true, Relaxed);
                progress();
                small::make(package, small, &patch, exe, &made, || !d.cancelled())
            })
            .and_then(|()| std::fs::rename(&made, &to).map_err(|e| e.to_string()));
        let _ = std::fs::remove_file(&patch);
        let _ = std::fs::remove_file(&made);
        match r {
            Ok(()) => return Ok(got(&small.makes)),
            Err(e) if d.cancelled() => return Err(e),
            // the whole package then
            Err(_) => {}
        }
    }
    let part = part("part");
    d.start(package.size);
    let r = fetch(&package.url, &package.sha256, &part, proxy, d, &progress)
        .and_then(|()| std::fs::rename(&part, &to).map_err(|e| e.to_string()));
    if r.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    r.map(|()| got(&package.sha256))
}

/// Downloads the file with that SHA-256 to `to`. No more than the size of
/// `d` is read.
fn fetch(
    url: &str,
    sha256: &str,
    to: &Path,
    proxy: &str,
    d: &Download,
    progress: &impl Fn(),
) -> Result<(), String> {
    let answer = agent(proxy)?.get(url).call().map_err(|e| e.to_string())?;
    let mut from = answer.into_reader();
    let mut file = std::fs::File::create(to).map_err(|e| e.to_string())?;
    let mut hash = sha2::Sha256::new();
    let mut buf = vec![0; 1 << 16];
    loop {
        if d.cancelled() {
            return Err("cancelled".into());
        }
        let n = from.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        if d.have.fetch_add(n as u64, Relaxed) + n as u64 > d.size.load(Relaxed) {
            return Err("the file is not the one of the release".into());
        }
        progress();
    }
    file.sync_all().map_err(|e| e.to_string())?;
    if hex(&hash.finalize()) != sha256 {
        return Err("the file is damaged (its SHA-256 is not the release's)".into());
    }
    Ok(())
}

/// The program, as it is called on the disk.
fn exe() -> PathBuf {
    crate::appimage::program().unwrap_or_default()
}

/// The package of `release` that updates this copy, or why there is none.
fn kind_for(release: &Release) -> Result<Kind, String> {
    kind_of(release, &exe())
}

fn kind_of(release: &Release, exe: &Path) -> Result<Kind, String> {
    let kind = Kind::of(exe).map_err(str::to_string)?;
    match release.package(kind) {
        Some(_) => Ok(kind),
        None => Err("the release has no package for it yet".into()),
    }
}

/// The entries of Preferences > MISC. > Auto-updater.
const DISABLED: usize = 0;
const ON_STARTUP: usize = 1;
const ON_EXIT: usize = 2;

fn mode(app: &App) -> usize {
    crate::prefs::choice(app.dialogs.preference_page("MISC."), "IDC_COMBO_AUTOUPDATE")
}

fn look(app: &mut App, ctx: &egui::Context, quiet: bool) {
    let slot: Answer = Arc::default();
    app.updater.desktop.pending = Some((slot.clone(), quiet));
    let proxy = super::proxy();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let r = fetch_latest(&proxy, &exe());
        *slot.lock().unwrap() = Some(r);
        ctx.request_repaint();
    });
}

/// ? > Update NotepadEX.
pub fn check(app: &mut App, ctx: &egui::Context) {
    let s = &mut app.updater.desktop;
    if s.update.is_some() {
        // what there is to say about it
        s.open = true;
        let id = crate::os_window::viewport_id("update");
        ctx.send_viewport_cmd_to(id, egui::ViewportCommand::Focus);
        return;
    }
    match &mut s.pending {
        Some((_, quiet)) => *quiet = false,
        None => look(app, ctx, false),
    }
    app.notify(ctx, "Looking for a newer version of NotepadEX...");
}

pub fn frame(app: &mut App, ctx: &egui::Context) {
    #[cfg(windows)]
    wizard(app);
    automatic(app, ctx);
    if let Some(quitting) = app.updater.desktop.restart {
        if app.is_exiting() {
            app.updater.desktop.restart = Some(true);
        } else if quitting {
            // the save prompt was cancelled: NotepadEX stays open
            app.updater.desktop.restart = None;
        }
    }
    let answer = app
        .updater
        .desktop
        .pending
        .as_ref()
        .and_then(|(slot, quiet)| Some((slot.lock().unwrap().take()?, *quiet)));
    if let Some((result, quiet)) = answer {
        app.updater.desktop.pending = None;
        found(app, ctx, result, quiet);
    }
    return_found(app, ctx);
    downloaded(app);
    window(app, ctx);
}

/// Takes over what was answered in the install wizard, and keeps the
/// installer's note of the setting: a later wizard starts with it.
#[cfg(windows)]
fn wizard(app: &mut App) {
    use super::installer;
    if cfg!(any(test, debug_assertions)) {
        return;
    }
    if app.updater.desktop.told.is_none() {
        // a portable copy leaves it to the installed one
        if Kind::of(&exe()) != Ok(Kind::Msi) {
            app.updater.desktop.told = Some(mode(app) != DISABLED);
            return;
        }
        if let Some(on) = installer::answer() {
            let new = answered(mode(app), on);
            let page = app.dialogs.preference_page_mut("MISC.");
            page.selected.insert("IDC_COMBO_AUTOUPDATE".into(), new);
        }
    }
    let on = mode(app) != DISABLED;
    if app.updater.desktop.told != Some(on) {
        app.updater.desktop.told = Some(on);
        if Kind::of(&exe()) == Ok(Kind::Msi) {
            installer::tell(on);
        }
    }
}

/// The setting after the install wizard's tick was left on or off.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn answered(mode: usize, on: bool) -> usize {
    match (on, mode) {
        (false, _) => DISABLED,
        (true, DISABLED) => ON_STARTUP,
        (true, mode) => mode,
    }
}

/// The part of one window: it looks for updates when it starts and then
/// from time to time.
fn automatic(app: &mut App, ctx: &egui::Context) {
    // a build being worked on does not replace itself
    if cfg!(debug_assertions) {
        return;
    }
    let now = Instant::now();
    let s = &mut app.updater.desktop;
    if s.lock.is_none() {
        if s.next_try.is_some_and(|t| t > now) {
            return;
        }
        s.next_try = Some(now + TAKE_OVER);
        s.lock = take_lock();
        if s.lock.is_none() {
            return;
        }
        start(app, ctx);
    }
    let s = &mut app.updater.desktop;
    // until then the files of the previous version are kept: it can be put back
    if !s.cleaned && crate::safe_start::started_well() {
        s.cleaned = true;
        Stored::edit(|s| s.previous = None);
        std::thread::spawn(|| install::clean_up(&exe()));
    }
    if s.next_check.is_none_or(|t| t <= now) {
        s.next_check = Some(now + AGAIN);
        if s.pending.is_none() && mode(app) == ON_STARTUP {
            look(app, ctx, true);
        }
    }
}

/// What became of the last update, and its leftovers.
fn start(app: &mut App, ctx: &egui::Context) {
    let stored = Stored::read();
    if let Some(version) = stored.installing {
        let back = stored.back.as_ref() == Some(&version);
        if back && version != CURRENT {
            let e = stored.error;
            let e = e.unwrap_or("the installation did not finish".into());
            return_failed(app, version, e);
        } else if back {
            app.notify(ctx, format!("NotepadEX is back at v{CURRENT}"));
        } else if !newer(&version, CURRENT) {
            app.notify(ctx, format!("NotepadEX was updated to v{CURRENT}"));
        } else if let Some(release) = stored.latest.filter(|r| r.version == version) {
            let e = stored.error;
            app.updater.desktop.update = Some(Update {
                release,
                stage: Stage::Failed(e.unwrap_or("the installation did not finish".into())),
                automatic: true,
            });
            Stored::edit(|s| s.failed = Some(version));
        }
        Stored::edit(|s| {
            s.installing = None;
            s.error = None;
        });
    }
    Stored::edit(|s| s.back = None);
    let keep = stored
        .ready
        .filter(|r| newer(&r.version, CURRENT))
        .map(|r| r.file);
    if keep.is_none() {
        Stored::edit(|s| s.ready = None);
    }
    std::thread::spawn(move || {
        for e in std::fs::read_dir(dir()).into_iter().flatten().flatten() {
            let name = e.file_name();
            let kept = ["state.json", "lock", "install.log"];
            if !kept.iter().any(|k| name == *k) && Some(e.path()) != keep {
                let _ = std::fs::remove_file(e.path());
            }
        }
    });
}

/// The answer of a check. `quiet`: nobody asked for it, so a newer version
/// is downloaded without a word.
fn found(app: &mut App, ctx: &egui::Context, result: Result<Release, String>, quiet: bool) {
    let release = match result {
        Ok(r) => r,
        Err(_) if quiet => return,
        Err(e) => {
            app.dialogs
                .message(TITLE, format!("The update check failed:\n{e}"));
            return;
        }
    };
    if !newer(&release.version, CURRENT) {
        if !quiet {
            app.dialogs.message(
                TITLE,
                format!("No update is available: v{CURRENT} is the latest version."),
            );
        }
        return;
    }
    Stored::edit(|s| s.latest = Some(release.clone()));
    if !quiet {
        offer(app, release);
        return;
    }
    let stored = Stored::read();
    let version = Some(&release.version);
    let s = &app.updater.desktop;
    let busy = s.update.as_ref().is_some_and(|u| {
        matches!(u.stage, Stage::Offer(_) | Stage::Downloading(..))
            || !newer(&release.version, &u.release.version)
    });
    if busy
        || mode(app) != ON_STARTUP
        || [&stored.skipped, &stored.failed, &s.dismissed].contains(&&version.cloned())
    {
        return;
    }
    match kind_for(&release) {
        Ok(kind) => {
            let mut update = Update {
                release,
                stage: Stage::Offer(Ok(kind)),
                automatic: true,
            };
            begin(&mut update, kind, ctx);
            app.updater.desktop.update = Some(update);
        }
        Err(why) if why == WINGET => app.notify(
            ctx,
            format!(
                "NotepadEX v{} is available. Update it with: {WINGET_COMMAND}",
                release.version
            ),
        ),
        // a package manager's copy, or a package that is still built
        Err(_) => app.notify(
            ctx,
            format!(
                "A new version of NotepadEX is available: v{}. See ? > {TITLE}",
                release.version
            ),
        ),
    }
}

/// Opens the window of ? > Update NotepadEX.
pub fn offer(app: &mut App, release: Release) {
    let kind = kind_for(&release);
    offer_for(app, release, kind);
}

/// The same, with the package for this copy or why there is none.
pub fn offer_for(app: &mut App, release: Release, kind: Result<Kind, String>) {
    let s = &mut app.updater.desktop;
    s.update = Some(Update {
        stage: Stage::Offer(kind),
        release,
        automatic: false,
    });
    s.open = true;
}

/// Takes the result of a download that ended.
fn downloaded(app: &mut App) {
    let Some(u) = &mut app.updater.desktop.update else {
        return;
    };
    let Stage::Downloading(kind, d) = &u.stage else {
        return;
    };
    let kind = *kind;
    let done = d.done.lock().unwrap().take();
    match done {
        Some(Ok(got)) => {
            if let Some(ready) = ready(&u.release, kind, got, exe(), u.automatic) {
                Stored::edit(|s| {
                    s.ready = Some(ready);
                    s.failed = None;
                });
            }
            u.stage = Stage::Ready(kind);
        }
        Some(Err(e)) => u.stage = Stage::Failed(e),
        None => {}
    }
}

fn ready(release: &Release, kind: Kind, got: Got, exe: PathBuf, automatic: bool) -> Option<Ready> {
    let package = release.package(kind)?;
    Some(Ready {
        version: release.version.clone(),
        kind,
        file: got.file,
        sha256: got.sha256,
        signed: package.signed,
        exe,
        automatic,
    })
}

fn close_program(app: &mut App) {
    app.pending_commands
        .push(crate::resources::cmd::IDM_FILE_EXIT);
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / 1e6)
}

#[derive(Clone, Copy, PartialEq)]
enum Do {
    Update,
    Page,
    /// Copies the command that updates winget's copy.
    Copy,
    Skip,
    Close,
    Cancel,
    Restart,
}

/// The window of ? > Update NotepadEX. It is not modal.
fn window(app: &mut App, ctx: &egui::Context) {
    if !app.updater.desktop.open {
        return;
    }
    let others = crate::platform::other_windows_running(app);
    let t = app.theme;
    let Some(u) = &app.updater.desktop.update else {
        app.updater.desktop.open = false;
        return;
    };
    let mut open = true;
    let mut action = None;
    crate::os_window::simple(ctx, "update", TITLE, status_popup::WIDTH, &mut open, |ui| {
        contents(ui, &t, u, others, true, &mut action);
    });
    if !open {
        action = Some(Do::Close);
    }
    if let Some(action) = action {
        act(app, ctx, action);
    }
}

/// The update in the status bar, while the updater works or has something
/// to say: a click shows more.
pub fn status(app: &mut App, ui: &mut egui::Ui) {
    if app.updater.desktop.open {
        return;
    }
    let Some(u) = &app.updater.desktop.update else {
        return;
    };
    let (text, part) = match &u.stage {
        Stage::Offer(_) => return,
        Stage::Downloading(_, d) => {
            let (.., part) = d.progress();
            (format!("Update {:.0}%", part * 100.0), Some(part))
        }
        Stage::Ready(_) => ("Update ready".to_string(), None),
        Stage::Failed(_) => ("Update failed".to_string(), None),
    };
    let t = app.theme;
    // as wide at 5% as at 100%
    let (width, up) = match part {
        Some(_) => (84.0, 1.0),
        None => (status_popup::field_width(ui, &text), 0.0),
    };
    let resp = status_popup::field(ui, &t, &text, width, up);
    let rect = resp.rect;
    if let Some(part) = part {
        let track = egui::Rect::from_min_max(
            egui::pos2(rect.left() + 6.0, rect.bottom() - 3.0),
            egui::pos2(rect.right() - 6.0, rect.bottom() - 1.0),
        );
        let mut bar = track;
        bar.set_width(track.width() * part);
        ui.painter().rect_filled(track, 1.0, t.line);
        ui.painter().rect_filled(bar, 1.0, t.accent);
    }
    let resp = resp.on_hover_text(TITLE);
    let mut action = None;
    status_popup::show(&resp, |ui| {
        let others = crate::platform::other_windows_running(app);
        if let Some(u) = &app.updater.desktop.update {
            contents(ui, &t, u, others, false, &mut action);
        }
        action.is_some_and(|a| a != Do::Page)
    });
    if let Some(action) = action {
        let ctx = ui.ctx().clone();
        act(app, &ctx, action);
    }
}

fn contents(
    ui: &mut egui::Ui,
    t: &crate::theme::Theme,
    u: &Update,
    others: bool,
    window: bool,
    action: &mut Option<Do>,
) {
    let version = &u.release.version;
    let mut buttons: Vec<(&str, Do, bool)> = Vec::new();
    let dim = |text: &str| RichText::new(text).color(t.dim_text);
    match &u.stage {
        Stage::Offer(kind) => {
            status_popup::heading(ui, format!("NotepadEX v{version} is available"));
            match kind {
                Ok(kind) => {
                    let size = u.release.package(*kind).map_or(0, Package::download);
                    ui.label(format!(
                        "This is v{CURRENT}. The update has {} MB. It is downloaded in the background and installed after you quit NotepadEX.",
                        megabytes(size)
                    ));
                    buttons.push(("Update", Do::Update, true));
                }
                Err(why) if why == WINGET => {
                    ui.label(format!(
                        "This is v{CURRENT}. It was installed with winget, so it does not update itself. Quit NotepadEX and run this in a terminal:"
                    ));
                    ui.add_space(4.0);
                    ui.label(RichText::new(WINGET_COMMAND).monospace());
                    ui.add_space(4.0);
                    ui.label(dim("A new version can take a while to get into winget."));
                    buttons.push(("Copy Command", Do::Copy, true));
                }
                Err(why) => {
                    ui.label(format!(
                        "This is v{CURRENT}. This copy of NotepadEX does not update itself: {why}."
                    ));
                    buttons.push(("Open Download Page", Do::Page, true));
                }
            }
            buttons.push(("Not Now", Do::Cancel, true));
        }
        Stage::Downloading(_, d) => {
            let (have, size, part) = d.progress();
            status_popup::heading(ui, format!("Downloading NotepadEX v{version}"));
            ui.add(
                egui::ProgressBar::new(part)
                    .desired_width(ui.available_width())
                    .desired_height(6.0)
                    .corner_radius(2)
                    .fill(t.accent),
            );
            ui.label(if d.making.load(Relaxed) {
                format!("{} MB downloaded. Preparing the update...", megabytes(size))
            } else {
                format!(
                    "{} of {} MB ({:.0}%)",
                    megabytes(have),
                    megabytes(size),
                    part * 100.0
                )
            });
            ui.label(dim(
                "You can go on working. It is installed after you quit NotepadEX.",
            ));
            buttons.push(("Cancel", Do::Cancel, true));
        }
        Stage::Ready(kind) => {
            status_popup::heading(ui, format!("NotepadEX v{version} is ready"));
            ui.label(match kind {
                Kind::Msi => "It is installed after you quit NotepadEX, whenever that is. Windows asks for permission then.",
                Kind::Deb => "It is installed after you quit NotepadEX, whenever that is. You are asked for your password then.",
                _ => "It is installed after you quit NotepadEX, whenever that is.",
            });
            if others {
                ui.label(dim(
                    "Other NotepadEX windows are open: it waits for the last one.",
                ));
            }
            buttons.push(("Restart Now", Do::Restart, !others));
            buttons.push(("Skip This Version", Do::Skip, true));
        }
        Stage::Failed(e) => {
            status_popup::heading(ui, format!("NotepadEX v{version} was not installed"));
            ui.label(e.as_str());
            buttons.push(("Try Again", Do::Update, true));
            buttons.push(("Open Download Page", Do::Page, true));
            buttons.push(("Skip", Do::Skip, true));
        }
    }
    // the others have a button for that page
    let page = match &u.stage {
        Stage::Failed(_) => false,
        Stage::Offer(Err(why)) => why == WINGET,
        _ => true,
    };
    if page && ui.link("What's new").clicked() {
        *action = Some(Do::Page);
    }
    if window && !matches!(u.stage, Stage::Offer(_)) {
        buttons.push(("Close", Do::Close, true));
    }
    if let Some(pressed) = status_popup::buttons(ui, buttons) {
        *action = Some(pressed);
    }
}

fn act(app: &mut App, ctx: &egui::Context, action: Do) {
    let bar = !app
        .dialogs
        .preference_page("General")
        .checked("IDC_CHECK_HIDESTATUSBAR");
    let s = &mut app.updater.desktop;
    let Some(u) = &mut s.update else {
        return;
    };
    let version = u.release.version.clone();
    match action {
        Do::Update => {
            match kind_for(&u.release) {
                Ok(kind) => begin(u, kind, ctx),
                Err(e) => u.stage = Stage::Failed(e),
            }
            // it goes on in the status bar
            s.open &= !bar;
        }
        Do::Page => {
            let page = u.release.page.clone();
            let _ = crate::platform::open_url(ctx, &page);
        }
        Do::Copy => {
            ctx.copy_text(WINGET_COMMAND.into());
            app.notify(ctx, format!("Copied: {WINGET_COMMAND}"));
        }
        Do::Cancel => {
            if let Stage::Downloading(_, d) = &u.stage {
                d.cancel.store(true, Relaxed);
            }
            s.update = None;
            s.open = false;
            s.dismissed = Some(version);
        }
        Do::Skip => {
            Stored::edit(|s| {
                s.skipped = Some(version);
                s.ready = None;
            });
            s.update = None;
            s.open = false;
        }
        Do::Close => {
            s.open = false;
            if matches!(u.stage, Stage::Offer(_)) {
                s.update = None;
            }
        }
        Do::Restart => {
            s.open = false;
            s.restart = Some(false);
            close_program(app);
        }
    }
}

/// Starts the download of the package for `kind`.
fn begin(u: &mut Update, kind: Kind, ctx: &egui::Context) {
    let Some(mut package) = u.release.package(kind).cloned() else {
        return;
    };
    // it could not be installed: the package of the release may do
    if Stored::read().failed.as_ref() == Some(&u.release.version) {
        package.small = None;
    }
    let d = Arc::new(Download::default());
    d.start(package.download());
    u.stage = Stage::Downloading(kind, d.clone());
    let (ctx, proxy) = (ctx.clone(), super::proxy());
    std::thread::spawn(move || {
        // the bar moves four times a second: typing goes first
        let progress = || ctx.request_repaint_after(Duration::from_millis(250));
        let r = download(&package, &dir(), &exe(), &proxy, &d, progress);
        *d.done.lock().unwrap() = Some(r);
        ctx.request_repaint();
    });
}

/// The program ends. When no other window is open, the helper is started:
/// it installs what was downloaded once this process is gone.
pub fn on_exit(app: &mut App) {
    if crate::outside::kept_in("update", "") || crate::platform::other_windows_running(app) {
        return;
    }
    let exe = exe();
    // winget updates it, also when a package from before is here
    if Kind::of(&exe) == Err(WINGET) {
        return;
    }
    let mode = mode(app);
    let restart = app.updater.desktop.restart.is_some();
    let Stored { ready, back, .. } = Stored::read();
    let ready = ready.is_some_and(|r| {
        r.exe == exe
            && (newer(&r.version, CURRENT) || back.as_ref() == Some(&r.version))
            && (mode != DISABLED || !r.automatic)
    });
    let look = !ready && mode == ON_EXIT && !cfg!(debug_assertions);
    if !ready && !look {
        return;
    }
    let mut args: Vec<std::ffi::OsString> = vec![HELPER.into(), exe.clone().into()];
    if look {
        args.push(LOOK.into());
    }
    if restart {
        args.push(RESTART.into());
        if !app.session.persist {
            args.push("-nosession".into());
        }
    }
    let _ = start_helper(&exe, &args);
}

/// Starts this program again as the helper. Windows does not replace a
/// program that runs, so there it is a copy.
fn start_helper(exe: &Path, args: &[std::ffi::OsString]) -> std::io::Result<()> {
    let dir = dir();
    std::fs::create_dir_all(&dir)?;
    let mut program = exe.to_path_buf();
    if cfg!(windows) {
        program = dir.join("notepadex-helper.exe");
        std::fs::copy(exe, &program)?;
    }
    let mut command = std::process::Command::new(program);
    command
        .args(args)
        .current_dir(&dir)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    // it outlives the terminal NotepadEX was started from
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let child = command.spawn()?;
    // The system closes the pipe when this process has ended: that is what
    // the helper waits for.
    std::mem::forget(child);
    Ok(())
}

/// Runs as the helper when this process was started as one; the exit code.
pub fn helper() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    if args.next()? != HELPER {
        return None;
    }
    let exe = PathBuf::from(args.next()?);
    let mut args = args.peekable();
    let look = args.next_if(|a| a == LOOK).is_some();
    let restart = args.next_if(|a| a == RESTART).is_some();
    // NotepadEX ended
    let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
    let r = finish(&exe, look);
    if let Err(e) = &r {
        eprintln!("NotepadEX was not updated: {e}");
    }
    if restart {
        let _ = std::process::Command::new(&exe)
            .args(args)
            .stdin(std::process::Stdio::null())
            .spawn();
    }
    Some(i32::from(r.is_err()))
}

fn finish(exe: &Path, look: bool) -> Result<(), String> {
    if look {
        look_now(exe)?;
    }
    // Somebody holds it when NotepadEX was started again in the meantime.
    // It is not disturbed: the update waits until that one is quit.
    let tries = (0..20).find_map(|_| {
        take_lock().or_else(|| {
            std::thread::sleep(Duration::from_millis(100));
            None
        })
    });
    let _lock = tries.ok_or("NotepadEX is in use")?;
    let stored = Stored::read();
    let Some(ready) = stored.ready.filter(|r| r.exe == exe) else {
        return Ok(());
    };
    if Kind::of(exe) == Err(WINGET) {
        Stored::edit(|s| s.ready = None);
        return Err(format!("{WINGET}. Use: {WINGET_COMMAND}"));
    }
    let back = stored.back.as_ref() == Some(&ready.version);
    Stored::edit(|s| {
        s.installing = Some(ready.version.clone());
        s.error = None;
        // the update that did not start is not installed by itself again
        if back {
            s.failed = Some(CURRENT.into());
        }
        s.previous = (!back).then(|| Previous {
            version: Some(CURRENT.into()),
            kind: ready.kind,
            exe: exe.to_path_buf(),
        });
    });
    let r = match sha256_of(&ready.file) {
        // downloaded by a version that did not check signatures
        Ok(_) if signature::required() && !ready.signed => {
            Err("the downloaded file is not signed".into())
        }
        Ok(h) if h == ready.sha256 => install::install(
            ready.kind,
            &ready.file,
            exe,
            &dir().join("install.log"),
            back,
        ),
        Ok(_) => Err("the downloaded file is damaged".into()),
        Err(e) => Err(e.to_string()),
    };
    Stored::edit(|s| {
        s.ready = None;
        s.error = r.clone().err();
    });
    r
}

/// "Enable on NotepadEX exit": the check and the download, after NotepadEX
/// was quit.
fn look_now(exe: &Path) -> Result<(), String> {
    let proxy = super::proxy();
    let release = fetch_latest(&proxy, exe)?;
    let stored = Stored::read();
    let version = Some(release.version.clone());
    if !newer(&release.version, CURRENT) || [&stored.skipped, &stored.failed].contains(&&version) {
        return Ok(());
    }
    let kind = kind_of(&release, exe)?;
    let package = release.package(kind).ok_or("no package")?;
    let got = download(package, &dir(), exe, &proxy, &Download::default(), || {})?;
    let ready = ready(&release, kind, got, exe.to_path_buf(), true);
    Stored::edit(|s| {
        s.latest = Some(release.clone());
        s.ready = ready;
    });
    Ok(())
}

// ----- back to the previous version -------------------------------------------

/// The version that an update replaced, while the new one has not started
/// well yet.
pub fn previous() -> Option<Previous> {
    let exe = exe();
    let kind = Kind::of(&exe).ok()?;
    let stored = Stored::read().previous;
    let known = stored
        .filter(|p| p.exe == exe && p.version.as_ref().is_some_and(|v| newer(CURRENT, v)))
        .filter(|p| p.kind == kind);
    if !kind.keeps_old_files() {
        return known;
    }
    install::has_old_files(&exe).then(|| Previous {
        version: known.and_then(|p| p.version),
        kind,
        exe,
    })
}

/// Puts the files of the previous version back. Returns the program to
/// start. The version that is left is not installed by itself again.
pub fn go_back() -> Result<PathBuf, String> {
    // renamed, this program would be found under its new name
    let exe = exe();
    install::put_back(&exe)?;
    Stored::edit(|s| {
        s.failed = Some(CURRENT.into());
        s.previous = None;
        s.installing = None;
        s.error = None;
        s.ready = None;
    });
    Ok(exe)
}

/// Looks for the package of the previous version, which the updater then
/// downloads and installs as it does with an update.
pub fn download_previous(app: &mut App, ctx: &egui::Context) {
    let Some(p) = previous() else {
        return;
    };
    let Some(version) = p.version.clone() else {
        return;
    };
    let slot: Answer = Arc::default();
    app.updater.desktop.returning = Some((p, slot.clone()));
    let url = format!("{BY_TAG}v{version}");
    let proxy = super::proxy();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let r = fetch_release(&proxy, &url).and_then(|r| {
            // the answer is not of another version
            if r.version != version {
                return Err("its release was not found".into());
            }
            trusted(r, &proxy, &exe())
        });
        *slot.lock().unwrap() = Some(r);
        ctx.request_repaint();
    });
}

fn return_found(app: &mut App, ctx: &egui::Context) {
    let s = &mut app.updater.desktop;
    let answer = s
        .returning
        .as_ref()
        .and_then(|(_, slot)| slot.lock().unwrap().take());
    let Some(answer) = answer else { return };
    let Some((p, _)) = s.returning.take() else {
        return;
    };
    let version = p.version.unwrap_or_default();
    let release = answer.and_then(|r| match r.package(p.kind) {
        Some(_) => Ok(r),
        None => Err("its package cannot be downloaded from here".into()),
    });
    match release {
        Ok(release) => {
            Stored::edit(|s| s.back = Some(version));
            let mut update = Update {
                release,
                stage: Stage::Offer(Ok(p.kind)),
                automatic: false,
            };
            begin(&mut update, p.kind, ctx);
            let s = &mut app.updater.desktop;
            s.update = Some(update);
            s.open = true;
        }
        Err(e) => return_failed(app, version, e),
    }
}

fn return_failed(app: &mut App, version: String, e: String) {
    let s = &mut app.updater.desktop;
    s.update = Some(Update {
        release: Release {
            version,
            page: crate::view_ops::RELEASES.to_string(),
            packages: Vec::new(),
        },
        stage: Stage::Failed(e),
        automatic: false,
    });
    s.open = true;
}
