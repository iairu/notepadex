//! Menus that scroll when they don't fit on screen.
//!
//! egui keeps a popup on screen by moving it, but never shrinks it, so a
//! menu taller than the window ran off its bottom edge and its last entries
//! couldn't be reached. Windows menus scroll instead; these wrappers put a
//! menu's entries in a vertical scroll area capped at the room there is:
//!
//! - context menus and sub-menus may be moved up or down, so they get the
//!   whole height of the window;
//! - drop-down menus (a menu bar's, a button's) stay under their button, so
//!   they get the room below it.

use egui::{InnerResponse, IntoAtoms, Response, ScrollArea, Ui};

/// Gap kept between a menu and the window's edge.
const EDGE: f32 = 4.0;
/// A menu never gets shorter than this, however little room there is.
const MIN_HEIGHT: f32 = 48.0;

/// The tallest a menu's entries may be. `below` caps it at the room under
/// the menu's top edge instead of the window's height.
fn max_height(ui: &Ui, below: bool) -> f32 {
    let screen = ui.ctx().content_rect();
    let margin = ui.style().spacing.menu_margin;
    let height = if below {
        // the entries start at the top of the menu's (still empty) ui
        screen.bottom() - ui.min_rect().top().max(screen.top()) - f32::from(margin.bottom)
    } else {
        screen.height() - margin.sum().y
    };
    (height - 2.0 * EDGE).max(MIN_HEIGHT)
}

fn scroll<R>(ui: &mut Ui, below: bool, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
    let height = max_height(ui, below);
    // egui gives a new popup 400 points of height, and a scroll area takes
    // no more than it is given: every longer menu scrolled at half height
    ui.set_max_height(height);
    ScrollArea::vertical()
        .max_height(height)
        .auto_shrink([true, true])
        .show(ui, add_contents)
        .inner
}

/// Entries of a menu that may be moved anywhere on screen (a context menu,
/// a sub-menu): they scroll once they're taller than the window.
pub fn fit<R>(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
    scroll(ui, false, add_contents)
}

/// Entries of a drop-down menu that opens under its button: they scroll
/// once they reach the bottom of the window.
pub fn fit_below<R>(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
    scroll(ui, true, add_contents)
}

pub trait ResponseExt {
    /// [`Response::context_menu`] whose entries scroll when they don't fit.
    fn scroll_context_menu(&self, add_contents: impl FnOnce(&mut Ui)) -> Option<InnerResponse<()>>;
}

impl ResponseExt for Response {
    fn scroll_context_menu(&self, add_contents: impl FnOnce(&mut Ui)) -> Option<InnerResponse<()>> {
        self.context_menu(|ui| fit(ui, add_contents))
    }
}

pub trait UiExt {
    /// [`Ui::menu_button`] whose entries scroll when they don't fit: a
    /// sub-menu within the window's height, a drop-down within the room
    /// below its button.
    fn scroll_menu_button<'a, R>(
        &mut self,
        atoms: impl IntoAtoms<'a>,
        add_contents: impl FnOnce(&mut Ui) -> R,
    ) -> InnerResponse<Option<R>>;
}

impl UiExt for Ui {
    fn scroll_menu_button<'a, R>(
        &mut self,
        atoms: impl IntoAtoms<'a>,
        add_contents: impl FnOnce(&mut Ui) -> R,
    ) -> InnerResponse<Option<R>> {
        let below = !egui::containers::menu::is_in_menu(self);
        self.menu_button(atoms, |ui| scroll(ui, below, add_contents))
    }
}
