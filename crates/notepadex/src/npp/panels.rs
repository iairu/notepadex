//! The panels of Notepad++ plugins as the docking manager knows them
//! ([`Panel::Npp`]): their names, where they start, and which were open at
//! the last exit. Their windows are placed in [`super::place`].

use crate::dock::Place;
use crate::panels::Panel;
use std::sync::Mutex;

/// A panel a plugin registered (`NPPM_DMMREGASDCKDLG`). [`Panel`] is `Copy`
/// and names itself without the App, so these stay for as long as
/// NotepadEX runs.
pub struct Def {
    /// Its name in the docking manager.
    pub key: String,
    /// "Explorer.dll".
    pub module: String,
    pub name: String,
    pub place: Place,
    /// The menu entry that opens it (`dlgID`).
    pub entry: i32,
    /// `pszAddInfo`: shown after the name in the caption.
    info: Mutex<String>,
}

static PANELS: Mutex<Vec<&'static Def>> = Mutex::new(Vec::new());

/// Docking.h: `DWS_DF_FLOATING`; a docked panel's side is `mask >> 28`.
pub const DWS_DF_FLOATING: u32 = 0x8000_0000;

/// Where a panel with `mask` starts.
pub fn place_of(mask: u32) -> Place {
    if mask & DWS_DF_FLOATING != 0 {
        return Place::Float;
    }
    Place::SIDES[(mask >> 28 & 3) as usize]
}

pub fn def(n: u16) -> Option<&'static Def> {
    let all = PANELS.lock().unwrap_or_else(|e| e.into_inner());
    all.get(usize::from(n)).copied()
}

/// The number of a plugin's panel: the same again when the plugin registers
/// it again. `taken` tells whether a number is a panel that exists: two of
/// one name are told apart.
pub fn intern(
    module: &str,
    name: &str,
    place: Place,
    entry: i32,
    taken: impl Fn(u16) -> bool,
) -> u16 {
    let mut all = PANELS.lock().unwrap_or_else(|e| e.into_inner());
    let known = all.iter().enumerate().find(|(n, d)| {
        d.module.eq_ignore_ascii_case(module)
            && d.name == name
            && d.place == place
            && d.entry == entry
            && !taken(*n as u16)
    });
    if let Some((n, _)) = known {
        return n as u16;
    }
    // what separates the panes in config.xml cannot be in a name
    let clean = |s: &str| s.replace(|c: char| ";=@/~".contains(c) || c.is_control(), " ");
    let base = format!("npp.{}.{}", clean(module).to_lowercase(), clean(name));
    let used = |key: &str| {
        let mut same = all.iter().enumerate().filter(|(_, d)| d.key == key);
        same.any(|(n, _)| taken(n as u16))
    };
    let mut key = base.clone();
    let mut count = 1;
    while used(&key) {
        count += 1;
        key = format!("{base} {count}");
    }
    all.push(Box::leak(Box::new(Def {
        key,
        module: module.into(),
        name: name.into(),
        place,
        entry,
        info: Mutex::default(),
    })));
    (all.len() - 1) as u16
}

pub fn set_info(n: u16, info: &str) {
    if let Some(d) = def(n) {
        *d.info.lock().unwrap_or_else(|e| e.into_inner()) = info.into();
    }
}

/// The name, and what the plugin wants said after it.
pub fn caption(n: u16) -> String {
    let Some(d) = def(n) else {
        return String::new();
    };
    match d.info.lock().unwrap_or_else(|e| e.into_inner()).as_str() {
        "" => d.name.clone(),
        info => format!("{} - {info}", d.name),
    }
}

/// The open panels for config.xml: `module/entry|...`.
pub fn open_value(open: &[Panel]) -> String {
    let defs = open.iter().filter_map(|p| match p {
        Panel::Npp(n) => def(*n),
        _ => None,
    });
    // an entry of -1 opens none
    defs.filter(|d| d.entry >= 0)
        .map(|d| format!("{}/{}", d.module, d.entry))
        .collect::<Vec<_>>()
        .join("|")
}

pub fn parse_open(value: &str) -> Vec<(String, i32)> {
    let item = |v: &str| {
        let (module, entry) = v.rsplit_once('/')?;
        Some((module.to_owned(), entry.parse().ok()?))
    };
    value.split('|').filter_map(item).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_keys() {
        let free = |_| false;
        let a = intern("Test A.dll", "Tree; x=1", Place::Left, 3, free);
        assert_eq!(intern("test a.dll", "Tree; x=1", Place::Left, 3, free), a);
        assert_eq!(def(a).unwrap().key, "npp.test a.dll.Tree  x 1");
        // a second one of the same name while the first exists
        let b = intern("Test A.dll", "Tree; x=1", Place::Left, 3, |n| n == a);
        assert_ne!(a, b);
        assert_eq!(def(b).unwrap().key, "npp.test a.dll.Tree  x 1 2");
        set_info(a, "file.txt");
        assert_eq!(caption(a), "Tree; x=1 - file.txt");
        set_info(a, "");
        assert_eq!(caption(a), "Tree; x=1");
    }

    #[test]
    fn places() {
        assert_eq!(place_of(0), Place::Left);
        assert_eq!(place_of(0x1000_0004), Place::Right);
        assert_eq!(place_of(0x3000_0000), Place::Bottom);
        assert_eq!(place_of(DWS_DF_FLOATING), Place::Float);
    }

    #[test]
    fn open_panels_for_config() {
        let a = intern("Test B.dll", "One", Place::Right, 0, |_| false);
        let b = intern("Test C.dll", "Two", Place::Right, -1, |_| false);
        let open = [Panel::Git, Panel::Npp(a), Panel::Npp(b)];
        assert_eq!(open_value(&open), "Test B.dll/0");
        assert_eq!(
            parse_open("Test B.dll/0|x|Y.dll/12"),
            [("Test B.dll".to_owned(), 0), ("Y.dll".to_owned(), 12)]
        );
    }
}
