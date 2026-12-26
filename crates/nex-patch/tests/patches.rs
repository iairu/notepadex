//! Patches between made-up versions of files.

use nex_patch::{make, Patch, Sum};
use std::path::PathBuf;

fn pack(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    lzma_rs::xz_compress(&mut &bytes[..], &mut out).map_err(|e| e.to_string())?;
    Ok(out)
}

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nex-patch-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Bytes that do not repeat.
fn noise(len: usize, mut seed: u64) -> Vec<u8> {
    let next = |_| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed as u8
    };
    (0..len).map(next).collect()
}

/// Like a cabinet: a few bytes before each 32 KB.
fn cabinet(files: &[&[u8]]) -> Vec<u8> {
    let mut out = b"MSCF".to_vec();
    for (n, block) in files.concat().chunks(32768).enumerate() {
        out.extend_from_slice(&(n as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15).to_be_bytes());
        out.extend_from_slice(block);
    }
    out
}

/// Two files, both changed, and the patch for them.
struct Update {
    files: Vec<make::File>,
    packages: Vec<(String, Vec<u8>)>,
    patch: Vec<u8>,
}

fn update() -> Update {
    let old = noise(400_000, 1);
    let mut new = old.clone();
    new.splice(100_000..100_010, noise(5_000, 2));
    for i in (200_000..300_000).step_by(101) {
        new[i] = new[i].wrapping_add(3);
    }
    new.drain(350_000..351_000);
    // moved to the front
    let part = new.split_off(360_000);
    new.splice(0..0, part);
    let second = noise(50_000, 3);
    let longer = [&second[..], b"and more"].concat();
    let packages = vec![
        ("a.msi".to_string(), cabinet(&[b"a licence", &new, &longer])),
        ("b.zip".to_string(), [&longer[..], b"PK", &new].concat()),
    ];
    let file = |name: &str, old, new| make::File {
        name: name.into(),
        old,
        new,
    };
    let files = vec![file("one", old, new), file("two", second, longer)];
    let patch = make::patch(&files, &packages, pack).unwrap();
    Update {
        files,
        packages,
        patch,
    }
}

#[test]
fn makes_every_package_from_the_old_files() {
    let u = update();
    let dir = folder("packages");
    for f in &u.files {
        std::fs::write(dir.join(&f.name), &f.old).unwrap();
    }
    assert!(u.patch.len() < 40_000, "{} bytes", u.patch.len());
    let patch = Patch::read(&u.patch[..]).unwrap();
    let to = dir.join("package");
    for (name, content) in &u.packages {
        let sum = patch.apply(name, |f| dir.join(f), &to, || true).unwrap();
        assert!(std::fs::read(&to).unwrap() == *content, "{name}");
        assert_eq!(sum, Sum::of(&content[..]).unwrap());
    }
    let left = || std::fs::read_dir(&dir).unwrap().count();
    assert_eq!(left(), 3, "what was needed in between is gone");

    std::fs::remove_file(&to).unwrap();
    assert!(patch.apply("c", |f| dir.join(f), &to, || true).is_err());
    let e = patch.apply("a.msi", |f| dir.join(f), &to, || false);
    assert_eq!(e.unwrap_err(), "cancelled");
    let mut other = u.files[0].old.clone();
    other[7] ^= 1;
    std::fs::write(dir.join("one"), other).unwrap();
    let e = patch.apply("a.msi", |f| dir.join(f), &to, || true);
    assert!(e.unwrap_err().contains("one is not"));
    assert_eq!(left(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The updater checks the SHA-256 first. Without that it is still an error.
#[test]
fn a_damaged_patch_is_an_error() {
    let u = update();
    let dir = folder("damaged");
    for f in &u.files {
        std::fs::write(dir.join(&f.name), &f.old).unwrap();
    }
    let to = dir.join("package");
    for len in [0, 7, 8, 20, 500, u.patch.len() - 1] {
        assert!(Patch::read(&u.patch[..len]).is_err(), "{len}");
    }
    let mut head = Patch::read(&u.patch[..]).unwrap().head;
    head.files[0].new.sha256 = "00".into();
    for at in (8..u.patch.len()).step_by(u.patch.len() / 60) {
        let mut damaged = u.patch.clone();
        damaged[at] ^= 0x10;
        if let Ok(p) = Patch::read(&damaged[..]) {
            let made = p.apply("a.msi", |f| dir.join(f), &to, || true);
            assert!(made.is_err() || std::fs::read(&to).unwrap() == u.packages[0].1);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// This program, as if a new version of it had more in the middle.
#[test]
fn patches_a_program() {
    let path = std::env::current_exe().unwrap();
    let old = std::fs::read(&path).unwrap();
    let mut new = old.clone();
    let middle = (old.len() / 2) & !15;
    new.splice(middle..middle, noise(4096, 9));
    let package = new.clone();
    let files = [make::File {
        name: "program".into(),
        old,
        new,
    }];
    let packages = [("p".to_string(), package)];
    let patch = make::patch(&files, &packages, pack).unwrap();
    let dir = folder("program");
    let patch = Patch::read(&patch[..]).unwrap();
    let to = dir.join("p");
    let sum = patch.apply("p", |_| path.clone(), &to, || true).unwrap();
    assert_eq!(sum, Sum::of(&packages[0].1[..]).unwrap());
    let _ = std::fs::remove_dir_all(&dir);
}
