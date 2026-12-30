use super::desktop::*;
use super::install::{self, Kind};
use super::signature;
use super::small::{self, Small};
use nex_patch::{make, Entry, List, Named};
use sha2::Digest as _;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;

fn put(kind: Kind, package: &Path, exe: &Path) -> Result<(), String> {
    install::install(kind, package, exe, Path::new("log"), false)
}

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nex-update-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Answers every request with `body`, on this computer.
fn serve(body: Vec<u8>) -> String {
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/package", server.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in server.incoming() {
            let Ok(mut s) = stream else { return };
            let _ = s.read(&mut [0; 4096]);
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = s.write_all(head.as_bytes());
            let _ = s.write_all(&body);
        }
    });
    url
}

fn package(name: &str, body: &[u8]) -> Package {
    let sha256 = sha2::Sha256::digest(body)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Package {
        name: name.into(),
        url: serve(body.to_vec()),
        size: body.len() as u64,
        sha256,
        signed: false,
        small: None,
    }
}

#[test]
fn compares_versions() {
    assert!(newer("v0.2.0", "0.1.9"));
    assert!(newer("v1.0", "0.9.9"));
    assert!(newer("0.6.10", "0.6.9"));
    assert!(newer("0.6.16", "0.6.16-dev") && newer("0.6.16-dev", "0.6.15"));
    assert!(!newer("0.6.16-dev", "0.6.16") && !newer("0.6.15", "0.6.16-dev"));
    assert!(!newer("v0.1.0", "0.1.0"));
    assert!(!newer("0.0.9", "0.1.0"));
}

#[test]
fn takes_the_answer_of_the_install_wizard() {
    // 0: disabled, 1: on startup, 2: on exit
    assert_eq!([0, 1, 2].map(|m| answered(m, false)), [0, 0, 0]);
    assert_eq!([0, 1, 2].map(|m| answered(m, true)), [1, 1, 2]);
}

#[test]
fn reads_a_release() {
    let asset = |name: &str, url: &str, digest: serde_json::Value| serde_json::json!({"name": name, "browser_download_url": url, "size": 7, "digest": digest});
    let at = "https://github.com/iairu/notepadex/releases/download/v9.1.0/x";
    let hash = serde_json::json!("sha256:ABCD");
    let body = serde_json::json!({
        "tag_name": "v9.1.0",
        "html_url": "https://github.com/iairu/notepadex/releases/tag/v9.1.0",
        "assets": [
            asset("NotepadEX-9.1.0-windows-x64.msi", at, hash.clone()),
            asset("NotepadEX-9.1.0-windows-x64.msi.sha256", at, hash.clone()),
            asset("NotepadEX-9.1.0-windows-x64.zip", "https://example.com/x", hash),
            asset("NotepadEX-9.1.0-linux-x64.AppImage", at, serde_json::json!("sha256:11")),
            asset("NotepadEX-9.1.0-linux-x64.AppImage.sha256", at, serde_json::json!("sha256:22")),
            asset("NotepadEX-9.1.0-linux-x64.tar.gz", at, serde_json::Value::Null),
            asset("notepadex_9.1.0_amd64.deb", at, serde_json::json!("sha256:33")),
        ],
    });
    let r = Release::parse(&body).unwrap();
    assert_eq!(r.version, "9.1.0");
    assert_eq!(r.package(Kind::Msi).unwrap().sha256, "abcd");
    // each copy on Linux gets its own package, not another one's
    assert_eq!(r.package(Kind::AppImage).unwrap().sha256, "11");
    assert_eq!(r.package(Kind::Deb).unwrap().sha256, "33");
    // from somewhere else, without a checksum, not there
    assert_eq!(r.package(Kind::WindowsZip), None);
    assert_eq!(r.package(Kind::LinuxTar), None);
    assert_eq!(r.package(Kind::MacApp), None);
    assert!(Release::parse(&serde_json::json!({"message": "Not Found"})).is_err());
    assert!(Release::parse(&serde_json::json!({"tag_name": "v1/../x"})).is_err());
}

/// A key made for this test, a checksum file and its signature.
const KEY: &str = "RWSVgdI5tjVrOYOhDqSNOsDR/5trF1og/cZA1QZ+ZisPsxSUNQQZ6q+g";
const SUMS: &str = "e0ce1a7f3f76d7bfda0ffdae6e0226aa63b3009c4c4a770c321876aecad0a6c1 *NotepadEX-9.1.0-windows-x64.msi\n";
const SIGNATURE: &str = "untrusted comment: signature from minisign secret key\n\
RUSVgdI5tjVrOVjoiDcfSvW9hTo9Bdr98VphdrfYJu2Elj8SU7DqQhLdp6PFUQrQElrfWp9DZkCXkvAY3GdXiqhEe6gPLMpt7Qc=\n\
trusted comment: timestamp\n\
Qaa1jIcJq389Wcil8AdAkhnehuJ35ZtD+kpnkwmx3tiC5hkW4TYIE4QrS7ODFq38Gk5epxAuVfwcHWY+mnUgDg==\n";
const SIGNED: &str = "e0ce1a7f3f76d7bfda0ffdae6e0226aa63b3009c4c4a770c321876aecad0a6c1";

#[test]
fn checks_signatures() {
    const NAME: &str = "NotepadEX-9.1.0-windows-x64.msi";
    let check = |key: &str, name: &str, sums: &str| {
        signature::checked(&[key.to_string()], name, sums, SIGNATURE)
    };
    assert_eq!(check(KEY, NAME, SUMS).unwrap(), SIGNED);
    let other = "RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3";
    assert!(check(other, NAME, SUMS).is_err());
    assert!(check("nonsense", NAME, SUMS).is_err());
    assert!(check(KEY, NAME, &SUMS.replace("e0ce", "00ce")).is_err());
    // an old package as a new version
    let newer = "NotepadEX-9.2.0-windows-x64.msi";
    assert!(check(KEY, newer, SUMS).is_err());
    assert!(signature::checked(&[KEY.to_string()], NAME, SUMS, "").is_err());
}

#[test]
fn offers_only_what_is_signed() {
    let release = |names: &[&str]| Release {
        unsure: false,
        version: "9.1.0".into(),
        page: String::new(),
        packages: names
            .iter()
            .map(|n| Package {
                name: n.to_string(),
                url: n.to_string(),
                size: 3,
                sha256: "github's".into(),
                signed: false,
                small: None,
            })
            .collect(),
    };
    const MSI: &str = "NotepadEX-9.1.0-windows-x64.msi";
    let get = |url: &str| {
        Ok(if url.ends_with(signature::ENDING) {
            SIGNATURE
        } else {
            SUMS
        }
        .to_string())
    };
    let check = |name: &str, sums: &str, signature: &str| {
        signature::checked(&[KEY.to_string()], name, sums, signature)
    };
    let sums = format!("{MSI}.sha256");
    let signature = format!("{sums}.minisig");
    let deb = "notepadex_9.1.0_amd64.deb";

    let mut r = release(&[deb, MSI, &sums, &signature]);
    r.check_signature(Some(Kind::Msi), get, check).unwrap();
    let p = r.package(Kind::Msi).unwrap();
    assert!(p.signed);
    assert_eq!(p.sha256, SIGNED);
    // the release is genuine, but there is nothing for this copy yet
    let mut r = release(&[deb, MSI, &sums, &signature]);
    r.check_signature(Some(Kind::Deb), get, check).unwrap();
    assert_eq!(r.package(Kind::Deb), None);

    let mut r = release(&[MSI, &sums]);
    let e = r.check_signature(Some(Kind::Msi), get, check).unwrap_err();
    assert!(e.contains("not signed"), "{e}");
    // the same signature beside another file
    let mut r = release(&[
        deb,
        &format!("{deb}.sha256"),
        &format!("{deb}.sha256.minisig"),
    ]);
    assert!(r.check_signature(Some(Kind::Deb), get, check).is_err());
    assert!(r.packages.is_empty());
}

#[test]
fn downloads_and_checks() {
    let dir = folder("download");
    let body = vec![7u8; 300_000];
    let good = package("p.zip", &body);
    let d = Download::default();
    let got = download(&good, &dir, Path::new(""), "", &d, || {}).unwrap();
    assert_eq!(std::fs::read(&got.file).unwrap(), body);
    assert_eq!(got.sha256, good.sha256);
    assert_eq!(d.have.load(Relaxed), 300_000);
    // it is there: nothing is downloaded
    let d = Download::default();
    assert_eq!(
        download(&good, &dir, Path::new(""), "", &d, || {}).unwrap(),
        got
    );
    assert_eq!(d.have.load(Relaxed), 0);

    let left = || std::fs::read_dir(&dir).unwrap().count();
    let mut damaged = good.clone();
    damaged.name = "other.zip".into();
    damaged.sha256 = "00".into();
    let e = download(
        &damaged,
        &dir,
        Path::new(""),
        "",
        &Download::default(),
        || {},
    )
    .unwrap_err();
    assert!(e.contains("damaged"), "{e}");
    let mut longer = damaged.clone();
    longer.size = 10;
    assert!(download(
        &longer,
        &dir,
        Path::new(""),
        "",
        &Download::default(),
        || {}
    )
    .is_err());
    let d = Download::default();
    d.cancel.store(true, Relaxed);
    assert_eq!(
        download(&damaged, &dir, Path::new(""), "", &d, || {}).unwrap_err(),
        "cancelled"
    );
    assert_eq!(left(), 1, "nothing is left of what failed");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Answers one request after the other as `answers` say: whether the server
/// knows ranges, and how many bytes it sends before it hangs up. Gives back
/// where each request wanted to begin.
fn hangs_up(
    body: Vec<u8>,
    answers: Vec<(bool, usize)>,
) -> (String, std::thread::JoinHandle<Vec<usize>>) {
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/package", server.local_addr().unwrap());
    let thread = std::thread::spawn(move || {
        let mut asked = Vec::new();
        for (ranges, most) in answers {
            let (mut s, _) = server.accept().unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                let mut byte = [0];
                s.read_exact(&mut byte).unwrap();
                request.push(byte[0]);
            }
            let request = String::from_utf8(request).unwrap();
            let from = request
                .lines()
                .find_map(|l| l.strip_prefix("Range: bytes="));
            let from = from.map_or(0, |r| r.trim_end_matches('-').parse().unwrap());
            asked.push(from);
            let start = if ranges { from } else { 0 };
            let status = match start {
                0 => "200 OK".to_string(),
                _ => format!(
                    "206 Partial Content\r\nContent-Range: bytes {start}-{}/{}",
                    body.len() - 1,
                    body.len()
                ),
            };
            let rest = &body[start..];
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                rest.len()
            );
            s.write_all(head.as_bytes()).unwrap();
            s.write_all(&rest[..most.min(rest.len())]).unwrap();
        }
        asked
    });
    (url, thread)
}

fn counting(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i / 7 % 251) as u8).collect()
}

fn get(p: &Package, dir: &Path) -> Result<Got, String> {
    download(p, dir, Path::new(""), "", &Download::default(), || {})
}

#[test]
fn goes_on_where_a_download_was_cut_off() {
    let dir = folder("cut-off");
    let body = counting(300_000);
    let all = usize::MAX;
    let mut p = package("p.zip", &body);
    let part = dir.join(part_name(&p.name, &p.sha256));
    let has = || std::fs::metadata(&part).unwrap().len();

    let (url, server) = hangs_up(
        body.clone(),
        vec![(true, 100_000), (true, 50_000), (true, all)],
    );
    p.url = url;
    let e = get(&p, &dir).unwrap_err();
    assert!(e.contains("goes on from there"), "{e}");
    assert_eq!(has(), 100_000);
    assert!(get(&p, &dir).is_err());
    assert_eq!(has(), 150_000);
    let got = get(&p, &dir).unwrap();
    assert_eq!(std::fs::read(&got.file).unwrap(), body);
    assert_eq!(server.join().unwrap(), [0, 100_000, 150_000]);
    assert!(!part.exists());

    // all of it was there, only not renamed yet: nothing is asked for
    std::fs::rename(&got.file, &part).unwrap();
    p.url = "http://127.0.0.1:1/".into();
    assert_eq!(get(&p, &dir).unwrap(), got);

    // without an answer, what is there is kept
    std::fs::remove_file(&got.file).unwrap();
    std::fs::write(&part, &body[..1000]).unwrap();
    assert!(get(&p, &dir).is_err());
    assert_eq!(has(), 1000);

    // a server that does not know ranges sends everything again
    let (url, server) = hangs_up(body.clone(), vec![(false, all)]);
    p.url = url;
    let got = get(&p, &dir).unwrap();
    assert_eq!(std::fs::read(&got.file).unwrap(), body);
    assert_eq!(server.join().unwrap(), [1000]);
    std::fs::remove_file(&got.file).unwrap();

    // zeros after a power cut: from the start, without a word
    std::fs::write(&part, [0; 1000]).unwrap();
    let (url, server) = hangs_up(body.clone(), vec![(true, all), (true, all)]);
    p.url = url;
    let got = get(&p, &dir).unwrap();
    assert_eq!(std::fs::read(&got.file).unwrap(), body);
    assert_eq!(server.join().unwrap(), [1000, 0]);
    std::fs::remove_file(&got.file).unwrap();

    // another window is at it: its file is left alone
    std::fs::write(&part, b"theirs").unwrap();
    let theirs = std::fs::File::open(&part).unwrap();
    theirs.try_lock().unwrap();
    let (url, server) = hangs_up(body.clone(), vec![(true, all)]);
    p.url = url;
    assert!(get(&p, &dir).is_ok());
    assert_eq!(server.join().unwrap(), [0]);
    drop(theirs);
    assert_eq!(std::fs::read(&part).unwrap(), b"theirs");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn goes_on_with_a_small_update() {
    let r = small_release("small-cut-off");
    let mut small = r.find(Kind::WindowsZip).unwrap();
    let mut patch = Vec::new();
    let agent = ureq::AgentBuilder::new().try_proxy_from_env(false).build();
    let answer = agent.get(&small.url).call().unwrap();
    answer.into_reader().read_to_end(&mut patch).unwrap();
    let (url, server) = hangs_up(patch, vec![(true, 10), (true, usize::MAX)]);
    small.url = url;
    // the whole package is not downloaded instead
    let e = r.download(small.clone(), &Download::default()).unwrap_err();
    assert!(e.contains("goes on from there"), "{e}");
    let got = r.download(small, &Download::default()).unwrap();
    assert_eq!(std::fs::read(&got.file).unwrap(), r.made);
    assert_eq!(server.join().unwrap(), [0, 10]);
    r.done(2);
}

#[test]
fn keeps_only_parts_that_can_go_on() {
    let mut p = package("p.zip", b"x");
    let whole = part_name("p.zip", &p.sha256);
    p.small = Some(Small {
        url: String::new(),
        size: 1,
        sha256: "abc".into(),
        makes: String::new(),
    });
    let mut s = Stored {
        latest: Some(Release {
            unsure: false,
            version: "99.0.0".into(),
            page: String::new(),
            packages: vec![p],
        }),
        ..Stored::default()
    };
    assert!(s.goes_on(&whole) && s.goes_on("p.zip.abc.part"));
    assert!(!s.goes_on("p.zip.abcd.part") && !s.goes_on("p.zip"));
    s.skipped = Some("99.0.0".into());
    assert!(!s.goes_on(&whole));
    // the user asked for it after all
    s.unfinished = Some(Unfinished {
        version: "99.0.0".into(),
        exe: PathBuf::new(),
        automatic: false,
    });
    assert!(s.goes_on(&whole));
    s.latest.as_mut().unwrap().version = "0.0.1".into();
    assert!(!s.goes_on(&whole));
}

#[test]
fn installs_once_more_after_an_interruption() {
    let dir = folder("interrupted");
    let (exe, file) = (dir.join("notepadex"), dir.join("p.zip"));
    std::fs::write(&file, "package").unwrap();
    let stored = Stored {
        ready: Some(Ready {
            version: "99.0.0".into(),
            kind: Kind::WindowsZip,
            file: file.clone(),
            sha256: String::new(),
            signed: true,
            exe: exe.clone(),
            automatic: true,
        }),
        ..Stored::default()
    };
    let mut s = stored.clone();
    assert!(s.install_again("99.0.0", &exe));
    assert!(!s.install_again("99.0.0", &exe), "only once");
    assert!(!stored.clone().install_again("99.0.0", Path::new("other")));
    let mut failed = stored.clone();
    failed.error = Some("no".into());
    assert!(!failed.install_again("99.0.0", &exe));
    std::fs::remove_file(&file).unwrap();
    assert!(!stored.clone().install_again("99.0.0", &exe));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn never_says_that_100_percent_are_there() {
    assert_eq!([0.0, 0.5, 0.996, 1.0].map(percent), [0, 50, 99, 99]);
}

/// A program of the old version and of the new one, and the release with the
/// patch between them.
struct SmallRelease {
    dir: PathBuf,
    exe: PathBuf,
    release: Release,
    /// The package as it is made from the patch.
    made: Vec<u8>,
}

const ZIP: &str = "NotepadEX-9.1.0-windows-x64.zip";

fn small_release(name: &str) -> SmallRelease {
    let dir = folder(name);
    let exe = dir.join("my notepad.exe");
    let old: Vec<u8> = (0..90_000u32)
        .flat_map(|n| n.wrapping_mul(0x9e37_79b9).to_le_bytes())
        .collect();
    let mut new = old.clone();
    new.splice(7_000..7_100, *b"something new");
    std::fs::write(&exe, &old).unwrap();
    let made = [b"before", &new[..], b"after"].concat();
    let file = make::File {
        name: "notepadex.exe".into(),
        old: old.clone(),
        new,
    };
    let pack = |b: &[u8]| {
        let mut out = Vec::new();
        lzma_rs::xz_compress(&mut &b[..], &mut out).map_err(|e| e.to_string())?;
        Ok(out)
    };
    let patch = make::patch(&[file], &[(ZIP.into(), made.clone())], pack).unwrap();
    let named = |name: &str, bytes: &[u8]| Named {
        name: name.into(),
        sum: make::sum(bytes),
    };
    let list = List {
        patches: vec![Entry {
            file: "p.patch".into(),
            sum: make::sum(&patch),
            installed: vec![named("notepadex.exe", &old)],
            packages: vec![named(ZIP, &made)],
        }],
    };
    let list = serde_json::to_vec(&list).unwrap();
    let name = small::list_name(Kind::WindowsZip, "9.1.0").unwrap();
    let sums = format!("{} *{name}\n", make::sum(&list).sha256);
    let release = Release {
        unsure: false,
        version: "9.1.0".into(),
        page: String::new(),
        packages: vec![
            package(ZIP, b"the whole package"),
            package("p.patch", &patch),
            package(&name, &list),
            package(&format!("{name}.sha256"), sums.as_bytes()),
            package(&format!("{name}.sha256.minisig"), b"good"),
        ],
    };
    SmallRelease {
        dir,
        exe,
        release,
        made,
    }
}

impl SmallRelease {
    fn find(&self, kind: Kind) -> Option<Small> {
        let get = |url: &str| text_of("", url, small::LONGEST_LIST);
        let checked = |name: &str, sums: &str, signature: &str| {
            let good = signature == "good" && sums.ends_with(&format!("*{name}\n"));
            good.then(|| sums[..64].to_string()).ok_or("bad".into())
        };
        small::find(&self.release, kind, &self.exe, get, checked)
    }

    /// Puts something else in the place of a file of the release.
    fn replace(&mut self, ending: &str, body: &[u8]) {
        let p = &mut self.release.packages;
        let p = p.iter_mut().find(|p| p.name.ends_with(ending)).unwrap();
        *p = package(&p.name, body);
    }

    fn download(&self, small: Small, d: &Download) -> Result<Got, String> {
        let package = Package {
            small: Some(small),
            ..self.release.packages[0].clone()
        };
        download(&package, &self.dir, &self.exe, "", d, || {})
    }

    /// Only the program and the package are left.
    fn done(self, files: usize) {
        assert_eq!(std::fs::read_dir(&self.dir).unwrap().count(), files);
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn downloads_only_what_changed() {
    let r = small_release("small");
    let small = r.find(Kind::WindowsZip).unwrap();
    let d = Download::default();
    let got = r.download(small.clone(), &d).unwrap();
    assert_eq!(std::fs::read(&got.file).unwrap(), r.made);
    assert_eq!(got.sha256, make::sum(&r.made).sha256);
    assert_eq!(d.have.load(Relaxed), small.size);
    // it is there
    let d = Download::default();
    assert_eq!(r.download(small.clone(), &d).unwrap(), got);
    assert_eq!(d.have.load(Relaxed), 0);
    // the list says nothing about the installer
    assert_eq!(r.find(Kind::Msi), None);
    assert_eq!(r.find(Kind::AppImage), None);
    r.done(2);
}

#[test]
fn trusts_only_a_signed_list_of_small_updates() {
    let mut r = small_release("small-signed");
    r.replace(".minisig", b"bad");
    assert_eq!(r.find(Kind::WindowsZip), None);
    r.replace(".minisig", b"good");
    assert!(r.find(Kind::WindowsZip).is_some());
    // another list than the signed one
    r.replace(".patches.json", br#"{"patches": []}"#);
    assert_eq!(r.find(Kind::WindowsZip), None);
    r.done(1);
}

#[test]
fn downloads_the_whole_package_when_the_small_one_fails() {
    let whole = |r: &SmallRelease, small: Small| {
        let d = Download::default();
        let got = r.download(small, &d).unwrap();
        assert_eq!(std::fs::read(&got.file).unwrap(), b"the whole package");
        assert_eq!(got.sha256, r.release.packages[0].sha256);
        assert_eq!(d.have.load(Relaxed), 17);
        std::fs::remove_file(got.file).unwrap();
    };
    let r = small_release("small-fails");
    let small = r.find(Kind::WindowsZip).unwrap();
    // not the patch of the list
    let other = package("p.patch", b"another patch").url;
    whole(
        &r,
        Small {
            url: other,
            ..small.clone()
        },
    );
    // it makes something else than the list says
    whole(
        &r,
        Small {
            makes: "00".into(),
            ..small.clone()
        },
    );
    // the program was changed since
    std::fs::write(&r.exe, "changed").unwrap();
    whole(&r, small.clone());
    assert_eq!(r.find(Kind::WindowsZip), None);
    let d = Download::default();
    d.cancel.store(true, Relaxed);
    assert_eq!(r.download(small, &d).unwrap_err(), "cancelled");
    r.done(1);
}

#[test]
fn replaces_the_portable_windows_package() {
    let dir = folder("zip");
    let exe = dir.join("my notepad.exe");
    std::fs::write(&exe, "old").unwrap();
    std::fs::write(dir.join("LICENSE"), "old").unwrap();
    std::fs::write(dir.join("mine.txt"), "mine").unwrap();
    let make = |files: &[(&str, &str)]| {
        let path = dir.join("package");
        let mut z = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        for (name, text) in files {
            z.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            z.write_all(text.as_bytes()).unwrap();
        }
        z.finish().unwrap();
        path
    };
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
    let bad = make(&[("N/LICENSE", "new")]);
    assert!(put(Kind::WindowsZip, &bad, &exe).is_err());
    assert_eq!(read("LICENSE"), "old");

    let good = make(&[
        ("N/notepadex.exe", "new"),
        ("N/LICENSE", "new"),
        ("N/bin/notepadex.cmd", "new"),
    ]);
    put(Kind::WindowsZip, &good, &exe).unwrap();
    for f in ["my notepad.exe", "LICENSE", "bin/notepadex.cmd"] {
        assert_eq!(read(f), "new", "{f}");
    }
    assert_eq!(read("mine.txt"), "mine");
    assert!(!dir.join("notepadex.exe").exists());
    install::clean_up(&exe);
    let left: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.contains("nex-"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn replaces_the_linux_program() {
    let dir = folder("tar");
    let exe = dir.join("notepadex");
    std::fs::write(&exe, "old").unwrap();
    let path = dir.join("package");
    let make = |name: &str| {
        let gz = flate2::write::GzEncoder::new(
            std::fs::File::create(&path).unwrap(),
            flate2::Compression::fast(),
        );
        let mut tar = tar::Builder::new(gz);
        let mut head = tar::Header::new_gnu();
        head.set_size(3);
        head.set_mode(0o755);
        head.set_cksum();
        tar.append_data(&mut head, name, &b"new"[..]).unwrap();
        tar.into_inner().unwrap().finish().unwrap();
    };
    make("N/README.md");
    assert!(put(Kind::LinuxTar, &path, &exe).is_err());
    assert_eq!(std::fs::read(&exe).unwrap(), b"old");
    make("N/target/release/notepadex");
    put(Kind::LinuxTar, &path, &exe).unwrap();
    assert_eq!(std::fs::read(&exe).unwrap(), b"new");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(exe.metadata().unwrap().permissions().mode() & 0o777, 0o755);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn replaces_the_appimage() {
    let dir = folder("appimage");
    let exe = dir.join("My NotepadEX.AppImage");
    std::fs::write(&exe, "old").unwrap();
    let path = dir.join("package");
    assert!(put(Kind::AppImage, &path, &exe).is_err());
    assert_eq!(std::fs::read(&exe).unwrap(), b"old");
    std::fs::write(&path, "new").unwrap();
    put(Kind::AppImage, &path, &exe).unwrap();
    assert_eq!(std::fs::read(&exe).unwrap(), b"new");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(exe.metadata().unwrap().permissions().mode() & 0o777, 0o755);
    }
    // and back
    assert!(install::has_old_files(&exe));
    install::put_back(&exe).unwrap();
    assert_eq!(std::fs::read(&exe).unwrap(), b"old");
    assert!(!install::has_old_files(&exe));
    assert!(install::put_back(&exe).is_err());
    assert_eq!(std::fs::read(&exe).unwrap(), b"old");
    install::clean_up(&exe);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn remembers() {
    let dir = folder("state");
    let path: &Path = &dir.join("updates/state.json");
    Stored::edit_at(path, |s| s.skipped = Some("9.9.9".into()));
    Stored::edit_at(path, |s| s.error = Some("no".into()));
    let s = Stored::read_at(path);
    assert_eq!(s.skipped.as_deref(), Some("9.9.9"));
    assert_eq!(s.error.as_deref(), Some("no"));
    let _ = std::fs::remove_dir_all(&dir);
}
