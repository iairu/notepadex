//! The screens that people show. The hub keeps the squares of each as they
//! are now, and which of them everybody who looks at it still needs. So one
//! with a slow connection skips what has changed again meanwhile, instead
//! of falling behind, and somebody who comes later gets the whole screen.

use super::State;
use crate::wire::*;
use crate::{Cue, Pace};
use std::collections::{BTreeMap, VecDeque};

/// The most screens at once.
const MAX_SCREENS: usize = 4;
/// Squares are put together to messages of about this size: a voice does
/// not wait long for one of them.
const MESSAGE: usize = 32 << 10;

pub struct Screen {
    pub info: ScreenInfo,
    tiles: BTreeMap<u16, Vec<u8>>,
}

/// What somebody looks at.
#[derive(Default)]
pub struct Sees {
    whose: Option<PersonId>,
    /// The squares they do not have as they are now. The one that waits
    /// longest comes first.
    waiting: VecDeque<u16>,
    pace: Pace,
}

impl Sees {
    fn needs(&mut self, at: u16) {
        if !self.waiting.contains(&at) {
            self.waiting.push_back(at);
        }
    }
}

impl State {
    fn knows_screens(&self, id: PersonId) -> bool {
        let m = self.members.get(&id);
        m.is_some_and(|m| m.protocol >= WITH_SCREENS)
    }

    /// Somebody shows a screen, another one, or none any more.
    pub fn screen(&mut self, id: PersonId, screen: Option<ScreenInfo>) {
        let there = self.screens.contains_key(&id);
        let screen = screen.filter(ScreenInfo::is_sane);
        match screen {
            Some(_) if !there && self.screens.len() >= MAX_SCREENS => {
                return self.send(id, ToPeer::Screen(id, None));
            }
            Some(info) => {
                let tiles = BTreeMap::new();
                self.screens.insert(id, Screen { info, tiles });
            }
            None if !there => return,
            None => {
                self.screens.remove(&id);
            }
        }
        for m in self
            .members
            .values_mut()
            .filter(|m| m.sees.whose == Some(id))
        {
            m.sees.waiting.clear();
            if screen.is_none() {
                m.sees.whose = None;
            }
        }
        for to in self.members.keys().filter(|to| **to != id) {
            if self.knows_screens(*to) {
                self.send(*to, ToPeer::Screen(id, screen));
            }
        }
        if screen.is_some() {
            self.tell_wanted(id);
        }
    }

    fn tell_wanted(&self, id: PersonId) {
        let wanted = self.members.values().any(|m| m.sees.whose == Some(id));
        self.cue(id, ToPeer::Wanted(wanted), Cue::Wanted(wanted));
    }

    /// Tells the one who shows a screen, past their interface.
    fn cue(&self, id: PersonId, m: ToPeer, cue: Cue) {
        if id == HOST {
            self.ear.cue(cue);
        } else {
            self.send(id, m);
        }
    }

    /// What changed on somebody's screen.
    pub fn tiles(&mut self, id: PersonId, screen: u32, tiles: Vec<Tile>) {
        // (one that was sent just before the screen became another one is
        // answered as well: the sender counts)
        self.cue(id, ToPeer::Took, Cue::Took);
        let Some(s) = self.screens.get_mut(&id).filter(|s| s.info.id == screen) else {
            return;
        };
        let all = s.info.tiles();
        let mut new = Vec::new();
        for t in tiles {
            if u32::from(t.at) < all && t.data.len() <= MAX_TILE {
                new.push(t.at);
                s.tiles.insert(t.at, t.data);
            }
        }
        let mut to = Vec::new();
        for (who, m) in &mut self.members {
            if m.sees.whose == Some(id) {
                new.iter().for_each(|at| m.sees.needs(*at));
                to.push(*who);
            }
        }
        to.into_iter().for_each(|who| self.pass_on(who));
    }

    /// Somebody wants to see a screen, another one, or none any more.
    pub fn see(&mut self, id: PersonId, whose: Option<PersonId>) {
        let whose = whose.filter(|w| *w != id && self.screens.contains_key(w));
        let Some(m) = self.members.get_mut(&id) else {
            return;
        };
        let old = m.sees.whose;
        if old == whose {
            return;
        }
        m.sees.whose = whose;
        m.sees.waiting.clear();
        if let Some(s) = whose.and_then(|w| self.screens.get(&w)) {
            m.sees.waiting.extend(s.tiles.keys());
        }
        for w in [old, whose].into_iter().flatten() {
            self.tell_wanted(w);
        }
        self.pass_on(id);
    }

    /// Somebody has shown what they were sent.
    pub fn seen(&mut self, id: PersonId) {
        if let Some(m) = self.members.get_mut(&id) {
            m.sees.pace.arrived();
        }
        self.pass_on(id);
    }

    /// Sends somebody as much of what they need as their connection takes.
    fn pass_on(&mut self, id: PersonId) {
        let mut out = Vec::new();
        let Some(m) = self.members.get_mut(&id) else {
            return;
        };
        let Some((whose, s)) = m.sees.whose.and_then(|w| Some((w, self.screens.get(&w)?))) else {
            return;
        };
        while !m.sees.waiting.is_empty() && m.sees.pace.room() > 0 {
            let (mut some, mut size) = (Vec::new(), 0);
            while size < MESSAGE {
                let Some(at) = m.sees.waiting.pop_front() else {
                    break;
                };
                if let Some(data) = s.tiles.get(&at).cloned() {
                    size += data.len();
                    some.push(Tile { at, data });
                }
            }
            if some.is_empty() {
                break;
            }
            m.sees.pace.sent(size);
            out.push(ToPeer::Tiles(whose, s.info.id, some));
        }
        out.into_iter().for_each(|m| self.send(id, m));
    }

    /// Somebody left, or their connection is gone.
    pub fn no_screens(&mut self, id: PersonId) {
        self.screen(id, None);
        if let Some(m) = self.members.get_mut(&id) {
            let whose = std::mem::take(&mut m.sees).whose;
            if let Some(w) = whose {
                self.tell_wanted(w);
            }
        }
    }
}
