//! The desktop program's updater. It stays out of the way:
//!
//! - It looks for a newer release and downloads it in the background. The
//!   status bar shows how far that is; a click there says more.
//! - The update is installed only after NotepadEX was quit, however long
//!   that takes, and only when no other NotepadEX runs. NotepadEX starts
//!   itself as a helper for that ([`helper`]), which waits for it to end.
//!
//! - A download that was cut off, by the network or because NotepadEX or the
//!   computer was shut down, goes on from there at the next start ([`fetch`]).
//! - It downloads only what changed when it can ([`small`]), else the whole
//!   package.
//! - Once NotepadEX has a key ([`signature`]), a release is only offered
//!   when it is signed with it.
//! - On its own it takes a release when it is the turn of this computer
//!   ([`stages`]): a few computers are first, and all have it after two days.
//! - A release that was withdrawn is never installed ([`trust`]).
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
use super::stages;
use super::trust::{self, Keys, Trust};
use crate::app::App;
use crate::status_popup;
use egui::RichText;
use serde::{Deserialize, Serialize};
use sha2::Digest as _;
use std::fs::File;
use std::io::{Read as _, Seek as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const LATEST: &str = "https://api.github.com/repos/iairu/notepadex/releases/latest";
/// The newest releases, for a computer whose turn for the last has not come.
const NEWEST: &str = "https://api.github.com/repos/iairu/notepadex/releases?per_page=10";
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
/// The same while a download waits to go on and GitHub does not answer.
const SOON: Duration = Duration::from_secs(10 * 60);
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
    /// It is not known whether it was withdrawn: the list is over.
    #[serde(default)]
    pub unsure: bool,
}

impl Release {
    /// Reads GitHub's answer.
    pub fn parse(body: &serde_json::Value) -> Result<Release, String> {
        let tag = body["tag_name"].as_str().unwrap_or_default();
        let version = tag.trim_start_matches(['v', 'V']);
        // it becomes part of file names
        let good = |c: char| c.is_ascii_alphanumeric() || ".-+".contains(c);
        if version.is_empty() || !version.chars().all(good) {
            return Err(crate::native_lang::ui("no release found").into_owned());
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
            unsure: false,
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
    /// The download that was started and has not ended.
    pub unfinished: Option<Unfinished>,
    /// The version whose installation was cut off once. It is tried once
    /// more with the same file.
    pub interrupted: Option<String>,
    /// The random number that decides when it is the turn of this computer
    /// ([`stages`]). It is never sent.
    pub seed: Option<String>,
    /// The newest chain of keys and the newest list of withdrawn versions, as
    /// they were signed ([`trust`]).
    pub chain: Option<String>,
    pub withdrawn: Option<String>,
}

/// A download to go on with at the next start.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Unfinished {
    pub version: String,
    pub exe: PathBuf,
    /// As in [`Ready`].
    pub automatic: bool,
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
            None => crate::native_lang::ui("the previous version").into_owned(),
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

    /// Whether the file `name` of the updater's folder is a part of a
    /// download that can still go on.
    pub fn goes_on(&self, name: &str) -> bool {
        let Some(latest) = &self.latest else {
            return false;
        };
        let asked = self.unfinished.as_ref().map(|u| &u.version) == Some(&latest.version);
        if !newer(&latest.version, CURRENT)
            || (self.skipped.as_ref() == Some(&latest.version) && !asked)
        {
            return false;
        }
        latest.packages.iter().any(|p| {
            let small = p.small.as_ref().map(|s| &s.sha256);
            let mut sums = std::iter::once(&p.sha256).chain(small);
            sums.any(|sha256| part_name(&p.name, sha256) == name)
        })
    }

    /// The version whose download the user started and that has not ended.
    fn asked(&self) -> Option<&str> {
        let unfinished = self.unfinished.as_ref().filter(|u| !u.automatic);
        unfinished.map(|u| u.version.as_str())
    }

    /// Takes note that the installation of `version` ended without a word:
    /// the computer was shut down, for example. True when the file that was
    /// downloaded is to be installed once more, which is done only once.
    pub fn install_again(&mut self, version: &str, exe: &Path) -> bool {
        let there = self
            .ready
            .as_ref()
            .is_some_and(|r| r.version == version && r.exe == exe && r.file.is_file());
        let again = there && self.error.is_none() && self.interrupted.as_deref() != Some(version);
        self.interrupted = again.then(|| version.to_string());
        again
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

/// For the user. It ends at 99: after that it says that the update is ready.
pub fn percent(part: f32) -> u32 {
    ((part * 100.0) as u32).min(99)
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
type Answer<T = Release> = Arc<Mutex<Option<Result<T, String>>>>;

#[derive(Default)]
pub struct State {
    /// A check that is going on, and whether nobody asked for it. It can end
    /// without a release then: the turn of this computer has not come.
    pending: Option<(Answer<Option<Release>>, bool)>,
    pub update: Option<Update>,
    /// The window of ? > Update NotepadEX is open. While it is not, the
    /// status bar shows the update.
    pub open: bool,
    /// Held by the window that looks for updates on its own, so that several
    /// windows do not all download the same one.
    lock: Option<std::fs::File>,
    /// Another thread tries to get it: the disk may not answer.
    locking: Option<std::sync::mpsc::Receiver<Option<std::fs::File>>>,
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
    /// It was said that this version was withdrawn.
    told_withdrawn: bool,
    /// What the last run did not finish to download.
    unfinished: Option<Unfinished>,
    /// "Restart Now": NotepadEX quits to be updated and starts again. True
    /// once it is quitting: when it then stays open after all, it does not.
    restart: Option<bool>,
}

impl State {
    pub fn leaving(&self) -> bool {
        self.restart.is_some()
    }

    /// This window is the one that looks for updates, or tries to be.
    #[cfg(test)]
    pub(super) fn looks(&self) -> bool {
        self.lock.is_some() || self.locking.is_some()
    }
}

pub fn agent(proxy: &str) -> Result<ureq::Agent, String> {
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
        // it sends half, and the rest not before the test is done
        builder = builder.timeout_read(Duration::from_secs(600) * crate::uitest::SLOWER);
    }
    Ok(builder.build())
}

/// The newest release that was not withdrawn. When updates have to be signed,
/// one that is newer than this version comes with its checked package for the
/// program at `exe`; without a good signature it is an error.
fn fetch_latest(proxy: &str, exe: &Path) -> Result<Release, String> {
    let (latest, now) = fetch_json(proxy, LATEST)?;
    let mut release = Release::parse(&latest)?;
    let trust = ask_trust(proxy, ASK);
    if trust.withdrawn(&release.version).is_some() {
        let (list, _) = fetch_json(proxy, NEWEST)?;
        let good = |r: &serde_json::Value| trust.withdrawn(stages::version(r)).is_none();
        release = match stages::newest(&list, CURRENT, good) {
            Some(other) => Release::parse(other)?,
            // there is nothing to update to
            None => Release {
                version: CURRENT.into(),
                packages: Vec::new(),
                ..release
            },
        };
    }
    if newer(&release.version, CURRENT) {
        release.unsure = trust.is_over(now);
        trusted(release, proxy, exe, &trust)
    } else {
        Ok(release)
    }
}

/// How long GitHub has for the answer about keys and withdrawn versions, and
/// how long after NotepadEX was quit.
const ASK: Duration = Duration::from_secs(20);
const ASK_AT_THE_END: Duration = Duration::from_secs(5);

/// The keys and the withdrawn versions that this computer knows of.
fn known_trust() -> Trust {
    trust_with(&Stored::read(), (None, None))
}

fn trust_with(stored: &Stored, found: (Option<&str>, Option<&str>)) -> Trust {
    let remembered = (stored.chain.as_deref(), stored.withdrawn.as_deref());
    Trust::new(&Keys::first_ones(), &Keys::built_in(), remembered, found)
}

/// The same, after a look at GitHub. When that does not answer, what is known
/// counts, until the list is over.
fn ask_trust(proxy: &str, timeout: Duration) -> Trust {
    if !signature::required() {
        return known_trust();
    }
    let get = |name: &str| {
        let url = format!("{}{name}", trust::BESIDE);
        text_within(proxy, &url, trust::LONGEST, timeout).ok()
    };
    let (chain, list) = (get(trust::CHAIN), get(trust::LIST));
    let mut trust = None;
    Stored::edit(|s| {
        let before = trust_with(s, (None, None));
        let now = trust_with(s, (chain.as_deref(), list.as_deref()));
        // what the lost key signed is not trusted any more
        if now.keys.recovered_since(&before.keys) {
            s.ready = None;
            s.latest = None;
            s.unfinished = None;
        }
        s.chain = Some(now.keys.chain.clone()).filter(|c| !c.is_empty());
        // one that is no longer good stays: there was a list
        if let Some(l) = &now.list {
            s.withdrawn = Some(l.text.clone());
        }
        trust = Some(now);
    });
    trust.unwrap_or_else(known_trust)
}

/// The newest release that this computer gets without being asked for it, as
/// [`fetch_latest`] has it. None when there is nothing new, or its turn has
/// not come.
fn fetch_automatic(proxy: &str, exe: &Path) -> Result<Option<Release>, String> {
    let (latest, now) = fetch_json(proxy, LATEST)?;
    if !newer(&Release::parse(&latest)?.version, CURRENT) {
        return Ok(None);
    }
    Stored::edit(|s| s.seed = s.seed.take().or_else(stages::new_seed));
    let stored = Stored::read();
    // it could not be stored: another number each time would mean that its
    // turn comes too early
    let Some(seed) = &stored.seed else {
        return Err("the updater's folder cannot be written to".into());
    };
    let trust = ask_trust(proxy, ASK);
    if trust.is_over(now) {
        return Err("the list of withdrawn versions is out of date".into());
    }
    let withdrawn = |version: &str| trust.withdrawn(version).is_some();
    let turn = stages::Turn {
        seed,
        now,
        signed: signature::required(),
        asked: stored.asked(),
        hurry: withdrawn(CURRENT),
        withdrawn: &withdrawn,
    };
    let kind = Kind::of(exe).ok();
    let package = |version: &str| kind.map(|k| k.file_name(version));
    let version = Release::parse(&latest)?.version;
    if turn.has_come(&latest, package(&version).as_deref()) {
        return trusted(Release::parse(&latest)?, proxy, exe, &trust).map(Some);
    }
    let (list, _) = fetch_json(proxy, NEWEST)?;
    match turn.newest(&list, CURRENT, package) {
        Some(release) => trusted(Release::parse(release)?, proxy, exe, &trust).map(Some),
        None => Ok(None),
    }
}

/// `release` with its checked package for the program at `exe`, or why it
/// is not to be trusted. As it is while updates need no signature.
fn trusted(
    mut release: Release,
    proxy: &str,
    exe: &Path,
    trust: &Trust,
) -> Result<Release, String> {
    if let Some(why) = trust.withdrawn(&release.version) {
        return Err(why);
    }
    let checked = |name: &str, sums: &str, signature: &str| {
        signature::checked(&trust.keys.keys, name, sums, signature)
    };
    if signature::required() {
        let get = |url: &str| text_of(proxy, url, 4096);
        let all = release.clone();
        release
            .check_signature(Kind::of(exe).ok(), get, checked)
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
                p.small = small::find(&all, kind, exe, get, checked);
            }
        }
    }
    Ok(release)
}

/// The release that GitHub describes at `url`. Its signature is not checked
/// yet ([`trusted`]).
fn fetch_release(proxy: &str, url: &str) -> Result<Release, String> {
    Release::parse(&fetch_json(proxy, url)?.0)
}

/// GitHub's answer, and the time there in seconds since 1970.
fn fetch_json(proxy: &str, url: &str) -> Result<(serde_json::Value, i64), String> {
    if crate::outside::kept_in("look up a version", "") {
        return Err("not in a test".into());
    }
    let answer = agent(proxy)?
        .get(url)
        .set("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(20))
        .call()
        .map_err(|e| e.to_string())?;
    let now = answer.header("Date").and_then(stages::header_seconds);
    let now = now.unwrap_or_else(|| {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        now.map_or(0, |d| d.as_secs() as i64)
    });
    let text = answer.into_string().map_err(|e| e.to_string())?;
    let body = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    Ok((body, now))
}

/// Downloads a checksum, a signature or a list, up to `most` bytes of it.
pub fn text_of(proxy: &str, url: &str, most: u64) -> Result<String, String> {
    text_within(proxy, url, most, Duration::from_secs(20))
}

fn text_within(proxy: &str, url: &str, most: u64, timeout: Duration) -> Result<String, String> {
    let mut text = String::new();
    agent(proxy)?
        .get(url)
        .timeout(timeout)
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
    if let Some(small) = &package.small {
        d.start(small.size);
        let (part, r) = fetch(
            &small.url,
            &package.name,
            &small.sha256,
            dir,
            proxy,
            d,
            &progress,
        );
        match r {
            Ok(()) => {
                // another window may make it too
                let id = std::process::id();
                let made = dir.join(format!("{}.{id}.made", package.name));
                d.making.store(true, Relaxed);
                progress();
                let r = small::make(package, small, &part, exe, &made, || !d.cancelled())
                    .and_then(|()| std::fs::rename(&made, &to).map_err(|e| e.to_string()));
                let _ = std::fs::remove_file(&made);
                if r.is_err() && d.cancelled() {
                    return Err("cancelled".into());
                }
                let _ = std::fs::remove_file(&part);
                if r.is_ok() {
                    return Ok(got(&small.makes));
                }
            }
            Err(e) if d.cancelled() => return Err(e.text()),
            // the rest of it is less than the whole package
            Err(e @ Stop::Cut { more: true, .. }) => return Err(e.text()),
            Err(_) => {}
        }
        // the whole package then
    }
    d.start(package.size);
    let (part, r) = fetch(
        &package.url,
        &package.name,
        &package.sha256,
        dir,
        proxy,
        d,
        &progress,
    );
    r.map_err(Stop::text)?;
    std::fs::rename(&part, &to).map_err(|e| e.to_string())?;
    Ok(got(&package.sha256))
}

/// Why a download ended early.
enum Stop {
    Cancelled,
    /// It can go on later. `more`: something was downloaded this time.
    Cut {
        why: String,
        more: bool,
    },
    /// What was downloaded is of no use.
    Bad(String),
}

impl Stop {
    fn text(self) -> String {
        match self {
            Stop::Cancelled => "cancelled".into(),
            Stop::Cut { why, more: false } => why,
            Stop::Cut { why, more: true } => format!(
                "The download was cut off: {why}. It goes on from there when you try again or start NotepadEX the next time."
            ),
            Stop::Bad(why) => why,
        }
    }
}

/// The file that a download of `name` with that SHA-256 is gathered in. It
/// is the same one at the next start.
pub fn part_name(name: &str, sha256: &str) -> String {
    let id: String = sha256
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(16)
        .collect();
    format!("{name}.{id}.part")
}

/// Opens that file in `dir`, or one of this process alone while another
/// window downloads the same. The last answer is whether it can be kept.
fn open_part(dir: &Path, name: &str, sha256: &str) -> std::io::Result<(PathBuf, File, bool)> {
    let open = |path: &Path| {
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
    };
    let path = dir.join(part_name(name, sha256));
    let file = open(&path)?;
    if file.try_lock().is_ok() {
        return Ok((path, file, true));
    }
    let path = dir.join(format!("{name}.{}.part", std::process::id()));
    let file = open(&path)?;
    file.set_len(0)?;
    Ok((path, file, false))
}

/// Downloads the file with that SHA-256 into `dir`, after what is there of
/// it from before, and says where it is. Its size is the one of `d`.
fn fetch(
    url: &str,
    name: &str,
    sha256: &str,
    dir: &Path,
    proxy: &str,
    d: &Download,
    progress: &impl Fn(),
) -> (PathBuf, Result<(), Stop>) {
    let (path, mut file, keep) = match open_part(dir, name, sha256) {
        Ok(opened) => opened,
        Err(e) => return (PathBuf::new(), Err(Stop::Bad(e.to_string()))),
    };
    let before = file.metadata().map_or(0, |m| m.len());
    let mut r = go_on(url, sha256, &mut file, proxy, d, progress);
    // what was there may be what is wrong, after a power cut for example
    if before > 0 && matches!(r, Err(Stop::Bad(_))) && file.set_len(0).is_ok() {
        r = go_on(url, sha256, &mut file, proxy, d, progress);
    }
    let empty = file.metadata().map_or(0, |m| m.len()) == 0;
    drop(file);
    if matches!(r, Err(Stop::Bad(_))) || (r.is_err() && (empty || !keep)) {
        let _ = std::fs::remove_file(&path);
    }
    (path, r)
}

/// Downloads what `file` does not have yet, and checks all of it.
fn go_on(
    url: &str,
    sha256: &str,
    file: &mut File,
    proxy: &str,
    d: &Download,
    progress: &impl Fn(),
) -> Result<(), Stop> {
    let size = d.size.load(Relaxed);
    let disk = |e: std::io::Error| Stop::Cut {
        why: e.to_string(),
        more: false,
    };
    let mut hash = sha2::Sha256::new();
    let mut buf = vec![0; 1 << 16];
    let mut have = 0;
    file.rewind().map_err(disk)?;
    loop {
        if d.cancelled() {
            return Err(Stop::Cancelled);
        }
        let n = file.read(&mut buf).map_err(disk)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        have += n as u64;
    }
    if have < size {
        let mut request = agent(proxy).map_err(Stop::Bad)?.get(url);
        if have > 0 {
            request = request.set("Range", &format!("bytes={have}-"));
        }
        let answer = request.call().map_err(|e| match e {
            // the file there is shorter than it should be
            ureq::Error::Status(416, _) => Stop::Bad(e.to_string()),
            e => Stop::Cut {
                why: e.to_string(),
                more: false,
            },
        })?;
        let rest = answer.status() == 206
            && answer
                .header("Content-Range")
                .is_some_and(|r| r.starts_with(&format!("bytes {have}-")));
        if have > 0 && !rest {
            // the server starts over
            file.set_len(0).map_err(disk)?;
            file.rewind().map_err(disk)?;
            hash = sha2::Sha256::new();
            have = 0;
        }
        d.have.store(have, Relaxed);
        progress();
        let whole = answer.header("Content-Length").is_some();
        let from = have;
        let mut answer = answer.into_reader();
        let cut = |why: String, have: u64| Stop::Cut {
            why,
            more: have > from,
        };
        loop {
            if d.cancelled() {
                return Err(Stop::Cancelled);
            }
            let n = answer
                .read(&mut buf)
                .map_err(|e| cut(e.to_string(), have))?;
            if n == 0 {
                break;
            }
            if have + n as u64 > size {
                return Err(Stop::Bad("the file is not the one of the release".into()));
            }
            file.write_all(&buf[..n])
                .map_err(|e| cut(e.to_string(), have))?;
            hash.update(&buf[..n]);
            have += n as u64;
            d.have.store(have, Relaxed);
            progress();
        }
        // with a length, the server had no more than that
        if have < size && !whole {
            return Err(cut("the connection was closed".into(), have));
        }
        file.sync_all().map_err(disk)?;
    }
    d.have.store(have, Relaxed);
    if have != size || hex(&hash.finalize()) != sha256 {
        return Err(Stop::Bad(
            "the file is damaged (its SHA-256 is not the release's)".into(),
        ));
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
    let slot: Answer<Option<Release>> = Arc::default();
    app.updater.desktop.pending = Some((slot.clone(), quiet));
    let proxy = super::proxy();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let r = if quiet {
            fetch_automatic(&proxy, &exe())
        } else {
            fetch_latest(&proxy, &exe()).map(Some)
        };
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
    // the answer of a check that nobody asked for can be an older release
    if s.pending.as_ref().is_none_or(|(_, quiet)| *quiet) {
        look(app, ctx, false);
    }
    app.notify(ctx, "Looking for a newer version of NotepadEX...");
}

pub fn frame(app: &mut App, ctx: &egui::Context) {
    #[cfg(windows)]
    wizard(app);
    automatic(app, ctx, cfg!(debug_assertions));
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
pub(super) fn automatic(app: &mut App, ctx: &egui::Context, development: bool) {
    // a build being worked on does not replace itself, and a measurement or
    // a screenshot downloads nothing: each has an empty settings folder, and
    // would do so every time
    if development || crate::safe_start::scripted() {
        return;
    }
    let now = Instant::now();
    let s = &mut app.updater.desktop;
    if s.lock.is_none() {
        let Some(locking) = &s.locking else {
            if s.next_try.is_none_or(|t| t <= now) {
                s.next_try = Some(now + TAKE_OVER);
                let (send, receive) = std::sync::mpsc::channel();
                s.locking = Some(receive);
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    let _ = send.send(take_lock());
                    ctx.request_repaint();
                });
            }
            return;
        };
        let lock = locking.try_recv();
        if matches!(lock, Err(std::sync::mpsc::TryRecvError::Empty)) {
            return;
        }
        s.locking = None;
        s.lock = lock.ok().flatten();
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
        let asked = s.unfinished.as_ref().is_some_and(|u| !u.automatic);
        if s.pending.is_none() && (asked || mode(app) == ON_STARTUP) {
            look(app, ctx, true);
        }
    }
}

/// What became of the last update, and its leftovers.
fn start(app: &mut App, ctx: &egui::Context) {
    let mut stored = Stored::read();
    let exe = exe();
    let unfinished = stored.unfinished.clone();
    let unfinished = unfinished.filter(|u| newer(&u.version, CURRENT) && u.exe == exe);
    app.updater.desktop.unfinished = unfinished;
    if let Some(version) = stored.installing.take() {
        let back = stored.back.as_ref() == Some(&version);
        if back && version != CURRENT {
            let e = stored.error.take();
            let e = e.unwrap_or("the installation did not finish".into());
            return_failed(app, version, e);
        } else if back {
            app.notify(ctx, format!("NotepadEX is back at v{CURRENT}"));
        } else if !newer(&version, CURRENT) {
            app.notify(ctx, format!("NotepadEX was updated to v{CURRENT}"));
        } else if let Some(release) = stored.latest.clone().filter(|r| r.version == version) {
            let again = stored.install_again(&version, &exe);
            let interrupted = stored.interrupted.clone();
            Stored::edit(|s| s.interrupted = interrupted);
            let ready = stored.ready.as_ref().filter(|_| again);
            if let Some(ready) = ready {
                app.updater.desktop.update = Some(Update {
                    release,
                    stage: Stage::Ready(ready.kind),
                    automatic: ready.automatic,
                });
            } else {
                let e = stored.error.take();
                app.updater.desktop.update = Some(Update {
                    release,
                    stage: Stage::Failed(e.unwrap_or("the installation did not finish".into())),
                    automatic: true,
                });
                Stored::edit(|s| {
                    s.failed = Some(version);
                    s.ready = None;
                });
            }
        }
        Stored::edit(|s| {
            s.installing = None;
            s.error = None;
        });
    }
    Stored::edit(|s| s.back = None);
    let keep = stored
        .ready
        .take()
        .filter(|r| newer(&r.version, CURRENT))
        .map(|r| r.file);
    if keep.is_none() {
        Stored::edit(|s| s.ready = None);
    }
    std::thread::spawn(move || {
        for e in std::fs::read_dir(dir()).into_iter().flatten().flatten() {
            let name = e.file_name();
            let kept = ["state.json", "lock", "install.log"];
            let part = name.to_str().is_some_and(|n| stored.goes_on(n));
            if !part && !kept.iter().any(|k| name == *k) && Some(e.path()) != keep {
                let _ = std::fs::remove_file(e.path());
            }
        }
    });
}

/// The answer of a check. `quiet`: nobody asked for it, so a newer version
/// is downloaded without a word.
fn found(app: &mut App, ctx: &egui::Context, result: Result<Option<Release>, String>, quiet: bool) {
    let trust = known_trust();
    let s = &mut app.updater.desktop;
    let gone = s
        .update
        .as_ref()
        .and_then(|u| trust.withdrawn(&u.release.version));
    if let Some(why) = gone {
        // it was downloaded, and withdrawn since
        if let Some(Stage::Downloading(_, d)) = s.update.take().map(|u| u.stage) {
            d.cancel.store(true, Relaxed);
        }
        s.open = false;
        s.unfinished = None;
        Stored::edit(|s| {
            s.ready = None;
            s.unfinished = None;
        });
        app.notify(ctx, format!("The update to {why}"));
    } else if quiet && !s.told_withdrawn {
        if let Some(why) = trust.withdrawn(CURRENT) {
            s.told_withdrawn = true;
            app.notify(ctx, format!("This version of NotepadEX, {why}"));
        }
    }
    let release = match result {
        Ok(Some(r)) => r,
        Ok(None) => return,
        Err(_) if quiet => {
            let s = &mut app.updater.desktop;
            if s.unfinished.is_some() {
                s.next_check = Some(Instant::now() + SOON);
            }
            return;
        }
        Err(e) => {
            app.dialogs
                .message(TITLE, format!("The update check failed:\n{e}"));
            return;
        }
    };
    if !newer(&release.version, CURRENT) {
        if !quiet {
            let text = match trust.withdrawn(CURRENT) {
                Some(why) => format!("{why}\n\nThere is no newer version yet."),
                None => format!("No update is available: v{CURRENT} is the latest version."),
            };
            app.dialogs.message(TITLE, text);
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
    // the user started it, whatever the settings say
    let unfinished = app.updater.desktop.unfinished.take();
    let asked = unfinished.filter(|u| !u.automatic);
    let same = asked.as_ref().map(|u| &u.version) == version;
    let s = &app.updater.desktop;
    let busy = s.update.as_ref().is_some_and(|u| {
        matches!(u.stage, Stage::Offer(_) | Stage::Downloading(..))
            || !newer(&release.version, &u.release.version)
    });
    let refused = [&stored.skipped, &stored.failed, &s.dismissed].contains(&&version.cloned());
    if busy || (asked.is_none() && mode(app) != ON_STARTUP) || (refused && !same) {
        return;
    }
    match kind_for(&release) {
        Ok(kind) => {
            let mut update = Update {
                release,
                stage: Stage::Offer(Ok(kind)),
                automatic: asked.is_none(),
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
                    s.unfinished = None;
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
            (crate::said!("Update {}%", percent(part)), Some(part))
        }
        Stage::Ready(_) => (crate::native_lang::ui("Update ready").into_owned(), None),
        Stage::Failed(_) => (crate::native_lang::ui("Update failed").into_owned(), None),
    };
    let t = app.theme;
    let (width, up) = match part {
        // as wide at 5% as at 99%, in every language
        Some(_) => {
            let widest = crate::said!("Update {}%", 99);
            let wide = |text: &str| status_popup::field_width(ui, text);
            (wide(&widest).max(wide(&text)).max(84.0), 1.0)
        }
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
            if u.release.unsure {
                ui.label(dim(
                    "The list of withdrawn versions is out of date, so NotepadEX cannot tell whether this version was withdrawn.",
                ));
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
                crate::said!(
                    "{} of {} MB ({}%)",
                    megabytes(have),
                    megabytes(size),
                    percent(part)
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
            app.notify(ctx, crate::said!("Copied: {WINGET_COMMAND}"));
        }
        Do::Cancel => {
            if let Stage::Downloading(_, d) = &u.stage {
                d.cancel.store(true, Relaxed);
                Stored::edit(|s| s.unfinished = None);
            }
            s.update = None;
            s.open = false;
            s.dismissed = Some(version);
        }
        Do::Skip => {
            Stored::edit(|s| {
                s.skipped = Some(version);
                s.ready = None;
                s.unfinished = None;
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
    let stored = Stored::read();
    let version = &u.release.version;
    // it could not be installed: the package of the release may do
    if stored.failed.as_ref() == Some(version) {
        package.small = None;
    }
    if stored.back.as_ref() != Some(version) {
        Stored::edit(|s| {
            s.latest = Some(u.release.clone());
            s.unfinished = Some(Unfinished {
                version: version.clone(),
                exe: exe(),
                automatic: u.automatic,
            });
        });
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
    let waits = |s: &Stored| s.ready.as_ref().is_some_and(|r| r.exe == exe);
    if !waits(&Stored::read()) {
        return Ok(());
    }
    // it can have been withdrawn since it was downloaded
    let trust = ask_trust(&super::proxy(), ASK_AT_THE_END);
    let stored = Stored::read();
    let Some(ready) = stored.ready.filter(|r| r.exe == exe) else {
        return Ok(());
    };
    if Kind::of(exe) == Err(WINGET) {
        Stored::edit(|s| s.ready = None);
        return Err(crate::said!("{WINGET}. Use: {WINGET_COMMAND}"));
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
    crate::shared::wait_until_gone();
    let r = match sha256_of(&ready.file) {
        _ if trust.withdrawn(&ready.version).is_some() => {
            Err(trust.withdrawn(&ready.version).unwrap_or_default())
        }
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
    let Some(release) = fetch_automatic(&proxy, exe)? else {
        return Ok(());
    };
    let stored = Stored::read();
    let version = Some(release.version.clone());
    if !newer(&release.version, CURRENT) || [&stored.skipped, &stored.failed].contains(&&version) {
        return Ok(());
    }
    let kind = kind_of(&release, exe)?;
    let package = release.package(kind).ok_or("no package")?;
    // a NotepadEX that starts meanwhile leaves the download alone
    Stored::edit(|s| s.latest = Some(release.clone()));
    let got = download(package, &dir(), exe, &proxy, &Download::default(), || {})?;
    let ready = ready(&release, kind, got, exe.to_path_buf(), true);
    Stored::edit(|s| {
        s.ready = ready;
        s.unfinished = None;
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
            trusted(r, &proxy, &exe(), &ask_trust(&proxy, ASK))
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
            unsure: false,
        },
        stage: Stage::Failed(e),
        automatic: false,
    });
    s.open = true;
}
