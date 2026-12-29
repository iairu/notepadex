//! NotepadEX: which key each place on the keyboard gave when it went down.

use egui::{Event, Key};

/// The keys that are held, by their place on the keyboard (`P`).
///
/// A key is named after the character it gives, and that depends on Shift and
/// AltGr: `/` pressed with Shift is [`Key::Questionmark`], and released after
/// Shift it is [`Key::Slash`]. egui would hold the question mark down until the
/// window loses the focus. So the key that goes up is the one that went down.
pub struct HeldKeys<P>(Vec<(P, Key)>);

impl<P> Default for HeldKeys<P> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<P: PartialEq> HeldKeys<P> {
    /// The key at `place` went down or up, and `events` is what egui is told
    /// of it.
    pub fn settle(&mut self, place: P, pressed: bool, events: &mut Vec<Event>) {
        let at = self.0.iter().position(|(p, _)| *p == place);
        let before = at.map(|at| self.0.swap_remove(at).1);
        let told = events.iter().position(|e| matches!(e, Event::Key { .. }));
        let Some(told) = told else {
            // (Ctrl+C and the like are no key, and no longer the one held)
            if let Some(key) = before {
                events.insert(0, up(key, None, egui::Modifiers::NONE));
            }
            return;
        };
        let Event::Key {
            key,
            physical_key,
            modifiers,
            ..
        } = &mut events[told]
        else {
            return;
        };
        if !pressed {
            *key = before.unwrap_or(*key);
            return;
        }
        let (now, physical, modifiers) = (*key, *physical_key, *modifiers);
        self.0.push((place, now));
        // it repeats, and Shift was pressed or released meanwhile
        if let Some(key) = before.filter(|key| *key != now) {
            events.insert(told, up(key, physical, modifiers));
        }
    }

    /// The window lost the focus: egui forgets the keys as well.
    pub fn clear(&mut self) {
        self.0.clear();
    }
}

fn up(key: Key, physical_key: Option<Key>, modifiers: egui::Modifiers) -> Event {
    Event::Key {
        key,
        physical_key,
        pressed: false,
        repeat: false,
        modifiers,
    }
}
