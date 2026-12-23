//! Diagrams converted from the command line, with UMLet's switches:
//! `-action=convert -format=pdf -filename="*.uxf" [-output=name]`.
//! `convert` leaves files that are there alone, `convertoverwrite` does
//! not. No window opens.

use super::export::{bytes, Format};
use std::path::{Path, PathBuf};

/// Converts when `args` ask for it: the exit code then.
pub fn run(args: &[std::ffi::OsString]) -> Option<i32> {
    let args: Vec<String> = args
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let value = |name: &str| {
        args.iter()
            .find_map(|a| a.strip_prefix(name)?.strip_prefix('='))
            .map(|v| v.trim_matches('"').to_string())
    };
    let overwrite = match value("-action")?.as_str() {
        "convert" => false,
        "convertoverwrite" => true,
        _ => return None,
    };
    let (Some(format), Some(input)) = (value("-format"), value("-filename")) else {
        eprintln!("-action=convert needs -format=svg|pdf|png|jpg|gif|bmp|eps and -filename=file");
        return Some(2);
    };
    let Some(format) = Format::of(&format) else {
        eprintln!("unknown format {format}: svg, pdf, png, jpg, gif, bmp or eps");
        return Some(2);
    };
    let files = crate::cmdline::expand(vec![PathBuf::from(input)], false);
    if files.is_empty() {
        eprintln!("no file matches");
        return Some(1);
    }
    let output = value("-output").map(PathBuf::from);
    let mut failed = false;
    for f in &files {
        let to = target(f, output.as_deref(), files.len() > 1, format);
        match convert(f, &to, format, overwrite) {
            Ok(()) => println!("{} -> {}", f.display(), to.display()),
            Err(e) => {
                eprintln!("{}: {e}", f.display());
                failed = true;
            }
        }
    }
    Some(i32::from(failed))
}

/// Where `file` is written: beside itself, as `output` (its extension is
/// added when it has none), or into that folder.
fn target(file: &Path, output: Option<&Path>, many: bool, format: Format) -> PathBuf {
    let ext = format.extension();
    match output {
        None => file.with_extension(ext),
        Some(o) if many || o.is_dir() => o
            .join(file.file_name().unwrap_or_default())
            .with_extension(ext),
        Some(o)
            if o.extension()
                .and_then(|e| Format::of(&e.to_string_lossy()))
                .is_some() =>
        {
            o.to_path_buf()
        }
        Some(o) => PathBuf::from(format!("{}.{ext}", o.display())),
    }
}

fn convert(from: &Path, to: &Path, format: Format, overwrite: bool) -> Result<(), String> {
    if !overwrite && to.exists() {
        return Err(format!("{} is there already", to.display()));
    }
    let source = std::fs::read(from).map_err(|e| e.to_string())?;
    let d = nex_umlet::file::parse(&String::from_utf8_lossy(&source))?;
    let bytes = bytes(&d, format)?;
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    nex_core::safe_write::write(to, bytes).map_err(|e| format!("{}: {e}", to.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_as_umlet_does() {
        let dir = std::env::temp_dir().join(format!("nex-umlet-cli-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let d = nex_umlet::palettes::PALETTES[1].diagram();
        for n in ["a", "b"] {
            std::fs::write(dir.join(format!("{n}.uxf")), d.to_xml()).unwrap();
        }
        let go = |args: &[String]| run(&args.iter().map(Into::into).collect::<Vec<_>>());
        let file = |n: &str| format!("-filename={}", dir.join(n).display());
        let svg = "-format=svg".to_string();
        assert_eq!(go(&["a.uxf".into()]), None, "not a conversion");
        assert_eq!(go(&["-action=convert".into(), svg.clone()]), Some(2));
        let one = ["-action=convert".into(), svg.clone(), file("a.uxf")];
        assert_eq!(go(&one), Some(0));
        assert!(dir.join("a.svg").exists() && !dir.join("b.svg").exists());
        assert_eq!(go(&one), Some(1), "it is there already");
        assert_eq!(
            go(&["-action=convertoverwrite".into(), svg, file("*.uxf")]),
            Some(0)
        );
        assert!(dir.join("b.svg").exists());
        let out = format!("-output={}", dir.join("sub/x").display());
        assert_eq!(
            go(&[
                "-action=convert".into(),
                "-format=pdf".into(),
                file("a.uxf"),
                out
            ]),
            Some(0)
        );
        assert!(dir.join("sub/x.pdf").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
