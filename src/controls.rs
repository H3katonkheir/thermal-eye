//! Things to click. Each can also be reached with Tab and pressed with Space or
//! Enter, shows when it has the focus, and has a name for screen readers.

use eframe::egui::{Align2, AsIdSalt, Color32, Id, Rect, Response, Role, Sense, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2};

use crate::theme::*;

/// A clickable area. `on` is given for things that are either on or off.
pub fn press(ui: &Ui, rect: Rect, id: Id, role: Role, name: &str, on: Option<bool>) -> Response {
    let response = ui.interact(rect, id, Sense::click());
    describe(&response, role, name, on);
    response
}

pub fn describe(response: &Response, role: Role, name: &str, on: Option<bool>) {
    response.widget_info(|| match on {
        Some(on) => WidgetInfo::selected(role, true, on, name),
        None => WidgetInfo::labeled(role, true, name),
    });
}

/// Gives screen readers the words for something that is only drawn.
pub fn read_out(ui: &Ui, rect: Rect, id: impl AsIdSalt, words: &str) {
    describe(&ui.interact(rect, ui.scope_id().with(("words", id)), Sense::hover()), Role::Label, words, None);
}

/// Outlines a control reached with the keyboard, and scrolls it into view. Drawn
/// last, over the control.
pub fn focus_ring(ui: &Ui, response: &Response, rect: Rect, radius: f32) {
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    if response.has_focus() {
        ui.painter().rect_stroke(rect, radius, Stroke::new(1.5, TEXT), StrokeKind::Inside);
    }
}

/// Shows help over an area. Clicks still reach whatever is underneath.
pub fn explain(ui: &Ui, rect: Rect, id: impl AsIdSalt, help: &str) {
    ui.interact(rect, ui.scope_id().with(("help", id)), Sense::hover()).on_hover_text(help);
}

fn fill(ui: &Ui, rect: Rect, radius: f32, response: &Response, on: bool) {
    let color = match (on, response.hovered()) {
        (true, false) => RAISED,
        (true, true) => RAISED_HOVER,
        (false, true) => HOVER,
        (false, false) => return,
    };
    ui.painter().rect_filled(rect, radius, color);
}

/// An icon with its meaning in a tooltip. `on` is given for toggles.
pub fn icon_button(ui: &Ui, rect: Rect, icon: char, size: f32, on: Option<bool>, tip: &str) -> bool {
    let response = press(ui, rect, ui.scope_id().with(("icon", icon, tip)), Role::Button, tip, on).on_hover_text(tip);
    let lit = on == Some(true);
    fill(ui, rect, 5.0, &response, lit);
    let color = if lit || response.hovered() { TEXT } else { MUTED };
    glyph(ui.painter(), rect.center(), icon, size, color);
    focus_ring(ui, &response, rect, 5.0);
    response.clicked()
}

/// Minimise or close, drawn the way Windows draws them: flush with the corner.
pub fn caption_button(ui: &Ui, rect: Rect, icon: char, tip: &str) -> bool {
    let response = press(ui, rect, ui.scope_id().with(("caption", icon)), Role::Button, tip, None).on_hover_text(tip);
    if response.hovered() {
        ui.painter().rect_filled(rect, 0.0, if icon == icon::CLOSE { CLOSE_HOVER } else { RAISED });
    }
    glyph(ui.painter(), rect.center(), icon, 10.0, if response.hovered() { Color32::WHITE } else { MUTED });
    focus_ring(ui, &response, rect, 0.0);
    response.clicked()
}

pub fn button(ui: &Ui, rect: Rect, text: &str) -> bool {
    let response = press(ui, rect, ui.scope_id().with(("button", text)), Role::Button, text, None);
    let color = if response.hovered() { RAISED_HOVER } else { RAISED };
    ui.painter().rect_filled(rect, 5.0, color);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, strong(SMALL), TEXT);
    focus_ring(ui, &response, rect, 5.0);
    response.clicked()
}

/// One of a row of options where the chosen one is lit.
pub fn segment(ui: &Ui, rect: Rect, text: &str, selected: bool) -> bool {
    let response = press(ui, rect, ui.scope_id().with(("segment", text)), Role::RadioButton, text, Some(selected));
    fill(ui, rect, 5.0, &response, selected);
    let color = if selected || response.hovered() { TEXT } else { MUTED };
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, strong(SMALL), color);
    focus_ring(ui, &response, rect, 5.0);
    response.clicked()
}

/// The back of a button that stays lit while on, and the colour for what goes on it.
pub fn toggle_button(ui: &Ui, rect: Rect, name: &str, on: bool) -> (Response, Color32) {
    let response = press(ui, rect, ui.scope_id().with(("toggle", name)), Role::CheckBox, name, Some(on));
    fill(ui, rect, 5.0, &response, on);
    focus_ring(ui, &response, rect, 5.0);
    let color = if on || response.hovered() { TEXT } else { MUTED };
    (response, color)
}

/// Something shown or left out, ticked when shown.
pub fn check_chip(ui: &Ui, rect: Rect, text: &str, on: bool) -> Response {
    let response = press(ui, rect, ui.scope_id().with(("chip", text)), Role::CheckBox, text, Some(on));
    fill(ui, rect, 5.0, &response, on);
    let painter = ui.painter();
    if on {
        glyph(painter, pos2(rect.left() + 14.0, rect.center().y), icon::CHECK, 9.0, TEXT);
        painter.text(rect.right_center() - vec2(10.0, 0.0), Align2::RIGHT_CENTER, text, strong(SMALL), TEXT);
    } else {
        painter.rect_stroke(rect, 5.0, Stroke::new(1.0, RAISED), StrokeKind::Inside);
        painter.text(rect.center(), Align2::CENTER_CENTER, text, strong(SMALL), MUTED);
    }
    focus_ring(ui, &response, rect, 5.0);
    response
}

/// A Windows 11 style switch. Only the drawing: the row it sits on takes the clicks.
pub fn switch(ui: &Ui, rect: Rect, on: bool, hovered: bool) {
    let painter = ui.painter();
    let round = rect.height() / 2.0;
    let knob = vec2(rect.width() / 2.0 - round, 0.0);
    if on {
        painter.rect_filled(rect, round, if hovered { TEXT } else { SOFT });
        painter.circle_filled(rect.center() + knob, round - 4.0, SURFACE);
    } else {
        painter.rect_stroke(rect, round, Stroke::new(1.0, EDGE), StrokeKind::Inside);
        painter.circle_filled(rect.center() - knob, round - 4.5, if hovered { TEXT } else { MUTED });
    }
}
