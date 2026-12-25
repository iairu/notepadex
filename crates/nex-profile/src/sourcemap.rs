//! Source maps: where the lines of compiled TypeScript and of bundles come
//! from.

use base64::Engine as _;
use serde::Deserialize;
use std::path::Path;

#[derive(Deserialize)]
struct File {
    #[serde(default)]
    sources: Vec<Option<String>>,
    #[serde(rename = "sourceRoot")]
    root: Option<String>,
    #[serde(default)]
    mappings: String,
}

pub struct Map {
    sources: Vec<String>,
    /// For each line, from 0: columns, sources and lines there.
    lines: Vec<Vec<(u32, u32, u32)>>,
}

/// The numbers of a mapping (base 64 VLQ).
fn numbers(s: &str) -> Vec<i64> {
    let (mut out, mut value, mut shift) = (Vec::new(), 0i64, 0);
    for b in s.bytes() {
        let digit = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return out,
        } as i64;
        if shift > 50 {
            return out;
        }
        value |= (digit & 31) << shift;
        shift += 5;
        if digit & 32 == 0 {
            out.push(if value & 1 == 1 {
                -(value >> 1)
            } else {
                value >> 1
            });
            (value, shift) = (0, 0);
        }
    }
    out
}

impl Map {
    /// The map that a script at `script` names by `url`.
    pub fn load(url: &str, script: &str) -> Option<Map> {
        let folder = Path::new(script).parent()?;
        let text = match url.strip_prefix("data:") {
            Some(data) => {
                let (kind, data) = data.split_once(',')?;
                if !kind.ends_with("base64") {
                    return None;
                }
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(data)
                    .ok()?;
                String::from_utf8(bytes).ok()?
            }
            None if url.contains("://") => return None,
            None => std::fs::read_to_string(folder.join(url)).ok()?,
        };
        // the sources are named from where the map is
        let folder = match url.strip_prefix("data:") {
            Some(_) => folder.to_path_buf(),
            None => folder.join(url).parent()?.to_path_buf(),
        };
        Map::parse(&text, &folder)
    }

    fn parse(text: &str, folder: &Path) -> Option<Map> {
        let file: File = serde_json::from_str(text).ok()?;
        let root = file.root.unwrap_or_default();
        let sources = file.sources.into_iter().map(|s| {
            let s = format!("{root}{}", s.unwrap_or_default());
            if s.contains("://") {
                return s;
            }
            crate::paths::tidy(&folder.join(s).display().to_string())
                .display()
                .to_string()
        });
        let sources = sources.collect();
        let (mut source, mut line) = (0i64, 0i64);
        let lines = file
            .mappings
            .split(';')
            .map(|l| {
                let mut column = 0i64;
                let mut out = Vec::new();
                for m in l.split(',') {
                    let n = numbers(m);
                    column += n.first().copied().unwrap_or(0);
                    if n.len() >= 4 {
                        source += n[1];
                        line += n[2];
                        out.push((
                            column.max(0) as u32,
                            source.max(0) as u32,
                            line.max(0) as u32,
                        ));
                    }
                }
                out
            })
            .collect();
        Some(Map { sources, lines })
    }

    /// Where a line and column, from 0, come from: the file, and the line
    /// from 0.
    pub fn find(&self, line: u32, column: u32) -> Option<(&str, u32)> {
        let all = self.lines.get(line as usize)?;
        let at = all.partition_point(|m| m.0 <= column).saturating_sub(1);
        let m = all.get(at)?;
        Some((self.sources.get(m.1 as usize)?, m.2))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_come_from_their_sources() {
        assert_eq!(numbers("AAgBC"), [0, 0, 16, 1]);
        assert_eq!(numbers("D"), [-1]);
        let text =
            r#"{"version":3,"sources":["../src/a.ts"],"names":[],"mappings":";;AAEA;IACE,OAAO"}"#;
        let map = Map::parse(text, Path::new("/p/dist")).unwrap();
        let file = crate::paths::tidy("/p/src/a.ts").display().to_string();
        assert_eq!(map.find(0, 0), None);
        assert_eq!(map.find(2, 5), Some((file.as_str(), 2)));
        assert_eq!(map.find(3, 9), Some((file.as_str(), 3)));
        assert_eq!(map.find(9, 0), None);
    }
}
