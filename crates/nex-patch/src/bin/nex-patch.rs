//! Makes the small updates of a release (`.github/scripts/small-updates.sh`):
//!
//! ```text
//! nex-patch make <patch> [old|new|package <name> <file>]...
//! nex-patch apply <patch> <package name> <folder of the installed files> <to>
//! nex-patch list <patch>...
//! ```
//!
//! `make` tries the patch before it is done. `list` writes the
//! [`nex_patch::List`] of the patches.

use nex_patch::{make, Entry, List, Named, Patch, Sum};
use std::path::Path;

fn read(path: &str) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("{path}: {e}"))
}

fn make(patch: &str, rest: &[&str]) -> Result<(), String> {
    let (mut old, mut new, mut packages) = (Vec::new(), Vec::new(), Vec::new());
    for three in rest.chunks(3) {
        let [what, name, file] = three else {
            return Err("make takes a name and a file for each".into());
        };
        let list = match *what {
            "old" => &mut old,
            "new" => &mut new,
            "package" => &mut packages,
            _ => return Err(format!("what is {what}?")),
        };
        list.push((name.to_string(), read(file)?, file.to_string()));
    }
    let mut files = Vec::new();
    for (name, new, _) in new {
        let at = old.iter().position(|o| o.0 == name);
        let (name, old, _) = old.swap_remove(at.ok_or(format!("no old {name}"))?);
        files.push(make::File { name, old, new });
    }
    let sums: Vec<Sum> = packages.iter().map(|p| make::sum(&p.1)).collect();
    let packages: Vec<_> = packages.into_iter().map(|p| (p.0, p.1)).collect();
    let made = make::patch(&files, &packages, make::xz)?;
    std::fs::write(patch, &made).map_err(|e| format!("{patch}: {e}"))?;
    drop(files);

    let read = Patch::read(&made[..])?;
    let installed = |name: &str| {
        let three = rest.chunks(3).find(|t| t[0] == "old" && t[1] == name);
        three.map_or(name, |t| t[2]).into()
    };
    let to = format!("{patch}.try");
    for ((name, _), sum) in packages.iter().zip(sums) {
        if read.apply(name, installed, Path::new(&to), || true)? != sum {
            return Err(format!("{patch} makes another {name}"));
        }
        std::fs::remove_file(&to).map_err(|e| e.to_string())?;
    }
    println!("{patch}: {} bytes", made.len());
    Ok(())
}

fn list(patches: &[&str]) -> Result<(), String> {
    let mut list = List::default();
    for path in patches {
        let bytes = read(path)?;
        let head = Patch::read(&bytes[..])?.head;
        let name = Path::new(path).file_name().unwrap_or_default();
        let installed = head.files.into_iter().map(|f| (f.name, f.old));
        let packages = head.packages.into_iter().map(|p| (p.name, p.sum));
        list.patches.push(Entry {
            file: name.to_string_lossy().into_owned(),
            sum: make::sum(&bytes),
            installed: installed.map(|(name, sum)| Named { name, sum }).collect(),
            packages: packages.map(|(name, sum)| Named { name, sum }).collect(),
        });
    }
    let text = serde_json::to_string_pretty(&list).map_err(|e| e.to_string())?;
    println!("{text}");
    Ok(())
}

fn run(args: &[&str]) -> Result<(), String> {
    match args {
        ["make", patch, rest @ ..] => make(patch, rest),
        ["list", patches @ ..] => list(patches),
        ["apply", patch, name, folder, to] => {
            let patch = Patch::read(&read(patch)?[..])?;
            let installed = |file: &str| Path::new(folder).join(file);
            patch.apply(name, installed, Path::new(to), || true)?;
            println!("made {to}");
            Ok(())
        }
        _ => Err("nex-patch make|apply|list ... (see src/bin/nex-patch.rs)".into()),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    if let Err(e) = run(&args) {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}
