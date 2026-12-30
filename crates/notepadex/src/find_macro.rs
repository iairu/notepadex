//! Search steps of macros: a button of the Find dialog with the text and
//! the options it was pressed with, and its form in shortcuts.xml, which
//! is Notepad++'s (`FindReplaceDlg::saveInMacro` and `execSavedCommand`).

use crate::app::App;
use crate::dialog::DialogState;
use crate::find::Mode;

/// The buttons of the Find dialog a macro records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    FindNext,
    Count,
    FindAllCurrent,
    FindAllOpened,
    Replace,
    ReplaceAll,
    ReplaceAllOpened,
    FindInFiles,
    ReplaceInFiles,
    FindInProjects,
    ReplaceInProjects,
    MarkAll,
    ClearMarks,
}

/// Button, its number in Notepad++ and its name in scripts.
const BUTTONS: &[(Button, i64, &str)] = &[
    (Button::FindNext, 1, "find"),
    (Button::Count, 1614, "count"),
    (Button::FindAllCurrent, 1641, "find_all"),
    (Button::FindAllOpened, 1636, "find_all_open"),
    (Button::Replace, 1608, "replace"),
    (Button::ReplaceAll, 1609, "replace_all"),
    (Button::ReplaceAllOpened, 1635, "replace_all_open"),
    (Button::FindInFiles, 1656, "find_in_files"),
    (Button::ReplaceInFiles, 1660, "replace_in_files"),
    (Button::FindInProjects, 1666, "find_in_projects"),
    (Button::ReplaceInProjects, 1665, "replace_in_projects"),
    (Button::MarkAll, 1615, "mark_all"),
    (Button::ClearMarks, 1633, "clear_marks"),
];
/// Find Next and Find Previous as Notepad++ 7.5.5 to 7.8.4 recorded them.
const OLD_FIND_NEXT: i64 = 1723;
const OLD_FIND_PREV: i64 = 1721;

impl Button {
    pub fn by_name(name: &str) -> Option<Button> {
        BUTTONS
            .iter()
            .find(|(_, _, n)| *n == name)
            .map(|(b, ..)| *b)
    }

    pub fn names() -> impl Iterator<Item = &'static str> {
        BUTTONS.iter().map(|(_, _, n)| *n)
    }

    fn row(self) -> &'static (Button, i64, &'static str) {
        BUTTONS.iter().find(|(b, ..)| *b == self).unwrap()
    }

    pub fn name(self) -> &'static str {
        self.row().2
    }

    pub fn replaces(self) -> bool {
        use Button::*;
        matches!(
            self,
            Replace | ReplaceAll | ReplaceAllOpened | ReplaceInFiles | ReplaceInProjects
        )
    }

    pub fn in_folder(self) -> bool {
        matches!(self, Button::FindInFiles | Button::ReplaceInFiles)
    }

    pub fn in_projects(self) -> bool {
        matches!(self, Button::FindInProjects | Button::ReplaceInProjects)
    }

    /// The check boxes that count for this button.
    fn options(self) -> Vec<&'static Flag> {
        FLAGS.iter().filter(|f| (f.used)(self)).collect()
    }
}

/// An option of a step: its bit in Notepad++'s numbers, its check box and
/// its name in scripts. Bits 128 to 512 mean the projects in Find in
/// Projects and something else everywhere else.
struct Flag {
    bit: i64,
    check: &'static str,
    /// The bit is set when the box is not checked.
    inverted: bool,
    name: &'static str,
    used: fn(Button) -> bool,
}

/// Buttons that work in the active document.
fn here(b: Button) -> bool {
    use Button::*;
    matches!(b, FindNext | Count | Replace | ReplaceAll | MarkAll)
}

const fn flag(bit: i64, check: &'static str, name: &'static str, used: fn(Button) -> bool) -> Flag {
    Flag {
        bit,
        check,
        inverted: false,
        name,
        used,
    }
}

const DOWN: i64 = 512;
const WRAP: i64 = 256;

static FLAGS: &[Flag] = &[
    flag(2, "IDMATCHCASE", "case", |b| b != Button::ClearMarks),
    flag(1, "IDWHOLEWORD", "word", |b| b != Button::ClearMarks),
    flag(1024, "IDREDOTMATCHNL", "dotall", |b| {
        b != Button::ClearMarks
    }),
    flag(WRAP, "IDWRAP", "wrap", here),
    Flag {
        bit: DOWN,
        check: "IDC_BACKWARDDIRECTION",
        inverted: true,
        name: "up",
        used: here,
    },
    flag(128, "IDC_IN_SELECTION_CHECK", "selection", |b| {
        here(b) || matches!(b, Button::FindAllCurrent | Button::ClearMarks)
    }),
    flag(4, "IDC_PURGE_CHECK", "purge", |b| b == Button::MarkAll),
    flag(16, "IDC_MARKLINE_CHECK", "bookmark", |b| {
        matches!(b, Button::MarkAll | Button::ClearMarks)
    }),
    flag(
        32,
        "IDD_FINDINFILES_RECURSIVE_CHECK",
        "subfolders",
        Button::in_folder,
    ),
    flag(
        64,
        "IDD_FINDINFILES_INHIDDENDIR_CHECK",
        "hidden",
        Button::in_folder,
    ),
    flag(
        128,
        "IDD_FINDINFILES_PROJECT1_CHECK",
        "project1",
        Button::in_projects,
    ),
    flag(
        256,
        "IDD_FINDINFILES_PROJECT2_CHECK",
        "project2",
        Button::in_projects,
    ),
    flag(
        512,
        "IDD_FINDINFILES_PROJECT3_CHECK",
        "project3",
        Button::in_projects,
    ),
];

/// A button of the Find dialog and all it depends on.
#[derive(Debug, Clone, PartialEq)]
pub struct FindStep {
    pub button: Button,
    pub find: String,
    pub replace: String,
    pub folder: String,
    pub filters: String,
    pub mode: Mode,
    /// The options, as the bits of Notepad++'s `IDC_FRCOMMAND_BOOLEANS`.
    flags: i64,
}

impl FindStep {
    pub fn new(button: Button) -> FindStep {
        FindStep {
            button,
            find: String::new(),
            replace: String::new(),
            folder: String::new(),
            filters: String::new(),
            mode: Mode::Normal,
            flags: if here(button) { DOWN } else { 0 },
        }
    }

    /// What `button` does with what the dialog holds now.
    pub fn from_dialog(s: &DialogState, button: Button) -> FindStep {
        let mut step = FindStep::new(button);
        if button != Button::ClearMarks {
            step.find = s.text("IDFINDWHAT").to_string();
            step.mode = match s.radio("IDNORMAL").as_str() {
                "IDEXTENDED" => Mode::Extended,
                "IDREGEXP" => Mode::Regex,
                _ => Mode::Normal,
            };
        }
        if button.replaces() {
            step.replace = s.text("IDREPLACEWITH").to_string();
        }
        if button.in_folder() {
            step.folder = s.text("IDD_FINDINFILES_DIR_COMBO").trim().to_string();
            // Notepad++ puts the filter right behind the folder
            if step.folder.contains('\\') && !step.folder.ends_with('\\') {
                step.folder.push('\\');
            }
        }
        if button.in_folder() || button.in_projects() {
            step.filters = s.text("IDD_FINDINFILES_FILTERS_COMBO").to_string();
        }
        step.flags = 0;
        for f in button.options() {
            if s.checked(f.check) != f.inverted {
                step.flags |= f.bit;
            }
        }
        step
    }

    /// Find Next, or with `reverse` the other direction.
    pub fn next(s: &DialogState, reverse: bool) -> FindStep {
        let mut step = FindStep::from_dialog(s, Button::FindNext);
        step.set_up(s.checked("IDC_BACKWARDDIRECTION") != reverse);
        step
    }

    /// Puts the step into the dialog's controls. Those it does not depend
    /// on stay.
    pub fn apply(&self, s: &mut DialogState) {
        s.set_text("IDFINDWHAT", self.find.clone());
        let mode = match self.mode {
            Mode::Normal => "IDNORMAL",
            Mode::Extended => "IDEXTENDED",
            Mode::Regex => "IDREGEXP",
        };
        s.set_text("radio:IDNORMAL", mode);
        if self.button.replaces() {
            s.set_text("IDREPLACEWITH", self.replace.clone());
        }
        if self.button.in_folder() {
            s.set_text("IDD_FINDINFILES_DIR_COMBO", self.folder.clone());
        }
        if self.button.in_folder() || self.button.in_projects() {
            s.set_text("IDD_FINDINFILES_FILTERS_COMBO", self.filters.clone());
        }
        for f in self.button.options() {
            s.set_checked(f.check, (self.flags & f.bit != 0) != f.inverted);
        }
    }

    /// Search up (`true`) or down.
    pub fn set_up(&mut self, up: bool) {
        self.flags = if up {
            self.flags & !DOWN
        } else {
            self.flags | DOWN
        };
    }

    /// The options that are on, by their names in scripts.
    pub fn options(&self) -> Vec<&'static str> {
        self.button
            .options()
            .into_iter()
            .filter(|f| (self.flags & f.bit != 0) != f.inverted)
            .map(|f| f.name)
            .collect()
    }

    /// Sets an option by its name in scripts. False when the button has no
    /// such option.
    pub fn set_option(&mut self, name: &str, on: bool) -> bool {
        let Some(f) = self.button.options().into_iter().find(|f| f.name == name) else {
            return false;
        };
        if on != f.inverted {
            self.flags |= f.bit;
        } else {
            self.flags &= !f.bit;
        }
        true
    }

    /// Whether playing it changes more than the active document, and so
    /// asks first.
    pub fn asks(&self, app: &App) -> bool {
        match self.button {
            // the web app shows the changes first
            Button::ReplaceInFiles | Button::ReplaceInProjects => {
                !self.find.is_empty() && !crate::platform::IS_WEB
            }
            Button::ReplaceAllOpened => {
                !self.find.is_empty() && crate::find_ops::asks_for_open_documents(app)
            }
            _ => false,
        }
    }

    /// One line for "Are you sure?".
    pub fn describe(&self) -> String {
        let place = match self.button {
            Button::ReplaceInFiles => format!("{} ({})", self.folder, self.filters),
            Button::ReplaceInProjects => crate::native_lang::ui("the project panels").into_owned(),
            _ => crate::native_lang::ui("all open documents").into_owned(),
        };
        crate::said!("\"{}\" with \"{}\" in {place}", self.find, self.replace)
    }
}

// ----- shortcuts.xml -----------------------------------------------------------

/// The `<Action>` type of these steps (`mtSavedSnR`).
pub const ACTION_TYPE: u8 = 3;

const INIT: u32 = 1700;
const EXEC: u32 = 1701;
const BOOLEANS: u32 = 1702;
const FIND_WHAT: u32 = 1601;
const REPLACE_WITH: u32 = 1602;
const SEARCH_MODE: u32 = 1625;
const FILTERS: u32 = 1652;
const FOLDER: u32 = 1653;

/// The step as Notepad++'s actions: message, lParam, sParam.
pub fn actions(step: &FindStep) -> Vec<(u32, i64, &str)> {
    let b = step.button;
    let mut out = vec![
        (INIT, 0, ""),
        (FIND_WHAT, 0, step.find.as_str()),
        (SEARCH_MODE, step.mode as i64, ""),
    ];
    if b.replaces() {
        out.push((REPLACE_WITH, 0, &step.replace));
    }
    if b.in_folder() {
        out.push((FOLDER, 0, &step.folder));
    }
    if b.in_folder() || b.in_projects() {
        out.push((FILTERS, 0, &step.filters));
    }
    out.push((BOOLEANS, step.flags, ""));
    out.push((EXEC, b.row().1, ""));
    out
}

/// Puts Notepad++'s actions together again.
pub struct Reader(FindStep);

impl Default for Reader {
    fn default() -> Self {
        let mut step = FindStep::new(Button::FindNext);
        // Notepad++'s options before any is read
        step.flags = WRAP | DOWN;
        Reader(step)
    }
}

impl Reader {
    /// The next action; the step once it is complete.
    pub fn read(&mut self, message: u32, l: i64, s: &str) -> Option<FindStep> {
        let step = &mut self.0;
        match message {
            INIT => *self = Reader::default(),
            FIND_WHAT => step.find = s.to_string(),
            REPLACE_WITH => step.replace = s.to_string(),
            FOLDER => step.folder = s.to_string(),
            FILTERS => step.filters = s.to_string(),
            SEARCH_MODE => {
                step.mode = match l {
                    1 => Mode::Extended,
                    2 => Mode::Regex,
                    _ => Mode::Normal,
                }
            }
            BOOLEANS => step.flags = l,
            EXEC => {
                let mut step = std::mem::take(self).0;
                match l {
                    OLD_FIND_NEXT => step.set_up(false),
                    OLD_FIND_PREV => step.set_up(true),
                    _ => step.button = BUTTONS.iter().find(|(_, n, _)| *n == l)?.0,
                }
                return Some(step);
            }
            _ => {}
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dialog() -> DialogState {
        let mut s = DialogState::default();
        s.set_text("IDFINDWHAT", "a(b)");
        s.set_text("IDREPLACEWITH", "$1");
        s.set_text("radio:IDNORMAL", "IDREGEXP");
        s.set_text("IDD_FINDINFILES_DIR_COMBO", r"C:\src");
        s.set_text("IDD_FINDINFILES_FILTERS_COMBO", "*.rs");
        for c in [
            "IDMATCHCASE",
            "IDWRAP",
            "IDD_FINDINFILES_RECURSIVE_CHECK",
            "IDD_FINDINFILES_PROJECT2_CHECK",
        ] {
            s.set_checked(c, true);
        }
        s
    }

    #[test]
    fn every_button_comes_back() {
        for &(button, ..) in BUTTONS {
            let step = FindStep::from_dialog(&dialog(), button);
            let mut reader = Reader::default();
            let all = actions(&step);
            let read: Vec<FindStep> = all
                .iter()
                .filter_map(|(m, l, s)| reader.read(*m, *l, s))
                .collect();
            assert_eq!(read, std::slice::from_ref(&step));
            // and through the dialog, whatever it holds
            let mut other = DialogState::default();
            other.set_checked("IDC_BACKWARDDIRECTION", true);
            step.apply(&mut other);
            assert_eq!(FindStep::from_dialog(&other, button), step);
        }
    }

    #[test]
    fn numbers_are_notepad_plus_plus_ones() {
        let flags = |b| FindStep::from_dialog(&dialog(), b).flags;
        assert_eq!(flags(Button::ReplaceAll), 2 + 256 + 512);
        assert_eq!(flags(Button::FindInFiles), 2 + 32);
        assert_eq!(flags(Button::FindInProjects), 2 + 256);
        assert_eq!(flags(Button::ClearMarks), 0);
        let s = FindStep::from_dialog(&dialog(), Button::ReplaceInFiles);
        assert_eq!(
            actions(&s),
            [
                (1700, 0, ""),
                (1601, 0, "a(b)"),
                (1625, 2, ""),
                (1602, 0, "$1"),
                (1653, 0, r"C:\src\"),
                (1652, 0, "*.rs"),
                (1702, 34, ""),
                (1701, 1660, ""),
            ]
        );
        assert_eq!(s.options(), ["case", "subfolders"]);
    }
}
