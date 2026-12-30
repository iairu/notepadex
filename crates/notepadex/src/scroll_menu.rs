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
//!
//! Sub-menus also open beside their menu, never over it. egui moves one to
//! the left only when it fits there without being moved up as well: at the
//! right edge of the window, any other covered the menu it came from.

use egui::containers::menu::{self, MenuConfig, MenuState, SubMenu, SubMenuButton};
use egui::{pos2, vec2, AreaState, Frame, Id, InnerResponse, IntoAtoms, Pos2, Rect, Response};
use egui::{ScrollArea, Ui, Vec2};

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

/// Where a sub-menu of `size` goes, and whether that is to the left of its
/// menu: beside `parent`, level with the entry `item` or as far above that as
/// it takes to fit in `screen`. It opens to the right unless there is no room,
/// or its menu itself opened to the left of another one (`leftward`), which
/// it would cover. With room on neither side it takes the wider one.
fn beside(
    parent: Rect,
    item: Rect,
    size: Vec2,
    screen: Rect,
    gap: f32,
    leftward: bool,
) -> (Pos2, bool) {
    let right = parent.right() + gap;
    let left = parent.left() - gap - size.x;
    let fits_right = right + size.x <= screen.right();
    let fits_left = left >= screen.left();
    let to_left = match (fits_left, fits_right) {
        (true, true) => leftward,
        (false, false) => parent.left() - screen.left() > screen.right() - parent.right(),
        (fits_left, _) => fits_left,
    };
    let x = if to_left { left } else { right };
    let within = |v: f32, min: f32, max: f32| v.min(max).max(min);
    let x = within(x, screen.left(), screen.right() - size.x);
    let y = within(item.top(), screen.top(), screen.bottom() - size.y);
    (pos2(x, y), to_left)
}

/// Where the sub-menu `id` was last put: to the left of its menu?
fn side_id(id: Id) -> Id {
    id.with("opens_left")
}

/// `button`, an entry of a menu, as the anchor that makes egui put its
/// sub-menu where [`beside`] says. (egui's sub-menus take no other place than
/// the right of the rectangle they belong to, if they fit there.)
fn anchor(ui: &Ui, button: &Response) -> Response {
    let mut anchor = button.clone();
    let ctx = ui.ctx();
    let id = SubMenu::id_from_widget_id(button.id);
    // not known before its first, invisible frame
    let Some(size) = AreaState::load(ctx, id).and_then(|a| a.size) else {
        return anchor;
    };
    // what SubMenu::show adds to the rectangle
    let margin = Frame::menu(ui.style()).total_margin().sum() / 2.0;
    let gap = MenuConfig::find(ui).submenu_gap;

    let menu = MenuState::from_ui(ui, |_, stack| stack.unique_id);
    let item = button.interact_rect.expand2(margin);
    let parent = AreaState::load(ctx, menu)
        .filter(|a| a.size.is_some())
        .map_or(item, |a| a.rect());
    let leftward = ctx.data(|d| d.get_temp(side_id(menu)).unwrap_or(false));
    // (a point less, so that rounding never makes it "not fit")
    let screen = ctx.content_rect().shrink(1.0);
    let (at, to_left) = beside(parent, item, size, screen, gap, leftward);
    ctx.data_mut(|d| d.insert_temp(side_id(id), to_left));

    anchor.interact_rect = Rect::from_min_size(
        at + vec2(-gap - margin.x, margin.y),
        vec2(0.0, button.interact_rect.height()),
    );
    anchor
}

/// [`SubMenuButton::ui`], with the sub-menu beside its menu.
fn sub_menu<'a, R>(
    ui: &mut Ui,
    atoms: impl IntoAtoms<'a>,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> InnerResponse<Option<R>> {
    let id = SubMenu::id_from_widget_id(ui.next_auto_id());
    let open = MenuState::from_ui(ui, |state, _| state.open_item == Some(id));
    let inactive = ui.visuals().widgets.inactive;
    if open {
        ui.visuals_mut().widgets.inactive = ui.visuals().widgets.open;
    }
    let button = ui.add(SubMenuButton::new(atoms).button);
    crate::menu_bar::sub_menu_button(&button);
    ui.visuals_mut().widgets.inactive = inactive;
    let shown = SubMenu::new().show(ui, &anchor(ui, &button), |ui| {
        let layer = ui.layer_id();
        crate::menu_bar::in_sub_menu(layer, button.id, || scroll(ui, false, add_contents))
    });
    InnerResponse::new(shown.map(|s| s.inner), button)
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
    /// below its button. A sub-menu never covers the menu it opens from if
    /// there is room beside it, so use this for every one.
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
        if menu::is_in_menu(self) {
            return sub_menu(self, atoms, add_contents);
        }
        let shown = self.menu_button(atoms, |ui| {
            crate::menu_bar::in_menu(ui.layer_id());
            scroll(ui, true, add_contents)
        });
        crate::menu_bar::drawn(self, &shown.response, shown.inner.is_some());
        shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Context, Event, RawInput};

    const SCREEN: Rect = Rect {
        min: pos2(0.0, 0.0),
        max: pos2(800.0, 600.0),
    };

    /// The areas of a menu at `x`, of its sub-menu with `entries` entries and
    /// of a sub-menu in that, with the pointer on the entries that open them.
    fn open(x: f32, entries: usize) -> [Rect; 3] {
        let ctx = Context::default();
        let mut found = [Rect::NOTHING; 3];
        let mut buttons = [Rect::NOTHING; 2];
        for frame in 0..24 {
            let mut input = RawInput {
                screen_rect: Some(SCREEN),
                time: Some(frame as f64 * 0.1),
                ..Default::default()
            };
            let on = buttons[usize::from(frame >= 12)];
            if on.is_positive() {
                input.events.push(Event::PointerMoved(on.center()));
            }
            let mut out = ctx.run_ui(input, |ui| {
                let root = Id::unique("root");
                egui::Popup::new(root, ui.ctx().clone(), pos2(x, 300.0), ui.layer_id())
                    .kind(egui::PopupKind::Menu)
                    .layout(egui::Layout::top_down_justified(egui::Align::Min))
                    .open(true)
                    .show(|ui| {
                        let _ = ui.button("An entry of the menu");
                        let sub = ui.scroll_menu_button("More", |ui| {
                            let deep = ui.scroll_menu_button("Deeper", |ui| {
                                let _ = ui.button("The last");
                            });
                            buttons[1] = deep.response.rect;
                            let id = SubMenu::id_from_widget_id(deep.response.id);
                            if let Some(a) = AreaState::load(ui.ctx(), id) {
                                found[2] = a.rect();
                            }
                            for i in 0..entries {
                                let _ = ui.button(format!("Entry {i}"));
                            }
                        });
                        buttons[0] = sub.response.rect;
                        let id = SubMenu::id_from_widget_id(sub.response.id);
                        if let Some(a) = AreaState::load(ui.ctx(), id) {
                            found[1] = a.rect();
                        }
                    });
                if let Some(a) = AreaState::load(ui.ctx(), root) {
                    found[0] = a.rect();
                }
            });
            out.textures_delta.clear();
        }
        found
    }

    #[test]
    fn sub_menus_open_beside_their_menu() {
        // 25 entries: too many to hang down from their entry or up from it
        for entries in [2, 25, 100] {
            let [menu, sub, deep] = open(100.0, entries);
            assert!(sub.left() >= menu.right(), "{entries}: {menu} {sub}");
            assert!(deep.left() >= sub.right(), "{entries}: {sub} {deep}");

            let [menu, sub, deep] = open(790.0, entries);
            assert!(sub.right() <= menu.left(), "{entries}: {menu} {sub}");
            // not back over the first menu
            assert!(deep.right() <= sub.left(), "{entries}: {sub} {deep}");
            for r in [menu, sub, deep] {
                assert!(SCREEN.contains_rect(r), "{entries}: {r}");
            }
        }
    }

    #[test]
    fn a_sub_menu_takes_the_wider_side_when_neither_has_room() {
        let size = vec2(500.0, 100.0);
        let at = |left: f32| {
            let parent = Rect::from_min_size(pos2(left, 10.0), vec2(200.0, 80.0));
            beside(parent, parent, size, SCREEN, 2.0, false)
        };
        assert_eq!(at(320.0), (pos2(0.0, 10.0), true));
        assert_eq!(at(280.0), (pos2(300.0, 10.0), false));
    }
}
