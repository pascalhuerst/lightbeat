use egui::{self, Color32, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};

use std::collections::HashMap;

use crate::color::Rgb;
use crate::color::convert::cmy_to_rgb;
use crate::dmx_io::{SharedDmxState, SharedObjectStore, UniverseKey};
use crate::objects::channel::{Channel, ChannelKind, ColorMode, PixelChannel};
use std::ops::Range;
use crate::objects::object::Object;
use crate::theme;
use crate::widgets::setup_ui::{self, Status};
use crate::widgets::fader::{self, Orientation};

const COLS: usize = 32;
const ROWS: usize = 16;
const CHANNEL_COUNT: usize = 512;

const CELL_BG: Color32 = theme::DMX_CELL_BG;
const CELL_BORDER: Color32 = theme::DMX_CELL_BORDER;
const LABEL_COLOR: Color32 = theme::DMX_LABEL;
const VALUE_COLOR: Color32 = theme::DMX_VALUE;
const OVERRIDE_COLOR: Color32 = theme::DMX_OVERRIDE;

/// What the monitor lists: the 512 channels of one universe, or the objects
/// of the setup with the bytes each of them sends.
#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Channels,
    Fixtures,
}

pub struct DmxMonitor {
    hovered_channel: Option<usize>,
    selected_key: Option<UniverseKey>,
    view: View,
    /// Whether the channel grid marks the objects of the universe.
    show_objects: bool,
    /// The pixel whose bytes are shown, per strip (object id, channel index).
    strip_pixel: HashMap<(u32, usize), usize>,
    /// The colour last picked per colour channel or strip (object id, channel
    /// index). Kept because the bytes sent are lossy (a white takes part of
    /// the colour), so deriving the picker's value from them would make it jump.
    picked: HashMap<(u32, usize), [f32; 3]>,
}

impl DmxMonitor {
    pub fn new() -> Self {
        Self {
            hovered_channel: None,
            selected_key: None,
            view: View::Channels,
            show_objects: true,
            strip_pixel: HashMap::new(),
            picked: HashMap::new(),
        }
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        shared: &SharedDmxState,
        objects: &SharedObjectStore,
        interface_names: &[(u32, String)],
    ) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.view, View::Channels, "Channels")
                .on_hover_text("The 512 channels of one universe");
            ui.selectable_value(&mut self.view, View::Fixtures, "Fixtures")
                .on_hover_text("Every object with the values it sends");
        });
        ui.separator();
        match self.view {
            View::Channels => self.show_channels(ui, shared, objects, interface_names),
            View::Fixtures => self.show_fixtures(ui, shared, objects, interface_names),
        }
    }

    fn show_channels(
        &mut self,
        ui: &mut Ui,
        shared: &SharedDmxState,
        objects: &SharedObjectStore,
        interface_names: &[(u32, String)],
    ) {
        // Read available universes and current data.
        let state = shared.lock();
        let available_keys: Vec<UniverseKey> = state.universes.keys().copied().collect();
        drop(state);

        // Auto-select first available if nothing selected, or default to first interface.
        if self.selected_key.is_none() {
            self.selected_key = available_keys.first().copied()
                .or_else(|| interface_names.first().map(|(id, _)| UniverseKey {
                    interface_id: *id, net: 0, subnet: 0, universe: 0,
                }));
        }

        // Ensure the selected universe exists in shared state (request it as a test universe).
        if let Some(key) = self.selected_key {
            let mut state = shared.lock();
            if !state.test_universes.contains(&key) {
                state.test_universes.push(key);
            }
        }

        let state = shared.lock();
        let (channels, overrides) = if let Some(key) = &self.selected_key {
            if let Some(uni) = state.universes.get(key) {
                (uni.channels, uni.overrides.clone())
            } else {
                ([0u8; 512], crate::dmx_io::DmxOverride::new())
            }
        } else {
            ([0u8; 512], crate::dmx_io::DmxOverride::new())
        };
        drop(state);

        // The objects that send to the universe on screen, for the overlay.
        let objects: Vec<Object> = match self.selected_key {
            Some(key) if self.show_objects => objects.lock().objects.iter()
                .filter(|o| universe_of(o) == key)
                .cloned()
                .collect(),
            _ => Vec::new(),
        };

        // Header: interface + universe selector.
        ui.horizontal(|ui| {
            // Interface dropdown.
            let cur_iface_name = self.selected_key.map(|k| {
                interface_names.iter().find(|(id, _)| *id == k.interface_id)
                    .map(|(_, n)| n.clone())
                    .unwrap_or_else(|| setup_ui::MISSING.into())
            }).unwrap_or_else(|| "(none)".into());

            ui.label("Interface");
            egui::ComboBox::from_id_salt("dmx_monitor_iface")
                .selected_text(&cur_iface_name)
                .show_ui(ui, |ui| {
                    if interface_names.is_empty() {
                        setup_ui::empty_state(ui, "No interfaces yet");
                    }
                    for (id, name) in interface_names {
                        let is_selected = self.selected_key.map(|k| k.interface_id) == Some(*id);
                        if ui.selectable_label(is_selected, name).clicked() {
                            // Switching interface keeps the address being looked at.
                            let k = self.selected_key.unwrap_or(UniverseKey {
                                interface_id: *id, net: 0, subnet: 0, universe: 0,
                            });
                            self.selected_key = Some(UniverseKey { interface_id: *id, ..k });
                        }
                    }
                });

            ui.label("Address");
            if let Some(k) = self.selected_key.as_mut() {
                setup_ui::dmx_address(ui, &mut k.net, &mut k.subnet, &mut k.universe);
            }

            // Whether objects write to this universe or it only exists for testing.
            if let Some(key) = self.selected_key {
                if available_keys.contains(&key) {
                    setup_ui::status_badge(ui, Status::Connected).on_hover_text("Objects write to this universe");
                } else {
                    setup_ui::status_badge(ui, Status::NoMapping).on_hover_text("Test universe: no object writes to it");
                }
            }

            ui.separator();

            if ui.small_button("Clear overrides").clicked()
                && let Some(key) = &self.selected_key {
                    let mut state = shared.lock();
                    if let Some(uni) = state.universes.get_mut(key) {
                        uni.overrides.clear_all();
                    }
                }

            ui.checkbox(&mut self.show_objects, "Objects")
                .on_hover_text("Frame the channels of every object and show under them what they add up to: a colour, a level, a position");

            ui.separator();

            if let Some(ch) = self.hovered_channel {
                let ovr = if overrides.active[ch] { " [OVR]" } else { "" };
                let owner = describe_channel(&objects, ch).map(|d| format!("  {d}")).unwrap_or_default();
                ui.label(
                    egui::RichText::new(format!(
                        "Ch {:>3}: {:>3} ({:.0}%){}{}",
                        ch + 1,
                        channels[ch],
                        channels[ch] as f32 / 255.0 * 100.0,
                        ovr,
                        owner,
                    ))
                    .monospace()
                    .color(if overrides.active[ch] { OVERRIDE_COLOR } else { VALUE_COLOR }),
                );
            }
        });

        ui.colored_label(theme::TEXT_DIM, "Ctrl+drag a cell to override, Ctrl+double-click to clear, Shift for fine steps");
        ui.separator();

        // Grid.
        let avail = ui.available_size();
        let cell_w = ((avail.x - 2.0) / COLS as f32).floor().max(8.0);
        let cell_h = ((avail.y - 2.0) / ROWS as f32).floor().max(8.0);
        let cell_size = Vec2::new(cell_w, cell_h);

        let (response, painter) = ui.allocate_painter(
            Vec2::new(cell_w * COLS as f32, cell_h * ROWS as f32),
            Sense::click_and_drag(),
        );

        let origin = response.rect.left_top();
        self.hovered_channel = None;

        let mouse_pos = response.hover_pos();
        let ctrl = ui.input(|i| i.modifiers.ctrl || i.modifiers.command);
        let shift = ui.input(|i| i.modifiers.shift);

        // Ctrl-gated fader interaction: click/drag to set override value,
        // double-click to clear the override, shift+drag for fine-grained.
        // Shares gesture conventions with the widgets::fader module.
        if ctrl
            && let Some(pos) = response.interact_pointer_pos()
                && let Some(key) = &self.selected_key {
                    let col = ((pos.x - origin.x) / cell_w).floor() as usize;
                    let row = ((pos.y - origin.y) / cell_h).floor() as usize;
                    if col < COLS && row < ROWS {
                        let ch = row * COLS + col;
                        if ch < CHANNEL_COUNT {
                            let cell_top_left = origin + Vec2::new(col as f32 * cell_w, row as f32 * cell_h);
                            let cell_rect = Rect::from_min_size(cell_top_left, cell_size);

                            override_gesture(&response, pos, cell_rect, shift, shared, *key, ch);
                        }
                    }
                }

        let marks = overlay_marks(&objects, &channels);
        // The channel numbers move up to leave the bottom edge to the marks.
        let mark_h = if marks.is_empty() { 0.0 } else { (cell_h * 0.16).clamp(3.0, 7.0) };

        for (i, &value) in channels.iter().enumerate() {
            let col = i % COLS;
            let row = i / COLS;

            let top_left = origin + Vec2::new(col as f32 * cell_w, row as f32 * cell_h);
            let cell_rect = Rect::from_min_size(top_left, cell_size);

            let norm = value as f32 / 255.0;
            let is_override = overrides.active[i];

            let hovered = mouse_pos.map(|p| cell_rect.contains(p)).unwrap_or(false);
            if hovered { self.hovered_channel = Some(i); }

            let bg = if hovered { theme::DMX_CELL_HOVER } else { CELL_BG };
            painter.rect_filled(cell_rect, 1.0, bg);

            if value > 0 {
                let bar_height = norm * (cell_size.y - 2.0);
                let bar_rect = Rect::from_min_max(
                    egui::pos2(cell_rect.left() + 1.0, cell_rect.bottom() - 1.0 - bar_height),
                    egui::pos2(cell_rect.right() - 1.0, cell_rect.bottom() - 1.0),
                );
                let bar_color = if is_override {
                    Color32::from_rgb(
                        (200.0 + 55.0 * norm) as u8,
                        (120.0 + 80.0 * norm) as u8,
                        (20.0 + 30.0 * norm) as u8,
                    )
                } else {
                    Color32::from_rgb(
                        (60.0 + 195.0 * norm) as u8,
                        (100.0 + 100.0 * norm) as u8,
                        255,
                    )
                };
                painter.rect_filled(bar_rect, 0.0, bar_color);
            }

            let border_color = if is_override { OVERRIDE_COLOR.linear_multiply(0.5) } else { CELL_BORDER };
            painter.rect_stroke(cell_rect, 1.0, Stroke::new(0.5_f32, border_color), StrokeKind::Inside);

            if cell_w >= 16.0 && cell_h >= 20.0 {
                let font_size = if cell_h > 30.0 { 9.0 } else { 7.0 };
                painter.text(
                    egui::pos2(cell_rect.left() + 2.0, cell_rect.bottom() - font_size - 1.0 - mark_h),
                    egui::Align2::LEFT_TOP,
                    format!("{}", i + 1),
                    egui::FontId::monospace(font_size),
                    LABEL_COLOR.gamma_multiply(0.5),
                );
            }

            if hovered && value > 0 {
                let font_size = if cell_h > 30.0 { 10.0 } else { 8.0 };
                painter.text(
                    egui::pos2(cell_rect.right() - 2.0, cell_rect.top() + 1.0),
                    egui::Align2::RIGHT_TOP,
                    format!("{}", value),
                    egui::FontId::monospace(font_size),
                    if is_override { OVERRIDE_COLOR } else { VALUE_COLOR },
                );
            }
        }

        for mark in &marks {
            for (row, cols) in grid_runs(mark.start, mark.len) {
                let run = Rect::from_min_max(
                    origin + Vec2::new(cols.start as f32 * cell_w, row as f32 * cell_h),
                    origin + Vec2::new(cols.end as f32 * cell_w, (row + 1) as f32 * cell_h),
                );
                let strip = Rect::from_min_max(egui::pos2(run.left() + 1.5, run.bottom() - 1.5 - mark_h), egui::pos2(run.right() - 1.5, run.bottom() - 1.5));
                match &mark.kind {
                    MarkKind::Object(name) => {
                        painter.rect_stroke(run.shrink(0.5), 2.0, Stroke::new(1.5_f32, theme::link_color(name)), StrokeKind::Inside);
                    }
                    MarkKind::Color(color) => {
                        painter.rect_filled(strip, 0.0, *color);
                    }
                    MarkKind::Level(level) => {
                        painter.rect_filled(strip, 0.0, CELL_BORDER);
                        // A value split over two rows has no single place for a marker.
                        if cols.len() == mark.len {
                            let x = strip.left() + strip.width() * level.clamp(0.0, 1.0);
                            painter.line_segment(
                                [egui::pos2(x, strip.top() - 1.0), egui::pos2(x, strip.bottom() + 1.0)],
                                Stroke::new(2.0_f32, VALUE_COLOR),
                            );
                        }
                    }
                }
            }
        }
    }
}

fn universe_of(object: &Object) -> UniverseKey {
    UniverseKey {
        interface_id: object.interface_id,
        net: object.address.net,
        subnet: object.address.subnet,
        universe: object.address.universe,
    }
}

/// Something the channel grid draws over a run of channels.
#[derive(Debug, Clone, PartialEq)]
struct Mark {
    /// 0-based first channel and the number of channels.
    start: usize,
    len: usize,
    kind: MarkKind,
}

#[derive(Debug, Clone, PartialEq)]
enum MarkKind {
    /// A frame around everything an object sends, coloured by its name.
    Object(String),
    /// What the channels add up to as a colour.
    Color(Color32),
    /// What the channels add up to as one 0..1 value (a pan or a tilt).
    Level(f32),
}

/// The marks of the objects of one universe, from the bytes it sends:
/// a frame per object, and under every group of channels that make one value
/// that value. Colours come from the bytes, so overrides show.
fn overlay_marks(objects: &[Object], sent: &[u8; 512]) -> Vec<Mark> {
    let mut marks = Vec::new();
    let mut push = |start: usize, len: usize, kind: MarkKind| {
        let len = len.min(CHANNEL_COUNT.saturating_sub(start));
        if len > 0 {
            marks.push(Mark { start, len, kind });
        }
    };
    let unit = |ch: usize| sent.get(ch).copied().unwrap_or(0) as f32 / 255.0;
    let wide = |ch: usize| {
        let both = (sent.get(ch).copied().unwrap_or(0) as u32) << 8 | sent.get(ch + 1).copied().unwrap_or(0) as u32;
        both as f32 / 65535.0
    };
    for object in objects {
        let base = object.address.base_offset() as usize;
        for channel in &object.channels {
            let start = base + channel.offset as usize;
            let end = (start + channel.kind.dmx_channel_count()).min(CHANNEL_COUNT);
            if start >= end {
                continue;
            }
            match &channel.kind {
                ChannelKind::Dimmer => push(start, 1, MarkKind::Color(Color32::from_gray(sent[start]))),
                ChannelKind::Color { mode: ColorMode::Hs } => {
                    let color = egui::ecolor::Hsva::new(unit(start), unit(start + 1), 1.0, 1.0);
                    push(start, 2, MarkKind::Color(color.into()));
                }
                ChannelKind::Color { mode } => {
                    if let Some(color) = sent_color(mode, &sent[start..end]) {
                        push(start, end - start, MarkKind::Color(to_color32(color)));
                    }
                }
                ChannelKind::PanTilt { fine: false } => {
                    push(start, 1, MarkKind::Level(unit(start)));
                    push(start + 1, 1, MarkKind::Level(unit(start + 1)));
                }
                ChannelKind::PanTilt { fine: true } => {
                    push(start, 2, MarkKind::Level(wide(start)));
                    push(start + 2, 2, MarkKind::Level(wide(start + 2)));
                }
                ChannelKind::Raw { .. } => {}
                ChannelKind::LedStrip { format, .. } => {
                    let bpp = format.bytes_per_pixel();
                    if bpp > 0 {
                        for pixel in sent[start..end].chunks_exact(bpp).enumerate() {
                            push(start + pixel.0 * bpp, bpp, MarkKind::Color(to_color32(format.decode(pixel.1))));
                        }
                    }
                }
            }
        }
        // Last, so the frame is drawn over the value strips.
        push(base, object.dmx_footprint(), MarkKind::Object(object.name.clone()));
    }
    marks
}

/// The grid rows a run of channels covers, each with its columns.
fn grid_runs(start: usize, len: usize) -> Vec<(usize, std::ops::Range<usize>)> {
    let end = (start + len).min(CHANNEL_COUNT);
    let mut runs = Vec::new();
    let mut at = start;
    while at < end {
        let row = at / COLS;
        let stop = end.min((row + 1) * COLS);
        runs.push((row, at % COLS..stop - row * COLS));
        at = stop;
    }
    runs
}

/// "Object / channel / byte" of a channel of the universe, for the header.
fn describe_channel(objects: &[Object], ch: usize) -> Option<String> {
    for object in objects {
        let base = object.address.base_offset() as usize;
        for channel in &object.channels {
            let start = base + channel.offset as usize;
            let count = channel.kind.dmx_channel_count();
            if ch < start || ch >= start + count {
                continue;
            }
            let labels = byte_labels(&channel.kind);
            let byte = match &channel.kind {
                ChannelKind::LedStrip { format, .. } => {
                    let bpp = format.bytes_per_pixel().max(1);
                    let label = labels.get((ch - start) % bpp).map(|l| l.1.as_str()).unwrap_or("");
                    format!("pixel {} {}", (ch - start) / bpp + 1, label)
                }
                _ => labels.get(ch - start).map(|l| l.1.clone()).unwrap_or_default(),
            };
            return Some(format!("{} / {} / {}", object.name, channel.name, byte));
        }
    }
    None
}

/// The override gestures of a channel cell, the same in both views: drag sets
/// the value by height, Shift+drag moves it in fine steps, double-click hands
/// the channel back. The caller decides whether Ctrl is held.
fn override_gesture(
    response: &egui::Response,
    pos: egui::Pos2,
    cell_rect: Rect,
    shift: bool,
    shared: &SharedDmxState,
    key: UniverseKey,
    ch: usize,
) {
    let mut state = shared.lock();
    let Some(uni) = state.universes.get_mut(&key) else { return };
    if response.double_clicked() {
        uni.overrides.clear(ch);
    } else if response.dragged() && shift {
        let step = -response.drag_delta().y / cell_rect.height().max(1.0) * 0.1;
        let cur = uni.overrides.values[ch] as f32 / 255.0;
        uni.overrides.set(ch, ((cur + step).clamp(0.0, 1.0) * 255.0).round() as u8);
    } else if response.dragged() || (response.clicked() && shift) {
        let norm = fader::value_from_pos(pos, cell_rect, Orientation::Vertical);
        uni.overrides.set(ch, (norm * 255.0).round() as u8);
    }
}

const BYTE_CELL: Vec2 = Vec2::new(34.0, 46.0);
const SWATCH: Vec2 = Vec2::new(30.0, 46.0);
const NAME_WIDTH: f32 = 120.0;

/// What one universe sends right now and which of its channels are overridden.
struct Sent {
    channels: [u8; 512],
    overridden: [bool; 512],
}

/// The universe an object sends to: where overrides go and what it sends.
#[derive(Clone, Copy)]
struct Universe<'a> {
    shared: &'a SharedDmxState,
    key: UniverseKey,
    sent: &'a Sent,
}

impl Universe<'_> {
    /// Overrides the bytes from `start` on, one per value.
    fn set_bytes(&self, start: usize, bytes: &[u8]) {
        if let Some(uni) = self.shared.lock().universes.get_mut(&self.key) {
            for (ch, byte) in (start..).zip(bytes) {
                uni.overrides.set(ch, *byte);
            }
        }
    }

    fn release(&self, range: Range<usize>) {
        if let Some(uni) = self.shared.lock().universes.get_mut(&self.key) {
            for ch in range {
                uni.overrides.clear(ch);
            }
        }
    }

    fn any_overridden(&self, range: Range<usize>) -> bool {
        self.sent.overridden.get(range).is_some_and(|run| run.contains(&true))
    }
}

/// The bytes a channel would send for `values` (its own meaning: RGB for a
/// colour or one strip pixel, a level for a dimmer, pan and tilt), made by the
/// same `Channel::write_dmx` the live output uses, so white modes, CMY, 16 bit
/// and the white level of a Separate layout come out exactly as on the wire.
/// A strip yields the bytes of ONE pixel.
fn encode_value(channel: &Channel, values: &[f32]) -> Vec<u8> {
    let kind = match &channel.kind {
        ChannelKind::LedStrip { format, .. } => ChannelKind::LedStrip { count: 1, format: format.clone() },
        other => other.clone(),
    };
    let probe = Channel { name: String::new(), kind, offset: 0, values: values.to_vec(), white_level: channel.white_level };
    let mut buf = [0u8; 512];
    probe.write_dmx(&mut buf, 0);
    buf[..probe.kind.dmx_channel_count().min(512)].to_vec()
}

/// Pan and tilt (0..1) as the bytes sent for them, 8 or 16 bit.
fn pan_tilt_of(fine: bool, bytes: &[u8]) -> [f32; 2] {
    let at = |i: usize| bytes.get(i).copied().unwrap_or(0) as f32;
    if fine {
        [(at(0) * 256.0 + at(1)) / 65535.0, (at(2) * 256.0 + at(3)) / 65535.0]
    } else {
        [at(0) / 255.0, at(1) / 255.0]
    }
}

fn to_color32(rgb: Rgb) -> Color32 {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgb(byte(rgb.r), byte(rgb.g), byte(rgb.b))
}

fn swatch(ui: &mut Ui, color: Rgb, hover: &str) {
    let (rect, response) = ui.allocate_exact_size(SWATCH, Sense::hover());
    ui.painter().rect_filled(rect, 2.0, to_color32(color));
    ui.painter().rect_stroke(rect, 2.0, Stroke::new(1.0_f32, CELL_BORDER), StrokeKind::Inside);
    response.on_hover_text(hover);
}

/// The name of every DMX byte of a channel that is not a strip, in the order
/// they are sent, with a longer text for the hover.
fn byte_labels(kind: &ChannelKind) -> Vec<(String, String)> {
    let plain = |names: &[&str]| names.iter().map(|n| (n.to_string(), n.to_string())).collect();
    match kind {
        ChannelKind::Dimmer => plain(&["Dim"]),
        ChannelKind::Color { mode: ColorMode::Leds(format) } => led_labels(&format.channels),
        ChannelKind::Color { mode: ColorMode::Cmy } => plain(&["C", "M", "Y"]),
        ChannelKind::Color { mode: ColorMode::Hs } => plain(&["Hue", "Sat"]),
        ChannelKind::PanTilt { fine: false } => plain(&["Pan", "Tilt"]),
        ChannelKind::PanTilt { fine: true } => plain(&["Pan", "fine", "Tilt", "fine"]),
        ChannelKind::Raw { count } => (1..=*count).map(|n| (n.to_string(), format!("Raw channel {n}"))).collect(),
        ChannelKind::LedStrip { format, .. } => led_labels(&format.channels),
    }
}

/// R, G, B and W, the whites numbered when a layout has more than one.
fn led_labels(channels: &[PixelChannel]) -> Vec<(String, String)> {
    let whites = channels.iter().filter(|c| matches!(c, PixelChannel::White { .. })).count();
    let mut white = 0;
    channels.iter().map(|c| match c {
        PixelChannel::Red => ("R".to_string(), "Red".to_string()),
        PixelChannel::Green => ("G".to_string(), "Green".to_string()),
        PixelChannel::Blue => ("B".to_string(), "Blue".to_string()),
        PixelChannel::White { temperature_k } => {
            white += 1;
            let short = if whites > 1 { format!("W{white}") } else { "W".to_string() };
            (short, format!("White {temperature_k} K"))
        }
    }).collect()
}

/// The colour a channel was asked to show and the colour its bytes add up
/// to; `None` for the second where bytes do not describe a colour (hue and
/// saturation without a brightness).
fn sent_color(mode: &ColorMode, bytes: &[u8]) -> Option<Rgb> {
    let unit = |i: usize| bytes.get(i).copied().unwrap_or(0) as f32 / 255.0;
    match mode {
        ColorMode::Leds(format) => Some(format.decode(bytes)),
        ColorMode::Cmy => Some(cmy_to_rgb(unit(0), unit(1), unit(2))),
        ColorMode::Hs => None,
    }
}

impl DmxMonitor {
    fn show_fixtures(
        &mut self,
        ui: &mut Ui,
        shared: &SharedDmxState,
        objects: &SharedObjectStore,
        interface_names: &[(u32, String)],
    ) {
        // Copies, so neither lock is held while drawing; the engine writes
        // both about a thousand times a second.
        let objects: Vec<Object> = objects.lock().objects.clone();
        let sent: HashMap<UniverseKey, Sent> = shared.lock().universes.iter()
            .map(|(key, uni)| (*key, Sent { channels: uni.channels, overridden: uni.overrides.active }))
            .collect();

        ui.horizontal(|ui| {
            ui.colored_label(theme::TEXT_DIM, "Ctrl+drag a value to override, Ctrl+double-click to clear, Shift for fine steps");
            if ui.small_button("Clear overrides").on_hover_text("Hand every channel of every universe back").clicked() {
                for uni in shared.lock().universes.values_mut() {
                    uni.overrides.clear_all();
                }
            }
        });
        ui.separator();

        if objects.is_empty() {
            setup_ui::empty_state(ui, "No objects yet. Add one in Setup, Objects.");
            return;
        }

        let open = setup_ui::open_by_default(objects.len());
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for object in &objects {
                let key = UniverseKey {
                    interface_id: object.interface_id,
                    net: object.address.net,
                    subnet: object.address.subnet,
                    universe: object.address.universe,
                };
                let interface = interface_names.iter().find(|(id, _)| *id == key.interface_id).map(|(_, name)| name.as_str());
                let first = object.address.start_channel as usize;
                let last = (first + object.dmx_footprint()).saturating_sub(1).min(CHANNEL_COUNT);
                let title = format!(
                    "{}    {} {}.{}.{} ch {}-{}",
                    object.name,
                    interface.unwrap_or(setup_ui::MISSING),
                    key.net, key.subnet, key.universe,
                    first, last,
                );
                egui::CollapsingHeader::new(title)
                    .id_salt(("monitor_object", object.id))
                    .default_open(open)
                    .show(ui, |ui| {
                        let Some(sent) = sent.get(&key) else {
                            ui.colored_label(theme::SEM_WARNING, "Nothing is sent: the object's interface is missing or switched off.");
                            return;
                        };
                        let universe = Universe { shared, key, sent };
                        let footprint = object.address.base_offset() as usize..(object.address.base_offset() as usize + object.dmx_footprint()).min(CHANNEL_COUNT);
                        if universe.any_overridden(footprint.clone())
                            && setup_ui::release_button(ui, "Hand every overridden byte of this object back")
                        {
                            universe.release(footprint);
                        }
                        for (index, channel) in object.channels.iter().enumerate() {
                            ui.push_id(index, |ui| {
                                self.show_channel(ui, &universe, object, index, channel);
                            });
                        }
                    });
            }
        });
    }

    /// One channel of an object: its name, the colour asked for where it has
    /// one, a cell per DMX byte and the colour those bytes add up to.
    fn show_channel(&mut self, ui: &mut Ui, universe: &Universe, object: &Object, index: usize, channel: &Channel) {
        let sent = universe.sent;
        let start = object.address.base_offset() as usize + channel.offset as usize;
        let labels = byte_labels(&channel.kind);

        if let ChannelKind::LedStrip { count, format } = &channel.kind {
            let bpp = format.bytes_per_pixel();
            // Only the pixels that fit into the universe are sent.
            let count = CHANNEL_COUNT.saturating_sub(start).checked_div(bpp).map_or(0, |fit| fit.min(*count));
            let run = start..start + count * bpp;
            ui.horizontal(|ui| {
                ui.add_sized([NAME_WIDTH, 18.0], name_label(&channel.name, universe.any_overridden(run.clone())));
                ui.colored_label(theme::TEXT_DIM, format!("{} x {}", count, format.label()));
                if count > 0 {
                    color_controls(ui, self.picked.entry((object.id, index)).or_insert_with(|| rgb_array(channel.color_rgb())), channel, universe, run, "Every pixel of the strip");
                }
            });
            if count == 0 {
                return;
            }
            let pixel = self.strip_pixel.entry((object.id, index)).or_insert(0);
            *pixel = (*pixel).min(count - 1);

            let width = ui.available_width().max(count as f32);
            let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 30.0), Sense::click_and_drag());
            let step = rect.width() / count as f32;
            let painter = ui.painter_at(rect);
            let middle = rect.center().y;
            for (px, wanted) in channel.values.chunks(3).take(count).enumerate() {
                let left = rect.left() + px as f32 * step;
                let bytes = &sent.channels[start + px * bpp..start + (px + 1) * bpp];
                let wanted = Rgb::new(wanted[0], wanted.get(1).copied().unwrap_or(0.0), wanted.get(2).copied().unwrap_or(0.0));
                painter.rect_filled(
                    Rect::from_min_max(egui::pos2(left, rect.top()), egui::pos2(left + step + 0.5, middle)),
                    0.0, to_color32(wanted),
                );
                painter.rect_filled(
                    Rect::from_min_max(egui::pos2(left, middle), egui::pos2(left + step + 0.5, rect.bottom())),
                    0.0, to_color32(format.decode(bytes)),
                );
            }
            if let Some(pos) = response.interact_pointer_pos() {
                *pixel = (((pos.x - rect.left()) / step).floor().max(0.0) as usize).min(count - 1);
            }
            let marker = Rect::from_min_max(
                egui::pos2(rect.left() + *pixel as f32 * step, rect.top()),
                egui::pos2(rect.left() + (*pixel + 1) as f32 * step, rect.bottom()),
            ).expand(1.0);
            painter.rect_stroke(marker, 0.0, Stroke::new(1.5_f32, VALUE_COLOR), StrokeKind::Inside);
            painter.rect_stroke(rect, 0.0, Stroke::new(1.0_f32, CELL_BORDER), StrokeKind::Inside);
            response.on_hover_text("Top: the colours asked for. Bottom: what the bytes sent add up to. Click a pixel to see its bytes.");

            let px = *pixel;
            let px_start = start + px * bpp;
            ui.horizontal(|ui| {
                let mut number = px + 1;
                let drag = egui::DragValue::new(&mut number).range(1..=count).prefix("Pixel ");
                if ui.add_sized([NAME_WIDTH, 20.0], drag).changed() {
                    *pixel = number.clamp(1, count) - 1;
                }
                let wanted = channel.values.get(px * 3..px * 3 + 3).map(|v| Rgb::new(v[0], v[1], v[2])).unwrap_or(Rgb::new(0.0, 0.0, 0.0));
                swatch(ui, wanted, "The colour asked for");
                byte_cells(ui, universe, px_start, &labels);
                swatch(ui, format.decode(&sent.channels[px_start..px_start + bpp]), "What the bytes sent add up to");
            });
            return;
        }

        ui.horizontal(|ui| {
            let end = (start + labels.len()).min(CHANNEL_COUNT);
            let run = start..end;
            ui.add_sized([NAME_WIDTH, 18.0], name_label(&channel.name, universe.any_overridden(run.clone())));
            if start >= end {
                ui.colored_label(theme::SEM_WARNING, "Past the end of the universe");
                return;
            }
            let bytes = &sent.channels[run.clone()];
            match &channel.kind {
                ChannelKind::Color { mode } => {
                    swatch(ui, channel.color_rgb(), "The colour asked for");
                    byte_cells(ui, universe, start, &labels);
                    if let Some(color) = sent_color(mode, bytes) {
                        swatch(ui, color, "What the bytes sent add up to");
                    }
                    color_controls(ui, self.picked.entry((object.id, index)).or_insert_with(|| rgb_array(channel.color_rgb())), channel, universe, run, "The channel");
                }
                ChannelKind::Dimmer => {
                    byte_cells(ui, universe, start, &labels);
                    let mut level = bytes[0] as f32 / 255.0;
                    if ui.add(egui::Slider::new(&mut level, 0.0..=1.0)).on_hover_text("Override the dimmer with this level").changed() {
                        universe.set_bytes(start, &encode_value(channel, &[level]));
                    }
                    release_control(ui, universe, run);
                }
                ChannelKind::PanTilt { fine } => {
                    byte_cells(ui, universe, start, &labels);
                    let mut position = pan_tilt_of(*fine, bytes);
                    let mut changed = false;
                    for (value, caption) in position.iter_mut().zip(["Pan", "Tilt"]) {
                        let drag = egui::DragValue::new(value).range(0.0..=1.0).speed(0.002).fixed_decimals(3).prefix(format!("{caption} "));
                        changed |= ui.add(drag).on_hover_text("Override with this position, coarse and fine byte together").changed();
                    }
                    if changed {
                        universe.set_bytes(start, &encode_value(channel, &position));
                    }
                    release_control(ui, universe, run);
                }
                _ => byte_cells(ui, universe, start, &labels),
            }
        });
    }
}

fn rgb_array(rgb: Rgb) -> [f32; 3] {
    [rgb.r, rgb.g, rgb.b]
}

/// The channel name, in the override colour while any of its bytes is held.
fn name_label(name: &str, overridden: bool) -> egui::Label {
    let text = egui::RichText::new(name);
    egui::Label::new(if overridden { text.color(OVERRIDE_COLOR) } else { text }).truncate()
}

/// "Release" for the bytes of `run`, shown only while one of them is overridden.
fn release_control(ui: &mut Ui, universe: &Universe, run: Range<usize>) {
    if universe.any_overridden(run.clone()) && setup_ui::release_button(ui, "Hand this channel's bytes back") {
        universe.release(run);
    }
}

/// A colour picker that overrides every byte of `run` with the colour encoded
/// the way the fixture's own output encodes it (a strip: that colour per pixel).
fn color_controls(ui: &mut Ui, picked: &mut [f32; 3], channel: &Channel, universe: &Universe, run: Range<usize>, target: &str) {
    if ui.color_edit_button_rgb(picked).on_hover_text(format!("{target} is asked for this colour, sent as overrides")).changed() {
        let bytes: Vec<u8> = encode_value(channel, picked).into_iter().cycle().take(run.len()).collect();
        universe.set_bytes(run.start, &bytes);
    }
    release_control(ui, universe, run);
}

/// A row of cells, one per DMX byte from `start` on: the name on top, a bar
/// and the value. Cells past the end of the universe are left out.
fn byte_cells(ui: &mut Ui, universe: &Universe, start: usize, labels: &[(String, String)]) {
    let Universe { shared, key, sent } = *universe;
    let ctrl = ui.input(|i| i.modifiers.ctrl || i.modifiers.command);
    let shift = ui.input(|i| i.modifiers.shift);
    ui.spacing_mut().item_spacing.x = 2.0;
    for (offset, (short, long)) in labels.iter().enumerate() {
        let ch = start + offset;
        if ch >= CHANNEL_COUNT {
            break;
        }
        let value = sent.channels[ch];
        let overridden = sent.overridden[ch];
        let (rect, response) = ui.allocate_exact_size(BYTE_CELL, Sense::click_and_drag());
        if ctrl && let Some(pos) = response.interact_pointer_pos() {
            override_gesture(&response, pos, rect, shift, shared, key, ch);
        }

        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 1.0, if response.hovered() { theme::DMX_CELL_HOVER } else { CELL_BG });
        let bar = (rect.height() - 2.0) * value as f32 / 255.0;
        painter.rect_filled(
            Rect::from_min_max(egui::pos2(rect.left() + 1.0, rect.bottom() - 1.0 - bar), egui::pos2(rect.right() - 1.0, rect.bottom() - 1.0)),
            0.0,
            if overridden { OVERRIDE_COLOR.linear_multiply(0.6) } else { CELL_BORDER },
        );
        painter.rect_stroke(rect, 1.0, Stroke::new(0.5_f32, if overridden { OVERRIDE_COLOR } else { CELL_BORDER }), StrokeKind::Inside);
        painter.text(rect.center_top() + Vec2::new(0.0, 2.0), egui::Align2::CENTER_TOP, short, egui::FontId::proportional(10.0), LABEL_COLOR);
        painter.text(
            rect.center_bottom() - Vec2::new(0.0, 2.0), egui::Align2::CENTER_BOTTOM, value.to_string(),
            egui::FontId::monospace(11.0), if overridden { OVERRIDE_COLOR } else { VALUE_COLOR },
        );
        let state = if overridden { ", overridden" } else { "" };
        response.on_hover_text(format!("{long}: channel {}, value {value} ({:.0}%){state}", ch + 1, value as f32 / 255.0 * 100.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::objects::channel::{PixelFormat, WhiteMode};

    fn shorts(kind: &ChannelKind) -> Vec<String> {
        byte_labels(kind).into_iter().map(|(short, _)| short).collect()
    }

    #[test]
    fn every_byte_of_a_channel_has_a_name() {
        let kinds = [
            ChannelKind::Dimmer,
            ChannelKind::Color { mode: ColorMode::Leds(PixelFormat::grbww(3000, 6500)) },
            ChannelKind::Color { mode: ColorMode::Cmy },
            ChannelKind::Color { mode: ColorMode::Hs },
            ChannelKind::PanTilt { fine: false },
            ChannelKind::PanTilt { fine: true },
            ChannelKind::Raw { count: 5 },
        ];
        for kind in &kinds {
            assert_eq!(byte_labels(kind).len(), kind.dmx_channel_count(), "{kind:?}");
        }
        // A strip is shown one pixel at a time.
        let strip = ChannelKind::LedStrip { count: 60, format: PixelFormat::rgbw(6500) };
        assert_eq!(shorts(&strip), ["R", "G", "B", "W"]);
    }

    fn head() -> Object {
        let mut fixture = crate::objects::fixture::Fixture::new(1, "Head");
        fixture.add_channel(Channel::dimmer("Dimmer"));
        fixture.add_channel(Channel::color("Color", ColorMode::Leds(PixelFormat::rgbw(6500))));
        fixture.add_channel(Channel::pan_tilt("Move", true));
        let address = crate::objects::fixture::DmxAddress { start_channel: 30, ..Default::default() };
        Object::new(7, "Head 1", &fixture, address)
    }

    #[test]
    fn the_overlay_marks_an_object_and_what_its_channels_add_up_to() {
        let mut sent = [0u8; 512];
        sent[29] = 128;
        sent[30..34].copy_from_slice(&[255, 0, 0, 0]);
        sent[34..38].copy_from_slice(&[0x80, 0x00, 0xFF, 0xFF]);
        let marks = overlay_marks(&[head()], &sent);
        assert_eq!(marks[0], Mark { start: 29, len: 1, kind: MarkKind::Color(Color32::from_gray(128)) });
        assert_eq!(marks[1], Mark { start: 30, len: 4, kind: MarkKind::Color(Color32::from_rgb(255, 0, 0)) });
        assert!(matches!(marks[2], Mark { start: 34, len: 2, kind: MarkKind::Level(v) } if (v - 0.5).abs() < 0.01));
        assert!(matches!(marks[3], Mark { start: 36, len: 2, kind: MarkKind::Level(v) } if v == 1.0));
        assert_eq!(marks[4], Mark { start: 29, len: 9, kind: MarkKind::Object("Head 1".into()) });
    }

    #[test]
    fn a_strip_is_marked_pixel_by_pixel_and_cut_at_the_end_of_the_universe() {
        let mut fixture = crate::objects::fixture::Fixture::new(1, "Strip");
        fixture.add_channel(Channel::led_strip("Strip", 60, PixelFormat::grb()));
        let address = crate::objects::fixture::DmxAddress { start_channel: 501, ..Default::default() };
        let object = Object::new(1, "Shelf", &fixture, address);
        let mut sent = [0u8; 512];
        sent[500..503].copy_from_slice(&[10, 200, 30]);
        let marks = overlay_marks(&[object], &sent);
        assert_eq!(marks[0], Mark { start: 500, len: 3, kind: MarkKind::Color(Color32::from_rgb(200, 10, 30)) });
        // 12 channels are left: four whole pixels and the frame.
        assert_eq!(marks.len(), 5);
        assert_eq!(marks[4], Mark { start: 500, len: 12, kind: MarkKind::Object("Shelf".into()) });
    }

    #[test]
    fn a_run_of_channels_is_split_at_the_end_of_a_grid_row() {
        assert_eq!(grid_runs(30, 4), [(0, 30..32), (1, 0..2)]);
        assert_eq!(grid_runs(64, 32), [(2, 0..32)]);
        assert_eq!(grid_runs(510, 9), [(15, 30..32)]);
    }

    #[test]
    fn a_channel_is_described_by_object_channel_and_byte() {
        let objects = [head()];
        assert_eq!(describe_channel(&objects, 33).as_deref(), Some("Head 1 / Color / White 6500 K"));
        assert_eq!(describe_channel(&objects, 35).as_deref(), Some("Head 1 / Move / fine"));
        assert_eq!(describe_channel(&objects, 28), None);
    }

    #[test]
    fn whites_are_numbered_only_when_there_are_several() {
        assert_eq!(shorts(&ChannelKind::Color { mode: ColorMode::Leds(PixelFormat::grbww(3000, 6500)) }), ["G", "R", "B", "W1", "W2"]);
        assert_eq!(byte_labels(&ChannelKind::Color { mode: ColorMode::Leds(PixelFormat::rgbw(4000)) })[3].1, "White 4000 K");
    }

    #[test]
    fn blended_bytes_add_up_to_the_colour_asked_for() {
        let format = PixelFormat::rgbww(3000, 6500).with_white(WhiteMode::Blend);
        for wanted in [Rgb::new(1.0, 0.6, 0.2), Rgb::new(0.2, 0.9, 0.7), Rgb::new(1.0, 1.0, 1.0), Rgb::new(0.0, 0.0, 0.0)] {
            let mut bytes = [0u8; 5];
            format.encode(wanted, 0.0, &mut bytes);
            let got = sent_color(&ColorMode::Leds(format.clone()), &bytes).unwrap();
            for (a, b) in [(got.r, wanted.r), (got.g, wanted.g), (got.b, wanted.b)] {
                assert!((a - b).abs() < 0.02, "{wanted:?} came back as {got:?} from {bytes:?}");
            }
        }
    }

    #[test]
    fn white_added_on_top_shows_as_more_light_than_asked_for() {
        let format = PixelFormat::rgbw(6500).with_white(WhiteMode::Add);
        let mut bytes = [0u8; 4];
        format.encode(Rgb::new(0.5, 0.5, 0.5), 0.0, &mut bytes);
        assert!(format.decode(&bytes).r > 0.6);
    }

    fn strip_of(format: PixelFormat, white_level: f32) -> Channel {
        let mut ch = Channel::led_strip("Strip", 4, format);
        ch.white_level = white_level;
        ch
    }

    #[test]
    fn a_picked_rgb_colour_is_sent_as_its_three_bytes() {
        let ch = Channel::color("C", ColorMode::rgb());
        assert_eq!(encode_value(&ch, &[1.0, 0.5, 0.0]), vec![255, 128, 0]);
    }

    #[test]
    fn a_blended_white_takes_over_the_part_of_the_colour_it_makes() {
        let format = PixelFormat::grbww(3000, 6500).with_white(WhiteMode::Blend);
        let ch = strip_of(format.clone(), 0.0);
        let bytes = encode_value(&ch, &[1.0, 1.0, 1.0]);
        assert_eq!(bytes.len(), 5);
        let mut expected = [0u8; 5];
        format.encode(Rgb::new(1.0, 1.0, 1.0), 0.0, &mut expected);
        assert_eq!(bytes, expected);
        assert!(bytes[3] > 0 || bytes[4] > 0, "no white in {bytes:?}");
        assert!(bytes[0] < 255, "the colour was not reduced in {bytes:?}");
    }

    #[test]
    fn a_separate_white_uses_the_white_level_of_the_channel() {
        let format = PixelFormat::grbww(3000, 6500).with_white(WhiteMode::Separate);
        let low = encode_value(&strip_of(format.clone(), 0.0), &[0.2, 0.4, 0.6]);
        let high = encode_value(&strip_of(format, 1.0), &[0.2, 0.4, 0.6]);
        assert_eq!(low[..3], high[..3]);
        assert_eq!(&low[3..], &[0, 0]);
        assert!(high[3] > 0 && high[4] > 0, "{high:?}");
    }

    #[test]
    fn a_strip_gets_one_pixel_of_bytes_to_repeat() {
        let ch = strip_of(PixelFormat::grb(), 0.0);
        assert_eq!(encode_value(&ch, &[1.0, 0.0, 0.5]), vec![0, 255, 128]);
    }

    #[test]
    fn pan_and_tilt_are_split_into_coarse_and_fine_bytes() {
        let fine = Channel::pan_tilt("PT", true);
        let bytes = encode_value(&fine, &[0.5, 1.0]);
        assert_eq!(bytes, vec![128, 0, 255, 255]);
        let back = pan_tilt_of(true, &bytes);
        assert!((back[0] - 0.5).abs() < 0.001 && back[1] == 1.0);

        let coarse = Channel::pan_tilt("PT", false);
        let bytes = encode_value(&coarse, &[0.0, 1.0]);
        assert_eq!(bytes, vec![0, 255]);
        assert_eq!(pan_tilt_of(false, &bytes), [0.0, 1.0]);
    }

    #[test]
    fn a_dimmer_level_becomes_one_byte() {
        assert_eq!(encode_value(&Channel::dimmer("D"), &[0.5]), vec![128]);
    }
}
