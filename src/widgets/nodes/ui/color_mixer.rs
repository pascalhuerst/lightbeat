use egui::{self, Ui};

use crate::color::{ColorConvert, Hsv, Rgb};
use crate::engine::nodes::ui::color_mixer::{ColorMixerDisplay, Line, MixerConfig, MixerMode};
use crate::engine::types::*;
use crate::theme;
use crate::widgets::nodes::node::{Detail, NodeLayout, NodeWidget, node_identity, with_display};
use crate::widgets::nodes::types::UiPortDef;

/// Room around the picture, the height of the brightness strip and of a row
/// of numbers, the gap between the parts, the least height the plane keeps
/// before rows of numbers are added, and the width of a row's caption: all at
/// zoom 1.
const PADDING: f32 = 6.0;
const STRIP_HEIGHT: f32 = 14.0;
const ROW_HEIGHT: f32 = 18.0;
const GAP: f32 = 5.0;
const PLANE_MIN_HEIGHT: f32 = 56.0;
const CAPTION_WIDTH: f32 = 30.0;

/// The rows of numbers under the plane, in the order they appear as the node
/// grows.
#[derive(Clone, Copy)]
enum Row {
    Rgb,
    Hsv,
    Hex,
}

const ROWS: [Row; 3] = [Row::Rgb, Row::Hsv, Row::Hex];

/// How many rows of numbers fit under a plane of its least height.
fn rows_that_fit(height: f32, zoom: f32) -> usize {
    let fixed = (2.0 * PADDING + PLANE_MIN_HEIGHT + GAP + STRIP_HEIGHT) * zoom;
    (((height - fixed) / ((ROW_HEIGHT + GAP) * zoom)).floor().max(0.0) as usize).min(ROWS.len())
}

/// Hue steps the plane is drawn with; the colors between them are blended.
const HUE_STEPS: usize = 24;

/// How near the pointer has to be to an end of the fade's line to take it,
/// at zoom 1.
const END_REACH: f32 = 9.0;

/// What a press on the plane has hold of.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Grab {
    /// The color, as a plain press does; a fade goes away.
    Pick,
    /// A new line, from where Ctrl was pressed.
    Draw,
    /// An end of the line there is.
    Start,
    End,
}

/// Where hue `h` and saturation `s` are on the plane.
fn plane_pos(plane: egui::Rect, h: f32, s: f32) -> egui::Pos2 {
    egui::pos2(egui::lerp(plane.left()..=plane.right(), h), egui::lerp(plane.top()..=plane.bottom(), 1.0 - s))
}

/// What a press at `at` takes: Ctrl starts a new line, a press on an end of
/// the line moves that end (the far end first, where both are close), and
/// anything else picks a color.
fn grab_for(ctrl: bool, line: Option<Line>, at: egui::Pos2, plane: egui::Rect, reach: f32) -> Grab {
    if ctrl {
        return Grab::Draw;
    }
    match line {
        Some(l) if plane_pos(plane, l[2], l[3]).distance(at) <= reach => Grab::End,
        Some(l) if plane_pos(plane, l[0], l[1]).distance(at) <= reach => Grab::Start,
        _ => Grab::Pick,
    }
}

/// A line too short to be a fade: a Ctrl+click that was not dragged.
fn is_a_point(line: Line) -> bool {
    (line[0] - line[2]).abs() < 0.01 && (line[1] - line[3]).abs() < 0.01
}

pub struct ColorMixerWidget {
    id: NodeId,
    shared: SharedState,
    name: String,
    mode: MixerMode,
    values: [f32; 3],
    /// Where the plane's marker stands. A color alone does not say: white has
    /// no hue and black neither hue nor saturation, so the marker would jump
    /// to a corner whenever the color passes through them.
    held: Hsv,
    /// Until when (egui time) the marker is not taken from the color: the
    /// engine's copy of it lags a frame or two behind a drag.
    settle_until: f64,
    /// The hex field's text while it is being typed, which is not a color yet.
    hex: Option<String>,
    /// The line of a fade; its start follows the marker.
    line: Option<Line>,
    /// The engine's copy of it, taken over once a drag has settled.
    engine_line: Option<Line>,
    grab: Option<Grab>,
}

fn to_color32(c: Rgb) -> egui::Color32 {
    let (r, g, b) = c.to_u8();
    egui::Color32::from_rgb(r, g, b)
}

fn close(a: Rgb, b: Rgb) -> bool {
    (a.r - b.r).abs() < 0.004 && (a.g - b.g).abs() < 0.004 && (a.b - b.b).abs() < 0.004
}

/// The marker's place for the color `c`: where it was held, as long as that
/// still is this color, else what the color itself says.
fn marker_for(held: Hsv, c: Rgb) -> Hsv {
    if close(held.to_rgb(), c) { held } else { c.to_hsv() }
}

fn hex_of(c: Rgb) -> String {
    let (r, g, b) = c.to_u8();
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// "#RRGGBB" or "#RGB", with or without the "#".
fn parse_hex(text: &str) -> Option<Rgb> {
    let digits = text.trim().trim_start_matches('#');
    if !digits.is_ascii() {
        return None;
    }
    let byte = |s: &str| u8::from_str_radix(s, 16).ok().map(|b| f32::from(b) / 255.0);
    match digits.len() {
        6 => Some(Rgb::new(byte(&digits[0..2])?, byte(&digits[2..4])?, byte(&digits[4..6])?)),
        3 => {
            let twice = |i: usize| byte(&digits[i..=i].repeat(2));
            Some(Rgb::new(twice(0)?, twice(1)?, twice(2)?))
        }
        _ => None,
    }
}

/// A rectangle filled with colors blended between the columns of `top` and
/// `bottom`, which are spread evenly from left to right.
fn blended_rect(painter: &egui::Painter, rect: egui::Rect, top: &[egui::Color32], bottom: &[egui::Color32]) {
    let mut mesh = egui::Mesh::default();
    let last = top.len().saturating_sub(1).max(1) as f32;
    for (i, (t, b)) in top.iter().zip(bottom).enumerate() {
        let x = egui::lerp(rect.left()..=rect.right(), i as f32 / last);
        mesh.colored_vertex(egui::pos2(x, rect.top()), *t);
        mesh.colored_vertex(egui::pos2(x, rect.bottom()), *b);
    }
    for column in 0..top.len().min(bottom.len()).saturating_sub(1) as u32 {
        let v = column * 2;
        mesh.add_triangle(v, v + 1, v + 2);
        mesh.add_triangle(v + 1, v + 2, v + 3);
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// Where in `rect` the pointer holds a control, as 0..1 from the left and
/// from the top.
fn held_at(response: &egui::Response, rect: egui::Rect) -> Option<(f32, f32)> {
    if !(response.dragged() || response.is_pointer_button_down_on()) {
        return None;
    }
    let pos = response.interact_pointer_pos()?;
    Some((
        ((pos.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0),
        ((pos.y - rect.top()) / rect.height().max(1.0)).clamp(0.0, 1.0),
    ))
}

impl ColorMixerWidget {
    pub fn new(id: NodeId, shared: SharedState) -> Self {
        Self {
            id,
            shared,
            name: String::new(),
            mode: MixerMode::Rgb,
            values: [1.0; 3],
            held: Hsv::new(0.0, 0.0, 1.0),
            settle_until: 0.0,
            hex: None,
            line: None,
            engine_line: None,
            grab: None,
        }
    }

    fn sync_from_display(&mut self) {
        with_display::<ColorMixerDisplay, _>(&self.shared, |d| {
            self.name = d.name.clone();
            self.mode = d.mode;
            self.values = d.values;
            self.engine_line = d.line;
        });
    }

    fn push_config(&self) {
        let mut s = self.shared.lock();
        // The line starts where the marker is, wherever it was moved from.
        let line = self.line.map(|l| [self.held.h, self.held.s, l[2], l[3]]);
        s.pending_config = Some(MixerConfig::new(&self.name, self.mode, self.values, line).to_value());
    }

    fn color(&self) -> Rgb {
        self.mode.to_rgb(self.values)
    }

    fn set_color(&mut self, c: Rgb) {
        self.values = self.mode.sliders_for(c);
    }

    /// The marker moved (plane, strip or the HSV numbers): the color follows.
    fn set_held(&mut self, held: Hsv, now: f64) {
        self.held = held;
        self.set_color(held.to_rgb());
        self.settle_until = now + 0.2;
    }

    /// The plane: hue across, saturation from full at the top to none at the
    /// bottom. A plain press picks a color; Ctrl and a drag draws the line of
    /// a fade from the color to where the pointer is let go, and its ends can
    /// be moved afterwards.
    fn show_plane(&mut self, ui: &mut Ui, plane: egui::Rect, zoom: f32, now: f64) -> bool {
        let response = ui
            .interact(plane, ui.id().with(("mixer_plane", self.id.0)), egui::Sense::click_and_drag())
            .on_hover_text("Click or drag to pick a color. Ctrl+drag draws a fade to a second color.");
        let pointer = held_at(&response, plane);
        let mut changed = false;
        match pointer {
            Some((x, y)) => {
                let (h, s) = (x, 1.0 - y);
                let first = self.grab.is_none();
                let grab = *self.grab.get_or_insert_with(|| {
                    let line = self.line.map(|l| [self.held.h, self.held.s, l[2], l[3]]);
                    let ctrl = ui.input(|i| i.modifiers.command);
                    grab_for(ctrl, line, plane_pos(plane, h, s), plane, END_REACH * zoom)
                });
                match grab {
                    Grab::Pick => {
                        self.line = None;
                        self.set_held(Hsv::new(h, s, self.held.v), now);
                    }
                    Grab::Draw if first => {
                        self.set_held(Hsv::new(h, s, self.held.v), now);
                        self.line = Some([h, s, h, s]);
                    }
                    Grab::Draw | Grab::End => {
                        if let Some(line) = &mut self.line {
                            (line[2], line[3]) = (h, s);
                        }
                        self.settle_until = now + 0.2;
                    }
                    Grab::Start => self.set_held(Hsv::new(h, s, self.held.v), now),
                }
                changed = true;
            }
            None => {
                if self.grab.take() == Some(Grab::Draw) && self.line.is_some_and(is_a_point) {
                    self.line = None;
                    self.settle_until = now + 0.2;
                    changed = true;
                }
            }
        }
        let painter = ui.painter().with_clip_rect(plane.intersect(ui.clip_rect()));
        // Drawn at full brightness, so a color can be found while it is dark.
        let hues: Vec<egui::Color32> = (0..=HUE_STEPS)
            .map(|i| to_color32(Hsv::new(i as f32 / HUE_STEPS as f32, 1.0, 1.0).to_rgb()))
            .collect();
        let white = vec![to_color32(Rgb::WHITE); hues.len()];
        blended_rect(&painter, plane, &hues, &white);
        let at = plane_pos(plane, self.held.h, self.held.s);
        if let Some(line) = self.line {
            // The fade: from the marker to a square at its other end.
            let end = plane_pos(plane, line[2], line[3]);
            painter.line_segment([at, end], egui::Stroke::new(4.0 * zoom, theme::BG_DEEP));
            painter.line_segment([at, end], egui::Stroke::new(1.5 * zoom, theme::TEXT_BRIGHT));
            let square = egui::Rect::from_center_size(end, egui::Vec2::splat(9.0 * zoom));
            painter.rect_stroke(square, 0.0, egui::Stroke::new(3.0 * zoom, theme::BG_DEEP), egui::StrokeKind::Middle);
            painter.rect_stroke(square, 0.0, egui::Stroke::new(1.5 * zoom, theme::TEXT_BRIGHT), egui::StrokeKind::Middle);
        }
        painter.circle_stroke(at, 5.0 * zoom, egui::Stroke::new(3.0 * zoom, theme::BG_DEEP));
        painter.circle_stroke(at, 5.0 * zoom, egui::Stroke::new(1.5 * zoom, theme::TEXT_BRIGHT));
        changed
    }

    /// The color as it is, and next to it the strip that sets its brightness.
    fn show_strip(&mut self, ui: &mut Ui, row: egui::Rect, zoom: f32, now: f64) -> bool {
        let swatch = egui::Rect::from_min_size(row.min, egui::vec2((CAPTION_WIDTH * zoom).min(row.width() / 3.0), row.height()));
        let strip = egui::Rect::from_min_max(egui::pos2(swatch.right() + GAP * zoom, row.top()), row.max);
        let response = ui.interact(strip, ui.id().with(("mixer_value", self.id.0)), egui::Sense::click_and_drag());
        let picked = held_at(&response, strip).map(|(x, _)| Hsv::new(self.held.h, self.held.s, x));
        if let Some(held) = picked {
            self.set_held(held, now);
        }
        let painter = ui.painter();
        let border = egui::Stroke::new(1.0 * zoom, theme::BG_HIGH);
        painter.rect_filled(swatch, 2.0 * zoom, to_color32(self.color()));
        painter.rect_stroke(swatch, 2.0 * zoom, border, egui::StrokeKind::Inside);
        let ends = [to_color32(Rgb::BLACK), to_color32(Hsv::new(self.held.h, self.held.s, 1.0).to_rgb())];
        blended_rect(painter, strip, &ends, &ends);
        painter.rect_stroke(strip, 0.0, border, egui::StrokeKind::Inside);
        let x = egui::lerp(strip.left()..=strip.right(), self.held.v);
        painter.vline(x, strip.y_range(), egui::Stroke::new(4.0 * zoom, theme::BG_DEEP));
        painter.vline(x, strip.y_range(), egui::Stroke::new(1.5 * zoom, theme::TEXT_BRIGHT));
        picked.is_some()
    }

    /// One row of numbers: its caption, then three values or the hex field.
    fn show_row(&mut self, ui: &mut Ui, row: Row, rect: egui::Rect, zoom: f32, now: f64) -> bool {
        let layout = egui::Layout::left_to_right(egui::Align::Center);
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout));
        let ui = &mut ui;
        let caption = match row {
            Row::Rgb => "RGB",
            Row::Hsv => "HSV",
            Row::Hex => "Hex",
        };
        ui.add_sized([CAPTION_WIDTH * zoom, rect.height()], egui::Label::new(egui::RichText::new(caption).color(theme::TEXT_DIM)).truncate());
        ui.add_space((GAP * zoom - ui.spacing().item_spacing.x).max(0.0));
        let gap = ui.spacing().item_spacing.x;
        let third = ((ui.available_width() - 2.0 * gap) / 3.0).max(1.0);
        // Three numbers shown as 0..`full`, kept as 0..1.
        let numbers = |ui: &mut Ui, values: &mut [f32; 3], scales: [(f32, &str, &str); 3]| {
            let mut changed = false;
            for (v, (full, unit, name)) in values.iter_mut().zip(scales) {
                let mut number = (*v * full).round();
                let drag = egui::DragValue::new(&mut number).range(0.0..=full).speed(1.0).suffix(unit);
                if ui.add_sized([third, rect.height()], drag).on_hover_text(name).changed() {
                    *v = number / full;
                    changed = true;
                }
            }
            changed
        };
        match row {
            Row::Rgb => {
                let c = self.color();
                let mut values = [c.r, c.g, c.b];
                let changed = numbers(ui, &mut values, [(255.0, "", "Red"), (255.0, "", "Green"), (255.0, "", "Blue")]);
                if changed {
                    self.set_color(Rgb::new(values[0], values[1], values[2]));
                }
                changed
            }
            Row::Hsv => {
                let mut values = [self.held.h, self.held.s, self.held.v];
                let changed = numbers(ui, &mut values, [(360.0, "\u{b0}", "Hue"), (100.0, "%", "Saturation"), (100.0, "%", "Brightness")]);
                if changed {
                    self.set_held(Hsv::new(values[0], values[1], values[2]), now);
                }
                changed
            }
            Row::Hex => {
                let mut text = self.hex.clone().unwrap_or_else(|| hex_of(self.color()));
                let field = egui::TextEdit::singleline(&mut text).id(egui::Id::new(("mixer_hex", self.id.0)));
                let response = ui.add_sized([ui.available_width(), rect.height()], field).on_hover_text("RRGGBB or RGB");
                let parsed = if response.changed() { parse_hex(&text) } else { None };
                if let Some(c) = parsed {
                    self.set_color(c);
                }
                self.hex = response.has_focus().then_some(text);
                parsed.is_some()
            }
        }
    }
}

impl NodeWidget for ColorMixerWidget {
    fn shows_on_surfaces(&self) -> bool { true }
    node_identity!("Color Picker");
    fn title(&self) -> &str { &self.name }
    fn description(&self) -> &'static str {
        "Pick a color on the plane (hue across, saturation down) and set its brightness on the strip below. Ctrl+drag on the plane draws a fade to a second color, sent on the gradient output. Made taller, the node also shows the color as RGB, HSV and hex numbers to type or drag."
    }

    fn ui_inputs(&self) -> Vec<UiPortDef> { UiPortDef::from_defs(&crate::engine::nodes::ui::color_mixer::ports().0) }
    fn ui_outputs(&self) -> Vec<UiPortDef> { UiPortDef::from_defs(&crate::engine::nodes::ui::color_mixer::ports().1) }

    fn set_name(&mut self, name: &str) {
        self.name = name.to_string();
        self.push_config();
    }

    fn layout(&self) -> NodeLayout { NodeLayout::compact().with_side_inset(8.0) }
    fn min_width(&self) -> f32 { 160.0 }
    fn min_content_height(&self) -> f32 { 2.0 * PADDING + PLANE_MIN_HEIGHT + GAP + STRIP_HEIGHT }
    fn resizable(&self) -> bool { true }

    fn show_content(&mut self, ui: &mut Ui, zoom: f32) {
        self.sync_from_display();
        let detail = Detail::of(zoom);
        let (area, _) = ui.allocate_exact_size(ui.available_size(), egui::Sense::hover());
        let area = area.shrink2(egui::vec2(0.0, (PADDING * zoom).min(area.height() / 4.0)));
        // Too small to grab anything: only the color.
        if detail == Detail::Minimal {
            ui.painter().rect_filled(area, 3.0 * zoom, to_color32(self.color()));
            return;
        }
        let now = ui.input(|i| i.time);
        if now > self.settle_until {
            self.held = marker_for(self.held, self.color());
            self.line = self.engine_line;
        }

        // From the bottom up: the rows of numbers that fit, the strip, and
        // the plane takes what is left.
        let rows = if detail == Detail::Full { rows_that_fit(area.height() + 2.0 * PADDING * zoom, zoom) } else { 0 };
        let step = (ROW_HEIGHT + GAP) * zoom;
        let rows_top = area.bottom() - rows as f32 * step;
        let strip = egui::Rect::from_min_max(
            egui::pos2(area.left(), (rows_top - STRIP_HEIGHT * zoom).max(area.top())),
            egui::pos2(area.right(), rows_top),
        );
        let plane = egui::Rect::from_min_max(area.min, egui::pos2(area.right(), (strip.top() - GAP * zoom).max(area.top())));

        let mut changed = self.show_plane(ui, plane, zoom, now);
        changed |= self.show_strip(ui, strip, zoom, now);
        for (i, row) in ROWS.iter().take(rows).enumerate() {
            let top = rows_top + GAP * zoom + i as f32 * step;
            let rect = egui::Rect::from_min_max(egui::pos2(area.left(), top), egui::pos2(area.right(), top + ROW_HEIGHT * zoom));
            changed |= self.show_row(ui, *row, rect, zoom, now);
        }
        if changed {
            self.push_config();
        }
    }

    fn show_inspector(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label("Name");
            if crate::widgets::nodes::node::name_edit(ui, self.id, &mut self.name).changed() {
                self.push_config();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_is_read_in_both_lengths_and_written_back() {
        assert_eq!(parse_hex("#FF8000"), Some(Rgb::new(1.0, 128.0 / 255.0, 0.0)));
        assert_eq!(parse_hex(" ff8000 "), parse_hex("#FF8000"));
        assert_eq!(parse_hex("#f80"), Some(Rgb::new(1.0, 136.0 / 255.0, 0.0)));
        assert_eq!(hex_of(parse_hex("#0A1b2C").unwrap()), "#0A1B2C");
        for bad in ["", "#", "#ff80", "#gg0000", "#ff80000", "\u{e9}\u{e9}\u{e9}"] {
            assert_eq!(parse_hex(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_marker_keeps_its_hue_where_the_color_has_none() {
        // Dragged down to white at the hue of blue: the color forgets the hue.
        let held = Hsv::new(0.66, 0.0, 1.0);
        assert_eq!(marker_for(held, held.to_rgb()), held);
        assert_eq!(Rgb::WHITE.to_hsv().h, 0.0);
        // Another color (the sliders moved, a snapshot) moves the marker.
        let red = Rgb::new(1.0, 0.0, 0.0);
        assert_eq!(marker_for(held, red), red.to_hsv());
    }

    #[test]
    fn a_press_takes_an_end_of_the_line_a_new_line_or_the_color() {
        let plane = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(100.0, 100.0));
        // From red at the top left to cyan in the middle of the top edge.
        let line = Some([0.0, 1.0, 0.5, 1.0]);
        assert_eq!(plane_pos(plane, 0.5, 1.0), egui::pos2(50.0, 0.0));
        assert_eq!(grab_for(false, line, egui::pos2(52.0, 3.0), plane, 9.0), Grab::End);
        assert_eq!(grab_for(false, line, egui::pos2(3.0, 2.0), plane, 9.0), Grab::Start);
        assert_eq!(grab_for(false, line, egui::pos2(25.0, 40.0), plane, 9.0), Grab::Pick);
        assert_eq!(grab_for(false, None, egui::pos2(52.0, 3.0), plane, 9.0), Grab::Pick);
        assert_eq!(grab_for(true, line, egui::pos2(52.0, 3.0), plane, 9.0), Grab::Draw, "Ctrl always starts a new line");
        assert!(is_a_point([0.3, 0.3, 0.305, 0.3]) && !is_a_point([0.3, 0.3, 0.4, 0.3]));
    }

    #[test]
    fn rows_of_numbers_appear_as_the_node_grows() {
        let least = 2.0 * PADDING + PLANE_MIN_HEIGHT + GAP + STRIP_HEIGHT;
        assert_eq!(rows_that_fit(least, 1.0), 0);
        assert_eq!(rows_that_fit(least + ROW_HEIGHT + GAP, 1.0), 1);
        assert_eq!(rows_that_fit(2.0 * (least + ROW_HEIGHT + GAP), 2.0), 1);
        assert_eq!(rows_that_fit(1000.0, 1.0), ROWS.len());
    }
}
