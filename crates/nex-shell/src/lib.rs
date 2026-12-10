//! "Edit with NotepadEX" in the Windows 11 Explorer context menu.
//!
//! Notepad++ puts "Edit with Notepad++" on the right-click menu of every
//! file (its NppShell extension). Windows 11 shows only packaged
//! `IExplorerCommand` handlers in its new, short menu; plain registry verbs
//! go under "Show more options". So, like NppShell, this crate is a small
//! COM server, `notepadex_shell.dll`, that the installer places beside
//! `notepadex.exe` and registers through a sparse package
//! (`installer/shell/AppxManifest.xml`). Explorer loads it in a surrogate
//! process (dllhost.exe), never in itself.
//!
//! The classic menu entry (Windows 10, and "Show more options" on Windows 11)
//! is a plain registry verb the installer writes; it needs none of this.
//!
//! The command line and the class id are plain Rust, so they are tested on
//! every platform; the COM server itself exists only on Windows.

/// The class id of the command, also in `installer/shell/AppxManifest.xml`.
pub const CLSID: &str = "A3BFED4C-3DA3-40BE-9315-A922F7809F00";

/// [`CLSID`] as a number.
pub const CLSID_U128: u128 = 0xA3BFED4C_3DA3_40BE_9315_A922F7809F00;

/// The text of the menu entry, as Notepad++ words its own.
pub const TITLE: &str = "Edit with NotepadEX";

/// The program the command starts: `notepadex.exe` in the folder of this
/// DLL.
pub const PROGRAM: &str = "notepadex.exe";

/// Quotes one argument for a Windows command line, the way
/// `CommandLineToArgvW` (and Rust's `std::env::args`) reads it back.
pub fn quote_arg(arg: &str, out: &mut String) {
    out.push('"');
    let mut backslashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                // Backslashes before a quote are doubled, and the quote is
                // escaped with one more.
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                out.push(c);
                backslashes = 0;
            }
        }
    }
    // Backslashes before the closing quote are doubled.
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
}

/// The command line that opens `files` in NotepadEX: the program, then
/// every file, each quoted. A running NotepadEX takes them over, so one
/// window opens them all in tabs.
pub fn command_line(program: &str, files: &[String]) -> String {
    let mut line = String::new();
    quote_arg(program, &mut line);
    for file in files {
        line.push(' ');
        quote_arg(file, &mut line);
    }
    line
}

#[cfg(windows)]
mod com;

#[cfg(windows)]
pub use com::{DllCanUnloadNow, DllGetClassObject};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_paths_are_quoted() {
        assert_eq!(
            command_line(
                r"C:\Program Files\NotepadEX\notepadex.exe",
                &[r"C:\a b\c.txt".into(), r"D:\x.md".into()]
            ),
            r#""C:\Program Files\NotepadEX\notepadex.exe" "C:\a b\c.txt" "D:\x.md""#
        );
    }

    #[test]
    fn trailing_backslashes_are_doubled() {
        let mut s = String::new();
        quote_arg(r"C:\dir\", &mut s);
        assert_eq!(s, r#""C:\dir\\""#);
    }

    #[test]
    fn quotes_are_escaped() {
        let mut s = String::new();
        quote_arg(r#"a\"b"#, &mut s);
        assert_eq!(s, r#""a\\\"b""#);
    }

    #[test]
    fn clsid_number_matches_the_text() {
        let hex = CLSID.replace('-', "");
        assert_eq!(u128::from_str_radix(&hex, 16).unwrap(), CLSID_U128);
    }

    #[test]
    fn clsid_matches_the_package_manifest() {
        let manifest = include_str!("../../../installer/shell/AppxManifest.xml");
        assert!(manifest.contains(&format!("Clsid=\"{CLSID}\"")));
        assert!(manifest.contains(&format!("Id=\"{CLSID}\"")));
    }
}
