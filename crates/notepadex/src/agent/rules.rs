//! Rules: instructions the built-in agent follows in every thread, as in
//! Zed. A project's rules file is the first of [`RULE_FILES`] found at the
//! top of each root folder (`AGENTS.md`, `CLAUDE.md`, `.cursorrules` and
//! the like, so the rules written for other agents work here too); the
//! user's own rules, for every project, are `rules.md` in the settings
//! folder (Agent Settings > Rules > Edit My Rules).
//!
//! External agents read their own rules files (Claude Code its CLAUDE.md,
//! Gemini CLI its GEMINI.md), so nothing is added to their prompts.

use nex_core::fs;
use std::path::{Path, PathBuf};

/// The files read as a project's rules, the first found winning (Zed's
/// order).
pub const RULE_FILES: &[&str] = &[
    ".rules",
    ".cursorrules",
    ".windsurfrules",
    ".clinerules",
    ".github/copilot-instructions.md",
    "AGENT.md",
    "AGENTS.md",
    "CLAUDE.md",
    "GEMINI.md",
];

/// The most of a rules file the model is given.
const MAX_RULES: usize = 64 * 1024;

/// A rules file and its text.
#[derive(Debug, Clone, PartialEq)]
pub struct Rules {
    pub file: PathBuf,
    pub text: String,
}

/// The user's own rules file.
pub fn user_file() -> PathBuf {
    if crate::platform::IS_WEB {
        // (where the web app keeps notes: in the browser's storage)
        return PathBuf::from("/NotepadEX/rules.md");
    }
    crate::app::config_dir().join("rules.md")
}

fn read(path: &Path) -> Option<String> {
    if !fs::is_file(path) {
        return None;
    }
    short(fs::read_to_string(path).ok()?)
}

/// The text as the model is given it; none when nothing is written.
fn short(mut text: String) -> Option<String> {
    if text.len() > MAX_RULES {
        let mut cut = MAX_RULES;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
    }
    (!text.trim().is_empty()).then_some(text)
}

/// The rules file of each root folder. A link that leads out of the folder
/// is not one: nobody asked for that file to be sent to the model.
pub fn project(roots: &[PathBuf]) -> Vec<Rules> {
    roots
        .iter()
        .filter_map(|root| {
            RULE_FILES.iter().find_map(|name| {
                let file = root.join(name);
                if fs::is_file(&file) && !super::reach::is_projects_own(root, &file) {
                    return None;
                }
                read(&file).map(|text| Rules { file, text })
            })
        })
        .collect()
}

/// The user's rules, when written.
pub fn user() -> Option<Rules> {
    let file = user_file();
    let text = if crate::platform::IS_WEB {
        crate::notes::read_text(&file).and_then(short)
    } else {
        read(&file)
    };
    text.map(|text| Rules { file, text })
}

/// What the system prompt says about the rules.
pub fn prompt(user: Option<&Rules>, project: &[Rules]) -> String {
    if user.is_none() && project.is_empty() {
        return String::new();
    }
    let mut s = String::from(
        "\n\nThe user has given you rules. Follow them unless they conflict with what the user asks in this thread.\n",
    );
    if let Some(r) = user {
        s.push_str(&format!(
            "\n<user_rules>\n{}\n</user_rules>\n",
            r.text.trim()
        ));
    }
    for r in project {
        s.push_str(&format!(
            "\n<project_rules file=\"{}\">\n{}\n</project_rules>\n",
            r.file.display(),
            r.text.trim()
        ));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_rules_file_of_each_root_wins() {
        let base = std::env::temp_dir().join(format!("nex-rules-{}", std::process::id()));
        let (a, b, c) = (base.join("a"), base.join("b"), base.join("c"));
        for d in [&a, &b, &c] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(a.join("AGENTS.md"), "Use tabs.").unwrap();
        std::fs::write(a.join("CLAUDE.md"), "Use spaces.").unwrap();
        std::fs::create_dir_all(b.join(".github")).unwrap();
        std::fs::write(b.join(".github/copilot-instructions.md"), "Be brief.").unwrap();
        std::fs::write(c.join("CLAUDE.md"), "   \n").unwrap();
        let found = project(&[a.clone(), b.clone(), c.clone()]);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].file, a.join("AGENTS.md"));
        assert_eq!(found[0].text, "Use tabs.");
        assert_eq!(found[1].text, "Be brief.");
        let p = prompt(None, &found);
        assert!(p.contains("<project_rules") && p.contains("Use tabs.") && p.contains("Be brief."));
        assert!(!p.contains("Use spaces."));
        assert_eq!(prompt(None, &[]), "");
        let _ = std::fs::remove_dir_all(&base);
    }
}
