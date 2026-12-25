//! Small UI helpers shared by the extra Linux tools ported from the fork.
use super::{ACCENT, BG, FIELD, LINE, MUTED, TEXT};
use eframe::egui::{
    Button, ComboBox, CursorIcon, Direction, FontFamily, FontId, Layout, Response, RichText,
    Sense, Stroke, StrokeKind, Ui, UiBuilder, Widget, vec2,
};

pub fn compact(ui: &Ui) -> bool {
    ui.available_width() < 560.
}

pub fn green() -> eframe::egui::Color32 {
    ACCENT
}

pub fn font(px: f32, bold: bool) -> FontId {
    FontId::new(
        px,
        if bold {
            FontFamily::Name("bold".into())
        } else {
            FontFamily::Proportional
        },
    )
}

pub fn place(ui: &mut Ui, r: eframe::egui::Rect, w: impl Widget) -> Response {
    ui.new_child(
        UiBuilder::new()
            .max_rect(r)
            .layout(Layout::centered_and_justified(Direction::TopDown)),
    )
    .add(w)
}

pub fn hint(ui: &mut Ui, s: &str) {
    ui.add_space(if compact(ui) { 5. } else { 8. });
    ui.add(
        eframe::egui::Label::new(
            RichText::new(s)
                .color(MUTED)
                .size(if compact(ui) { 12. } else { 13. }),
        )
        .wrap(),
    );
}

pub fn primary(ui: &mut Ui, label: &str) -> bool {
    let h = if compact(ui) { 34. } else { 42. };
    let text = RichText::new(label).font(font(14., true)).color(BG);
    ui.add_sized(
        vec2(ui.available_width(), h),
        Button::new(text).fill(ACCENT).stroke(Stroke::NONE),
    )
    .clicked()
}

pub fn action_cell(ui: &mut Ui, label: &str, _primary: bool) -> bool {
    let h = if compact(ui) { 34. } else { 42. };
    let text = RichText::new(label).font(font(13., true)).color(TEXT);
    ui.add_sized(
        vec2(ui.available_width(), h),
        Button::new(text).fill(FIELD).stroke(Stroke::new(1.0_f32, LINE)),
    )
    .clicked()
}

pub fn choose(ui: &mut Ui, id: &str, label: &str, v: &mut String, choices: &[(String, String)]) {
    if choices.is_empty() {
        return;
    }
    if !label.is_empty() {
        ui.label(RichText::new(label).font(font(13., true)));
    }
    let current = choices
        .iter()
        .find(|(key, _)| key == v)
        .map(|(_, name)| name.clone())
        .unwrap_or_default();
    ComboBox::from_id_salt(id)
        .width(ui.available_width())
        .selected_text(current)
        .show_ui(ui, |ui| {
            for (key, name) in choices {
                if ui.selectable_label(v == key, name).clicked() {
                    *v = key.clone();
                }
            }
        });
}

pub fn switch(ui: &mut Ui, value: &mut bool, label: &str) -> bool {
    ui.checkbox(value, label).changed()
}

pub fn choice(ui: &mut Ui, rect: eframe::egui::Rect, label: &str, active: bool) -> Response {
    let id = ui.id().with((
        "extra-choice",
        rect.left() as i32,
        rect.top() as i32,
        label,
    ));
    let resp = ui.interact(rect, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    let fill = if active {
        ACCENT
    } else if resp.hovered() {
        LINE
    } else {
        FIELD
    };
    let stroke = if active {
        Stroke::new(1.0_f32, ACCENT)
    } else {
        Stroke::new(1.0_f32, LINE)
    };
    let ink = if active { BG } else { TEXT };
    let p = ui.painter();
    p.rect_filled(rect, 10, fill);
    p.rect_stroke(rect, 10, stroke, StrokeKind::Inside);
    let galley = p.layout_no_wrap(label.to_owned(), font(if compact(ui) { 12. } else { 13. }, true), ink);
    let pos = rect.center() - galley.size() / 2.;
    ui.painter()
        .with_clip_rect(rect.shrink(4.).intersect(ui.clip_rect()))
        .galley(pos, galley, ink);
    resp
}
