//! The commit graph of the Git Panel's History: the commits of `git log`,
//! each on a lane, with the lines that join it to its parents.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    pub oid: String,
    pub parents: Vec<String>,
    pub author: String,
    pub email: String,
    /// "3 days ago".
    pub when: String,
    /// "2026-12-20 18:04".
    pub date: String,
    /// The branches and tags at it: "HEAD -> main", "origin/main", "tag: v1".
    pub refs: Vec<String>,
    pub subject: String,
}

impl Commit {
    pub fn short(&self) -> &str {
        &self.oid[..self.oid.len().min(8)]
    }
}

/// The `git log` format [`parse`] reads.
pub const FORMAT: &str = "--format=%x1e%H%x00%P%x00%an%x00%ae%x00%ar%x00%ad%x00%D%x00%s";

/// Reads `git log --date=format:%Y-%m-%d %H:%M FORMAT`.
pub fn parse(out: &str) -> Vec<Commit> {
    out.split('\x1e')
        .filter_map(|rec| {
            let rec = rec.trim_matches(|c| c == '\n' || c == '\r');
            if rec.is_empty() {
                return None;
            }
            let mut f = rec.split('\0');
            let oid = f.next()?.to_string();
            if oid.len() < 7 {
                return None;
            }
            let parents = f
                .next()
                .unwrap_or("")
                .split_whitespace()
                .map(String::from)
                .collect();
            let author = f.next().unwrap_or("").to_string();
            let email = f.next().unwrap_or("").to_string();
            let when = f.next().unwrap_or("").to_string();
            let date = f.next().unwrap_or("").to_string();
            let refs = f
                .next()
                .unwrap_or("")
                .split(", ")
                .filter(|r| !r.is_empty() && !r.ends_with("/HEAD"))
                .map(String::from)
                .collect();
            let subject = f.next().unwrap_or("").to_string();
            Some(Commit {
                oid,
                parents,
                author,
                email,
                when,
                date,
                refs,
                subject,
            })
        })
        .collect()
}

/// How one row of the graph is drawn. Lanes count from 0 at the left.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Row {
    /// The lane of the row's commit.
    pub lane: usize,
    /// Lines in the upper half of the row, from a lane at the top edge to
    /// a lane at the middle.
    pub top: Vec<(usize, usize)>,
    /// Lines in the lower half, from a lane at the middle to a lane at the
    /// bottom edge.
    pub bottom: Vec<(usize, usize)>,
    /// The lanes the row is wide.
    pub width: usize,
}

/// Lays out `commits` (newest first, in topological order) on lanes.
pub fn layout(commits: &[Commit]) -> Vec<Row> {
    // the commit each lane waits for
    let mut lanes: Vec<Option<&str>> = Vec::new();
    let mut rows = Vec::with_capacity(commits.len());
    for c in commits {
        let oid = c.oid.as_str();
        let lane = match lanes.iter().position(|l| *l == Some(oid)) {
            Some(i) => i,
            // a branch tip nothing above leads to: a free lane
            None => match lanes.iter().position(Option::is_none) {
                Some(i) => i,
                None => {
                    lanes.push(None);
                    lanes.len() - 1
                }
            },
        };
        let mut row = Row {
            lane,
            ..Row::default()
        };
        for (i, l) in lanes.iter_mut().enumerate() {
            match *l {
                Some(o) if o == oid => {
                    row.top.push((i, lane));
                    *l = None;
                }
                Some(_) => row.top.push((i, i)),
                None => {}
            }
        }
        // the first parent goes on in the commit's lane, the others in
        // the lane already waiting for them or a new one
        let mut parents = c.parents.iter().map(String::as_str);
        if let Some(p) = parents.next() {
            match lanes.iter().position(|l| *l == Some(p)) {
                // another lane already waits for it: join that one
                Some(j) => row.bottom.push((lane, j)),
                None => {
                    lanes[lane] = Some(p);
                    row.bottom.push((lane, lane));
                }
            }
        }
        // lanes begun at this commit's dot: no line above its middle
        let mut fresh = Vec::new();
        for p in parents {
            let j = match lanes.iter().position(|l| *l == Some(p)) {
                Some(j) => j,
                None => {
                    let j = match lanes.iter().position(Option::is_none) {
                        Some(j) => j,
                        None => {
                            lanes.push(None);
                            lanes.len() - 1
                        }
                    };
                    lanes[j] = Some(p);
                    fresh.push(j);
                    j
                }
            };
            row.bottom.push((lane, j));
        }
        for (i, l) in lanes.iter().enumerate() {
            if l.is_some() && i != lane && !fresh.contains(&i) {
                row.bottom.push((i, i));
            }
        }
        while lanes.last().is_some_and(Option::is_none) {
            lanes.pop();
        }
        row.width = row
            .top
            .iter()
            .chain(&row.bottom)
            .map(|&(a, b)| a.max(b) + 1)
            .max()
            .unwrap_or(0)
            .max(lane + 1);
        rows.push(row);
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(oid: &str, parents: &[&str]) -> Commit {
        Commit {
            oid: format!("{oid:0<8}"),
            parents: parents.iter().map(|p| format!("{p:0<8}")).collect(),
            author: String::new(),
            email: String::new(),
            when: String::new(),
            date: String::new(),
            refs: Vec::new(),
            subject: String::new(),
        }
    }

    #[test]
    fn parses_log() {
        let out = "\x1eaaaaaaaa\0bbbbbbbb cccccccc\0Ada\0ada@example.com\x002 days ago\x002026-12-18 10:00\0HEAD -> main, origin/main, origin/HEAD, tag: v1\0Merge x\n\x1ebbbbbbbb\0\0Ada\0a@b\0x\0y\0\0First\n";
        let list = parse(out);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].parents.len(), 2);
        assert_eq!(list[0].refs, ["HEAD -> main", "origin/main", "tag: v1"]);
        assert_eq!(list[0].subject, "Merge x");
        assert!(list[1].parents.is_empty());
        assert!(list[1].refs.is_empty());
    }

    #[test]
    fn straight_line() {
        let rows = layout(&[c("c", &["b"]), c("b", &["a"]), c("a", &[])]);
        assert!(rows.iter().all(|r| r.lane == 0 && r.width == 1));
        assert_eq!(rows[0].top, []);
        assert_eq!(rows[1].top, [(0, 0)]);
        assert_eq!(rows[2].bottom, []);
    }

    #[test]
    fn branch_and_merge() {
        // m merges f into b; f and b both come from a
        let rows = layout(&[
            c("m", &["b", "f"]),
            c("f", &["a"]),
            c("b", &["a"]),
            c("a", &[]),
        ]);
        assert_eq!(rows[0].lane, 0);
        assert_eq!(rows[0].bottom, [(0, 0), (0, 1)]);
        // f in lane 1, b goes on in lane 0
        assert_eq!(rows[1].lane, 1);
        assert_eq!(rows[1].bottom, [(1, 1), (0, 0)]);
        assert_eq!(rows[1].width, 2);
        // b's parent a is already waited for in lane 1: b's line joins it
        assert_eq!(rows[2].lane, 0);
        assert_eq!(rows[2].bottom, [(0, 1), (1, 1)]);
        assert_eq!(rows[3].lane, 1);
        assert_eq!(rows[3].top, [(1, 1)]);
    }

    #[test]
    fn two_tips() {
        let rows = layout(&[c("x", &["a"]), c("y", &["a"]), c("a", &[])]);
        assert_eq!(rows[0].lane, 0);
        assert_eq!(rows[1].lane, 1);
        assert_eq!(rows[1].top, [(0, 0)]);
        // y joins lane 0, which waits for a already
        assert_eq!(rows[1].bottom, [(1, 0), (0, 0)]);
        assert_eq!(rows[2].lane, 0);
    }
}
