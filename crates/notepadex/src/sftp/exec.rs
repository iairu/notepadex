//! The files of a dev container (nex_core::container), read and written
//! with small shell commands in it: few images have an SFTP server. The
//! commands are those of POSIX and what GNU coreutils and BusyBox share.

use super::proto::{Attrs, Entry};
use super::Server;
use nex_core::ssh::{quote, run_bytes};
use std::io;

/// Stands where the SFTP client does.
pub struct Files {
    server: Server,
}

fn failed(text: String) -> io::Error {
    let kind = if text.contains("No such file") || text.contains("nonexistent") {
        io::ErrorKind::NotFound
    } else if text.contains("Permission denied") {
        io::ErrorKind::PermissionDenied
    } else {
        io::ErrorKind::Other
    };
    io::Error::new(kind, text)
}

/// A line of `stat -c '%f %s %Y %n'`: mode (hexadecimal), size, time, name.
fn parse_line(line: &str) -> Option<Entry> {
    let mut it = line.splitn(4, ' ');
    let mode = u32::from_str_radix(it.next()?, 16).ok()?;
    let size = it.next()?.parse().ok()?;
    let mtime = it.next()?.parse::<i64>().ok()?;
    let name = it.next()?;
    Some(Entry {
        name: name.strip_prefix("./").unwrap_or(name).to_string(),
        attrs: Attrs {
            size: Some(size),
            permissions: Some(mode),
            mtime: Some(mtime.clamp(0, i64::from(u32::MAX)) as u32),
        },
    })
}

impl Files {
    pub fn new(server: &Server) -> Result<Files, String> {
        nex_core::container::info(server)?;
        Ok(Files {
            server: server.clone(),
        })
    }

    fn run(&self, script: &str, input: Option<&[u8]>) -> io::Result<Vec<u8>> {
        run_bytes(&self.server, script, input).map_err(failed)
    }

    /// The absolute path of folder `path`; "." is the home folder.
    pub fn realpath(&mut self, path: &str) -> io::Result<String> {
        let script = if path.is_empty() || path == "." {
            "cd && pwd".to_string()
        } else {
            format!("cd -- {} && pwd", quote(path))
        };
        let out = self.run(&script, None)?;
        Ok(String::from_utf8_lossy(&out)
            .trim_end_matches('\n')
            .to_string())
    }

    pub fn stat(&mut self, path: &str) -> io::Result<Attrs> {
        let out = self.run(
            &format!("stat -L -c '%f %s %Y %n' -- {}", quote(path)),
            None,
        )?;
        parse_line(&String::from_utf8_lossy(&out))
            .map(|e| e.attrs)
            .ok_or_else(|| io::Error::other("stat gave no answer"))
    }

    /// Links are listed as what they lead to; broken ones as links.
    pub fn read_dir(&mut self, path: &str) -> io::Result<Vec<Entry>> {
        let out = self.run(
            &format!(
                "cd -- {} && ls -A . >/dev/null && {{ find . -mindepth 1 -maxdepth 1 -exec stat -L -c '%f %s %Y %n' {{}} + 2>/dev/null; \
                 find -L . -mindepth 1 -maxdepth 1 -type l -exec stat -c '%f %s %Y %n' {{}} + 2>/dev/null; true; }}",
                quote(path)
            ),
            None,
        )?;
        Ok(String::from_utf8_lossy(&out)
            .lines()
            .filter_map(parse_line)
            .collect())
    }

    pub fn read_file(&mut self, path: &str, limit: u64) -> io::Result<Vec<u8>> {
        if self.stat(path)?.size.is_some_and(|s| s > limit) {
            return Err(io::Error::other("the file is too large"));
        }
        self.run(&format!("cat -- {}", quote(path)), None)
    }

    /// Writes the file in place, so its owner, mode and links stay. It is
    /// sent to a temporary file first: a connection that breaks half way
    /// leaves the file as it was.
    pub fn write_file(&mut self, path: &str, data: &[u8]) -> io::Result<()> {
        let script = format!(
            "t=$(mktemp) || exit 1; trap 'rm -f \"$t\"' EXIT; cat > \"$t\" && \
             if [ \"$(wc -c < \"$t\")\" -eq {} ]; then cat \"$t\" > {}; else echo 'The file did not arrive whole' >&2; exit 1; fi",
            data.len(),
            quote(path)
        );
        self.run(&script, Some(data)).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stat_lines() {
        let e = parse_line("81a4 12 1700000000 ./a b.txt").unwrap();
        assert_eq!(e.name, "a b.txt");
        assert_eq!(e.attrs.size, Some(12));
        assert_eq!(e.attrs.mtime, Some(1_700_000_000));
        assert!(!e.attrs.is_dir() && !e.attrs.is_symlink());
        assert!(parse_line("41ed 4096 1 ./src").unwrap().attrs.is_dir());
        assert!(parse_line("a1ff 4 1 ./gone").unwrap().attrs.is_symlink());
        assert!(parse_line("stat: cannot stat").is_none());
        assert_eq!(
            failed("cat: x: No such file or directory".into()).kind(),
            io::ErrorKind::NotFound
        );
    }
}
