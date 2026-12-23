//! Interactive rebase: the plan the user makes in the dialog (order,
//! squash, reword, drop) and the todo list git is given for it.
//!
//! Git asks an editor for the todo list and for each new message. Here
//! neither is typed in an editor: the list and the messages are stored as
//! blobs in the repository first, and git reads them back with
//! `git cat-file`. That works the same on Windows, inside WSL and on a
//! server over ssh, and git's own shell runs it.

/// What becomes of a commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Pick,
    Reword,
    /// Stop after the commit, to change it.
    Edit,
    /// Meld into the commit before, and join the messages.
    Squash,
    /// Meld into the commit before, and keep that one's message.
    Fixup,
    Drop,
}

impl Step {
    pub const ALL: [Step; 6] = [
        Step::Pick,
        Step::Reword,
        Step::Edit,
        Step::Squash,
        Step::Fixup,
        Step::Drop,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Step::Pick => "Pick",
            Step::Reword => "Reword",
            Step::Edit => "Edit",
            Step::Squash => "Squash",
            Step::Fixup => "Fixup",
            Step::Drop => "Drop",
        }
    }

    pub fn tip(self) -> &'static str {
        match self {
            Step::Pick => "Keep the commit as it is (P)",
            Step::Reword => "Keep the commit and change its message (R)",
            Step::Edit => "Stop after the commit, to change its files (E)",
            Step::Squash => "Join with the commit above, and join the messages (S)",
            Step::Fixup => "Join with the commit above, and keep only that one's message (F)",
            Step::Drop => "Leave the commit out (D)",
        }
    }

    /// Joined with the commit before it.
    pub fn melds(self) -> bool {
        matches!(self, Step::Squash | Step::Fixup)
    }
}

/// A commit of the plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub oid: String,
    pub author: String,
    /// "3 days ago".
    pub when: String,
    pub subject: String,
    /// The whole message.
    pub message: String,
    pub step: Step,
    /// The message typed for the commit, or for the commits joined in it.
    pub edited: Option<String>,
}

impl Item {
    pub fn short(&self) -> &str {
        &self.oid[..self.oid.len().min(8)]
    }
}

/// The `git log` format [`parse`] reads.
pub const FORMAT: &str = "--format=%x1e%H%x00%an%x00%ar%x00%s%x00%B";

/// Reads `git log --reverse FORMAT`.
pub fn parse(out: &str) -> Vec<Item> {
    out.split('\x1e')
        .filter_map(|rec| {
            let mut f = rec.splitn(5, '\0');
            let oid = f.next()?.trim().to_string();
            if oid.len() < 7 {
                return None;
            }
            Some(Item {
                oid,
                author: f.next()?.to_string(),
                when: f.next()?.to_string(),
                subject: f.next()?.to_string(),
                message: f.next()?.trim_end().to_string(),
                step: Step::Pick,
                edited: None,
            })
        })
        .collect()
}

/// An interactive rebase being put together.
#[derive(Debug, Clone, Default)]
pub struct Plan {
    /// The commit the others are put on; None: from the first commit on.
    pub upstream: Option<String>,
    /// That commit, for people: "1a2b3c4d Fix it".
    pub onto: String,
    /// The branch rebased.
    pub branch: String,
    /// The commit checked out when the plan was made.
    pub head: String,
    /// The commits, oldest first.
    pub items: Vec<Item>,
    /// Merge commits in the range, which a rebase leaves out.
    pub merges: usize,
    /// Some of the commits are on a remote already.
    pub pushed: bool,
    /// Tracked files with uncommitted changes.
    pub changed: usize,
    /// Put those changes aside meanwhile.
    pub autostash: bool,
    /// The commit whose message is shown.
    pub selected: usize,
}

impl Plan {
    /// The commit that commit `i` ends up in: itself, or for a squash or
    /// fixup the one before that is kept.
    pub fn head_of(&self, i: usize) -> Option<usize> {
        if !self.items.get(i)?.step.melds() {
            return Some(i);
        }
        (0..i)
            .rev()
            .find(|&k| !matches!(self.items[k].step, Step::Drop | Step::Squash | Step::Fixup))
    }

    /// The commits melded into commit `head`.
    fn melded(&self, head: usize) -> impl Iterator<Item = &Item> {
        self.items[head + 1..]
            .iter()
            .take_while(|i| i.step.melds() || i.step == Step::Drop)
            .filter(|i| i.step.melds())
    }

    /// Whether commit `head` gets a message of its own to edit.
    pub fn has_message(&self, head: usize) -> bool {
        match self.items[head].step {
            Step::Reword => true,
            Step::Pick | Step::Edit => self.melded(head).any(|i| i.step == Step::Squash),
            _ => false,
        }
    }

    /// The message of commit `head` before it is edited: its own and
    /// those squashed into it.
    pub fn proposed(&self, head: usize) -> String {
        let mut text = self.items[head].message.clone();
        for i in self.melded(head).filter(|i| i.step == Step::Squash) {
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            text.push_str(&i.message);
        }
        text
    }

    /// The message commit `head` gets.
    pub fn message(&self, head: usize) -> String {
        let item = &self.items[head];
        item.edited.clone().unwrap_or_else(|| self.proposed(head))
    }

    /// The messages to write: the commit's place in the list and the text.
    pub fn messages(&self) -> Vec<(usize, String)> {
        (0..self.items.len())
            .filter(|&i| self.has_message(i))
            .map(|i| (i, self.message(i)))
            .filter(|(i, m)| *m != self.items[*i].message)
            .collect()
    }

    /// Why the plan cannot be carried out.
    pub fn problem(&self) -> Option<String> {
        let first = self.items.iter().find(|i| i.step != Step::Drop);
        match first {
            None => {
                return Some(
                    "Every commit is dropped. To remove them all, reset the branch instead.".into(),
                )
            }
            Some(i) if i.step.melds() => {
                return Some(format!(
                    "{} has no commit above it to be joined with.",
                    i.short()
                ))
            }
            _ => {}
        }
        (0..self.items.len())
            .find(|&i| self.has_message(i) && self.message(i).trim().is_empty())
            .map(|i| format!("{} needs a message.", self.items[i].short()))
    }

    /// How many commits are dropped, and how many are joined with another.
    pub fn counts(&self) -> (usize, usize) {
        let n = |f: &dyn Fn(Step) -> bool| self.items.iter().filter(|i| f(i.step)).count();
        (n(&|s| s == Step::Drop), n(&|s: Step| s.melds()))
    }

    /// Moves a commit to another place in the list.
    pub fn move_item(&mut self, from: usize, to: usize) {
        if from < self.items.len() && to < self.items.len() && from != to {
            let item = self.items.remove(from);
            self.items.insert(to, item);
            self.selected = to;
        }
    }

    /// The todo list. `blobs` has the blob of each message of
    /// [`Plan::messages`].
    pub fn todo(&self, blobs: &[(usize, String)]) -> String {
        let mut out = String::new();
        let mut message: Option<String> = None;
        for (i, item) in self.items.iter().enumerate() {
            if !item.step.melds() && item.step != Step::Drop {
                // the commits before are all in: their message
                if let Some(line) = message.take() {
                    out.push_str(&line);
                }
                message = blobs
                    .iter()
                    .find(|(n, _)| *n == i)
                    .map(|(_, blob)| message_line(&item.oid, blob));
            }
            let word = match item.step {
                Step::Pick | Step::Reword => "pick",
                Step::Edit => "edit",
                Step::Squash | Step::Fixup => "fixup",
                Step::Drop => "drop",
            };
            out.push_str(&format!("{word} {}\n", item.oid));
        }
        if let Some(line) = message {
            out.push_str(&line);
        }
        out
    }
}

/// The line of the todo list that gives the commit just made from `oid`
/// the message in `blob`. It looks first whether that commit is still the
/// one from `oid`: it may have been skipped at a conflict, and the commit
/// before it must keep its message.
fn message_line(oid: &str, blob: &str) -> String {
    let same = "git -c log.showSignature=false log -1 --no-color --format='%an|%ae|%at|%s'";
    format!(
        "exec if [ \"$({same} HEAD)\" = \"$({same} {oid})\" ]; then git cat-file blob {blob} | git commit --quiet --amend --allow-empty --no-verify --file=-; fi\n"
    )
}

/// The "editor" that hands git the todo list in `blob`.
pub fn sequence_editor(blob: &str) -> String {
    format!("f() {{ git cat-file blob {blob} >\"$1\"; }}; f")
}

/// The arguments of `git rebase` for a plan whose todo list is in `blob`.
pub fn args(plan: &Plan, blob: &str) -> Vec<String> {
    let mut args: Vec<String> = Vec::new();
    // the user's configuration must not change the list
    for c in [
        format!("sequence.editor={}", sequence_editor(blob)),
        "rebase.autoSquash=false".into(),
        "rebase.updateRefs=false".into(),
        "rebase.rebaseMerges=false".into(),
        "rebase.missingCommitsCheck=ignore".into(),
    ] {
        args.extend(["-c".into(), c]);
    }
    args.extend(["rebase", "--interactive", "--empty=drop"].map(String::from));
    args.push(
        if plan.autostash {
            "--autostash"
        } else {
            "--no-autostash"
        }
        .into(),
    );
    args.push(plan.upstream.clone().unwrap_or_else(|| "--root".into()));
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(steps: &[Step]) -> Plan {
        Plan {
            items: steps
                .iter()
                .enumerate()
                .map(|(i, s)| Item {
                    oid: format!("{i}{i}{i}{i}{i}{i}{i}{i}"),
                    author: "Ada".into(),
                    when: String::new(),
                    subject: format!("m{i}"),
                    message: format!("m{i}"),
                    step: *s,
                    edited: None,
                })
                .collect(),
            ..Plan::default()
        }
    }

    #[test]
    fn log() {
        let l = parse(
            "\x1eaaaaaaaa\0Ada\x002 days ago\0One\0One\n\nBody\n\n\x1ebbbbbbbb\0Bo\0now\0Two\0Two\n",
        );
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].message, "One\n\nBody");
        assert_eq!(l[1].subject, "Two");
    }

    #[test]
    fn groups_and_messages() {
        use Step::*;
        let mut p = plan(&[Pick, Drop, Squash, Fixup, Reword, Pick]);
        assert_eq!(p.head_of(3), Some(0));
        assert_eq!(p.head_of(4), Some(4));
        assert_eq!(p.message(0), "m0\n\nm2");
        // a reword left alone writes nothing
        assert_eq!(p.messages(), [(0, "m0\n\nm2".to_string())]);
        p.items[4].edited = Some("new".into());
        assert_eq!(p.messages().len(), 2);
        assert_eq!(p.problem(), None);
        assert_eq!(p.counts(), (1, 2));
        let todo = p.todo(&[(0, "b0".into()), (4, "b4".into())]);
        let words: Vec<&str> = todo.lines().map(|l| l.split(' ').next().unwrap()).collect();
        assert_eq!(
            words,
            ["pick", "drop", "fixup", "fixup", "exec", "pick", "exec", "pick"]
        );
        p.items[4].edited = Some(" ".into());
        assert!(p.problem().unwrap().contains("needs a message"));
    }

    #[test]
    fn problems_and_moves() {
        use Step::*;
        assert!(plan(&[Drop, Squash]).problem().unwrap().contains("above"));
        assert!(plan(&[Drop, Drop]).problem().is_some());
        let mut p = plan(&[Pick, Pick, Pick]);
        p.move_item(2, 0);
        let order: Vec<&str> = p.items.iter().map(|i| i.subject.as_str()).collect();
        assert_eq!(order, ["m2", "m0", "m1"]);
        assert_eq!(p.selected, 0);
    }
}
