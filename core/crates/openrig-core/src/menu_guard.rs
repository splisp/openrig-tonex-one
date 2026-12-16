//! Open context menus behave like the system's (#41, ToneX One on Android): Back closes them, and
//! the tap or click that closes one by landing outside it does only that. egui on its own closes the
//! menu and also hands that tap to whatever is underneath, so closing a block's menu could select,
//! bypass or drag another block.
//!
//! [`OutsideTapGuard::filter`] runs on the raw input before egui sees it (eframe's
//! `raw_input_hook`): a press outside the open menu closes it and is dropped, together with
//! everything that touch or click does until it lets go. Presses inside the menu, or inside a
//! sub-menu or popup it opened, pass untouched.

use eframe::egui;
use egui::menu::BarState;

/// egui keeps every context menu under this id (`egui::menu::CONTEXT_MENU_ID_STR`, crate-private).
fn context_menu_id() -> egui::Id {
    egui::Id::new("__egui::context_menu")
}

/// A context menu (right-click, long press, [`crate::adaptive::open_context_menu`]) is open.
pub fn context_menu_open(ctx: &egui::Context) -> bool {
    BarState::load(ctx, context_menu_id()).is_some()
}

/// Closes the open context menu. `true` if one was open.
pub fn close_context_menu(ctx: &egui::Context) -> bool {
    let id = context_menu_id();
    let mut bar = BarState::load(ctx, id);
    if bar.is_none() {
        return false;
    }
    **bar = None;
    bar.store(ctx, id);
    ctx.request_repaint();
    true
}

/// What Back closes before the app gets it: an open context menu, else an open popup (a combo
/// box's list). `true` if it closed something.
pub fn close_menu_on_back(ctx: &egui::Context) -> bool {
    if close_context_menu(ctx) {
        return true;
    }
    if ctx.memory(|m| m.any_popup_open()) {
        ctx.memory_mut(|m| m.close_popup());
        ctx.request_repaint();
        return true;
    }
    false
}

/// `pos` is on a menu, a sub-menu or a popup (egui's foreground layers), as drawn last frame.
fn on_menu(ctx: &egui::Context, pos: egui::Pos2) -> bool {
    ctx.layer_id_at(pos).is_some_and(|l| matches!(l.order, egui::Order::Foreground | egui::Order::Tooltip | egui::Order::Debug))
}

/// Drops the press that closes a context menu from outside, and the rest of that gesture.
#[derive(Default)]
pub struct OutsideTapGuard {
    /// Inside a dropped gesture: its presses, releases and touches are dropped until it lets go.
    swallowing: bool,
}

impl OutsideTapGuard {
    pub fn filter(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        if !self.swallowing && context_menu_open(ctx) {
            let outside = raw.events.iter().any(|e| match e {
                egui::Event::PointerButton { pos, pressed: true, .. } => !on_menu(ctx, *pos),
                egui::Event::Touch { phase: egui::TouchPhase::Start, pos, .. } => !on_menu(ctx, *pos),
                _ => false,
            });
            if outside {
                close_context_menu(ctx);
                self.swallowing = true;
            }
        }
        if !self.swallowing {
            return;
        }
        let mut ended = false;
        raw.events.retain(|e| match e {
            egui::Event::PointerButton { pressed, .. } => {
                ended |= !*pressed;
                false
            }
            egui::Event::Touch { phase, .. } => {
                ended |= matches!(phase, egui::TouchPhase::End | egui::TouchPhase::Cancel);
                false
            }
            egui::Event::PointerGone => {
                ended = true;
                true
            }
            _ => true,
        });
        if ended {
            self.swallowing = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2, Rect};

    /// One frame: a button filling the screen with a context menu; returns whether it was clicked.
    fn frame(ctx: &egui::Context, guard: &mut OutsideTapGuard, events: Vec<egui::Event>, open_menu_at: Option<egui::Pos2>) -> bool {
        let mut raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0))), events, ..Default::default() };
        guard.filter(ctx, &mut raw);
        let mut clicked = false;
        let _ = ctx.run(raw, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let resp = ui.add_sized(ui.available_size(), egui::Button::new("block"));
                clicked = resp.clicked();
                if let Some(at) = open_menu_at {
                    crate::adaptive::open_context_menu(&resp, at);
                }
                resp.context_menu(|ui| {
                    let _ = ui.button("Bypass");
                    let _ = ui.button("Delete");
                });
            });
        });
        clicked
    }

    fn press(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }
    }

    #[test]
    fn a_tap_outside_an_open_menu_only_closes_it() {
        let ctx = egui::Context::default();
        let mut g = OutsideTapGuard::default();
        frame(&ctx, &mut g, vec![], Some(pos2(100.0, 100.0)));
        frame(&ctx, &mut g, vec![], None);
        assert!(context_menu_open(&ctx));
        // Far from the menu: closes it, and the button under the tap is not clicked.
        let at = pos2(600.0, 500.0);
        let clicked = frame(&ctx, &mut g, vec![egui::Event::PointerMoved(at), press(at, true)], None)
            | frame(&ctx, &mut g, vec![press(at, false)], None);
        assert!(!clicked, "the tap that closed the menu reached the block underneath");
        assert!(!context_menu_open(&ctx));
        // The next tap is a normal one again.
        let clicked = frame(&ctx, &mut g, vec![press(at, true)], None) | frame(&ctx, &mut g, vec![press(at, false)], None);
        assert!(clicked);
    }

    #[test]
    fn a_tap_inside_the_menu_still_works() {
        let ctx = egui::Context::default();
        let mut g = OutsideTapGuard::default();
        frame(&ctx, &mut g, vec![], Some(pos2(100.0, 100.0)));
        frame(&ctx, &mut g, vec![], None);
        // Just inside the menu's first entry: not dropped.
        let mut raw = egui::RawInput { events: vec![press(pos2(110.0, 110.0), true)], ..Default::default() };
        g.filter(&ctx, &mut raw);
        assert_eq!(raw.events.len(), 1);
        assert!(!g.swallowing);
    }

    #[test]
    fn back_closes_an_open_menu_first() {
        let ctx = egui::Context::default();
        let mut g = OutsideTapGuard::default();
        assert!(!close_menu_on_back(&ctx), "nothing open: Back goes to the app");
        frame(&ctx, &mut g, vec![], Some(pos2(100.0, 100.0)));
        assert!(close_menu_on_back(&ctx));
        assert!(!context_menu_open(&ctx));
    }
}
