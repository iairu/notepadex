//! Part of making the packages: gives a finished NotepadEX the names and
//! lines of its functions, so that its reports of freezes can say where it
//! hung (`nex_profile::names`).
//!
//! ```text
//! nex-names <program>              puts them behind the program
//! nex-names <program> <stripped>   behind another copy of it
//! nex-names <program> --file <to>  into a file of their own (macOS)
//! ```

use std::path::{Path, PathBuf};

fn run() -> Result<String, String> {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let (program, to, own_file) = match &args[..] {
        [program] => (program, program, false),
        [program, to] => (program, to, false),
        [program, how, to] if how == Path::new("--file") => (program, to, true),
        _ => return Err("usage: nex-names <program> [<stripped> | --file <to>]".into()),
    };
    let names = nex_profile::names::make(program)?;
    let size = names.to_bytes().len();
    if own_file {
        std::fs::write(to, names.to_bytes()).map_err(|e| e.to_string())?;
    } else {
        nex_profile::names::attach(to, &names).map_err(|e| e.to_string())?;
    }
    Ok(format!("{}: {} KB of names", to.display(), size / 1024))
}

fn main() {
    match run() {
        Ok(done) => println!("{done}"),
        Err(e) => {
            eprintln!("nex-names: {e}");
            std::process::exit(1);
        }
    }
}
