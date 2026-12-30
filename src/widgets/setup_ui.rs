//! Building blocks shared by the tabs of the Setup window, so that adding,
//! deleting, duplicating, reordering and status look and read the same
//! everywhere.

use std::hash::Hash;
use std::time::Duration;

use egui::collapsing_header::{paint_default_icon, CollapsingState};
use egui::{Align, Layout, Response, RichText, Sense, Ui, Vec2};
use egui_phosphor::regular as icon;

use crate::theme;

/// How long a destructive button stays armed after its first click.
const CONFIRM_SECS: f64 = 4.0;

// ---------------------------------------------------------------------------
// Buttons
// ---------------------------------------------------------------------------

/// The one style of "add something": a plus and a sentence-case caption.
pub fn add_button(ui: &mut Ui, caption: &str) -> bool {
    ui.button(format!("{} {}", icon::PLUS, caption)).clicked()
}

/// A small X that says what it deletes. Returns true when clicked.
pub fn delete_button(ui: &mut Ui, hover: &str) -> bool {
    ui.small_button(icon::X).on_hover_text(hover).clicked()
}

/// A small counter-clockwise arrow that hands overridden values back.
pub fn release_button(ui: &mut Ui, hover: &str) -> bool {
    ui.small_button(icon::ARROW_COUNTER_CLOCKWISE).on_hover_text(hover).clicked()
}

/// The desk's highlight switch: true when clicked. `on` draws it lit (the
/// button of what is being identified). `hover` says what it does, or why it
/// cannot while `enabled` is false.
pub fn identify_toggle(ui: &mut Ui, on: bool, enabled: bool, hover: &str) -> bool {
    toggle_button(ui, icon::LIGHTBULB.to_string(), true, on, enabled, hover)
}

/// The same with a caption, for a bar of bulk actions.
pub fn identify_toggle_captioned(ui: &mut Ui, caption: &str, on: bool, enabled: bool, hover: &str) -> bool {
    toggle_button(ui, format!("{} {}", icon::LIGHTBULB, caption), false, on, enabled, hover)
}

fn toggle_button(ui: &mut Ui, caption: String, small: bool, on: bool, enabled: bool, hover: &str) -> bool {
    let text = if on {
        RichText::new(caption).color(theme::IDENTIFY_ON).strong()
    } else {
        RichText::new(caption)
    };
    let mut button = egui::Button::new(text);
    if on {
        button = button.fill(theme::IDENTIFY);
    }
    if small {
        button = button.small();
    }
    let response = ui.add_enabled(enabled, button);
    let clicked = response.clicked();
    if enabled {
        response.on_hover_text(hover);
    } else {
        response.on_disabled_hover_text(hover);
    }
    clicked
}

/// Hover text of an Identify switch for `what` ("this fixture", "the group").
pub fn identify_hover(what: &str, on: bool, blocked: Option<&str>) -> String {
    let main = if on {
        format!("Identify is on for {what}: click to turn it off")
    } else {
        format!("Identify: lights {what} until you click again")
    };
    blocked.map_or(main.clone(), |b| format!("{main}\n{b}"))
}

pub fn duplicate_button(ui: &mut Ui, hover: &str) -> bool {
    ui.small_button(icon::COPY).on_hover_text(hover).clicked()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Move {
    Up,
    Down,
}

/// Up and down arrows for the row at `index` of `len`. The arrow that cannot
/// act is greyed out rather than hidden, so the buttons stay in their place.
pub fn move_buttons(ui: &mut Ui, index: usize, len: usize) -> Option<Move> {
    let mut mv = None;
    if ui
        .add_enabled(index > 0, egui::Button::new(icon::ARROW_UP).small())
        .on_hover_text("Move up")
        .clicked()
    {
        mv = Some(Move::Up);
    }
    if ui
        .add_enabled(index + 1 < len, egui::Button::new(icon::ARROW_DOWN).small())
        .on_hover_text("Move down")
        .clicked()
    {
        mv = Some(Move::Down);
    }
    mv
}

/// Carries out a `Move` on a list. Returns false when it would fall off the end.
pub fn apply_move<T>(items: &mut [T], index: usize, mv: Move) -> bool {
    let other = match mv {
        Move::Up if index > 0 => index - 1,
        Move::Down if index + 1 < items.len() => index + 1,
        _ => return false,
    };
    items.swap(index, other);
    true
}

/// A button that needs a second click within a few seconds, for things that
/// replace work. Returns true on the confirming click.
pub fn confirm_button(ui: &mut Ui, id: impl Hash, label: &str, confirm_label: &str, hover: &str) -> bool {
    let id = ui.make_persistent_id(("confirm_button", id));
    let now = ui.input(|i| i.time);
    let armed_at: Option<f64> = ui.data(|d| d.get_temp(id));
    if let Some(t) = armed_at
        && now - t < CONFIRM_SECS
    {
        ui.ctx().request_repaint_after(Duration::from_millis(250));
        let confirm = ui.button(RichText::new(confirm_label).color(theme::SEM_DANGER));
        if confirm.clicked() {
            ui.data_mut(|d| d.remove_temp::<f64>(id));
            return true;
        }
        return false;
    }
    if ui.button(label).on_hover_text(hover).clicked() {
        ui.data_mut(|d| d.insert_temp(id, now));
    }
    false
}

/// A dropdown that works as an "Add ..." button: it lists what can be added
/// and returns the pick. Scales to many candidates, unlike a button each.
pub fn add_menu<T>(ui: &mut Ui, id: impl Hash, caption: &str, items: Vec<(T, String)>) -> Option<T> {
    let mut picked = None;
    egui::ComboBox::from_id_salt(id)
        .selected_text(format!("{} {}", icon::PLUS, caption))
        .show_ui(ui, |ui| {
            for (value, label) in items {
                if ui.selectable_label(false, label).clicked() {
                    picked = Some(value);
                }
            }
        });
    picked
}

/// A labelled dropdown for a mode setting, like the generic Choice rows of the
/// inspector. Each option is (value, caption, hover text); an empty hover text
/// shows none. Returns true when another option was picked.
pub fn choice_combo<T: PartialEq + Copy>(
    ui: &mut Ui,
    id: impl Hash,
    label: &str,
    current: &mut T,
    options: &[(T, &str, &str)],
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(label);
        let shown = options.iter().find(|o| o.0 == *current).map_or("?", |o| o.1);
        egui::ComboBox::from_id_salt(id).selected_text(shown).show_ui(ui, |ui| {
            for (value, caption, hover) in options {
                let mut r = ui.selectable_label(*current == *value, *caption);
                if !hover.is_empty() {
                    r = r.on_hover_text(*hover);
                }
                if r.clicked() && *current != *value {
                    *current = *value;
                    changed = true;
                }
            }
        });
    });
    changed
}

// ---------------------------------------------------------------------------
// Numbers
// ---------------------------------------------------------------------------

/// The units a number field can carry, written the same way everywhere. Add
/// percent here when a field needs it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Unit {
    Milliseconds,
    Seconds,
    Kelvin,
    Channels,
    FramesPerSecond,
}

impl Unit {
    pub fn suffix(self) -> &'static str {
        match self {
            Unit::Milliseconds => " ms",
            Unit::Seconds => " s",
            Unit::Kelvin => " K",
            Unit::Channels => " ch",
            Unit::FramesPerSecond => " fps",
        }
    }
}

/// A drag field with a unit after the number. Returns the `DragValue` so the
/// caller can still set range, speed and decimals.
pub fn unit_drag<N: egui::emath::Numeric>(value: &mut N, unit: Unit) -> egui::DragValue<'_> {
    egui::DragValue::new(value).suffix(unit.suffix())
}

// ---------------------------------------------------------------------------
// Text
// ---------------------------------------------------------------------------

pub fn empty_state(ui: &mut Ui, text: &str) {
    ui.colored_label(theme::TEXT_DIM, text);
}

pub fn section(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).strong());
}

/// "Name" and a text box on one line. Returns true when edited.
pub fn name_field(ui: &mut Ui, name: &mut String) -> bool {
    ui.horizontal(|ui| {
        ui.label("Name");
        ui.text_edit_singleline(name).changed()
    })
    .inner
}

/// A dim "label value" line, for facts the user cannot edit.
pub fn info_row(ui: &mut Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.colored_label(theme::TEXT_DIM, label);
        ui.label(value);
    });
}

/// What a reference to something deleted shows instead of its name.
pub const MISSING: &str = "(missing)";

/// How many entries of `refs` point at `id`. A panel is handed the ids that
/// the things using it refer to (every object's template id, say).
pub fn use_count(id: u32, refs: &[u32]) -> usize {
    refs.iter().filter(|r| **r == id).count()
}

/// Hover text of a delete button that says what still uses the thing, e.g.
/// "Delete template (used by 3 objects)". `noun` is the singular of the user.
pub fn delete_hover(base: &str, uses: usize, noun: &str) -> String {
    match uses {
        0 => base.to_string(),
        1 => format!("{base} (used by 1 {noun})"),
        n => format!("{base} (used by {n} {noun}s)"),
    }
}

/// The name a duplicate gets.
pub fn copy_name(name: &str) -> String {
    format!("{} copy", name)
}

// ---------------------------------------------------------------------------
// Status
// ---------------------------------------------------------------------------

/// The four states a thing connected to the outside can be in. Every tab uses
/// these words, whatever its own model calls them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Connected,
    Waiting,
    Disabled,
    NoMapping,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Status::Connected => "Connected",
            Status::Waiting => "Waiting",
            Status::Disabled => "Disabled",
            Status::NoMapping => "No mapping",
        }
    }

    pub fn color(self) -> egui::Color32 {
        match self {
            Status::Connected => theme::SEM_SUCCESS,
            Status::Waiting => theme::SEM_WARNING,
            Status::Disabled | Status::NoMapping => theme::TEXT_DIM,
        }
    }
}

// ---------------------------------------------------------------------------
// Live feedback: level meter, activity light, rates
// ---------------------------------------------------------------------------

/// Where the meter turns amber and red, as fractions of its length (about
/// -18 dB and -3 dB on the scale of `level_from_peak`).
const METER_AMBER_FROM: f32 = 0.7;
const METER_RED_FROM: f32 = 0.95;
/// The scale of a meter reaches this far down, in dB.
const METER_FLOOR_DB: f32 = 60.0;
/// How fast the bar falls back, in full scales per second.
const METER_FALL_PER_SEC: f32 = 1.5;
/// How long the peak mark stays before it falls.
const METER_PEAK_HOLD_SECS: f64 = 1.0;
/// An activity light is gone this long after its event.
const LIGHT_FADE_SECS: f64 = 0.5;

/// A linear peak (0..1 is full scale) on the meter's dB scale, 0..1.
pub fn level_from_peak(peak: f32) -> f32 {
    if peak <= 0.0 {
        return 0.0;
    }
    ((20.0 * peak.log10() + METER_FLOOR_DB) / METER_FLOOR_DB).clamp(0.0, 1.0)
}

/// What a meter shows: a bar that jumps up and falls back, and a mark that
/// holds the highest recent value. Pure, so the timing can be tested.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MeterState {
    pub level: f32,
    pub peak: f32,
    last_time: f64,
    peak_time: f64,
}

impl MeterState {
    /// `raw` is the newest reading on the meter's 0..1 scale, `now` in seconds.
    pub fn update(&mut self, raw: f32, now: f64) {
        let dt = (now - self.last_time).max(0.0) as f32;
        self.last_time = now;
        let fall = METER_FALL_PER_SEC * dt;
        self.level = raw.max(self.level - fall);
        if raw >= self.peak {
            self.peak = raw;
            self.peak_time = now;
        } else if now - self.peak_time > METER_PEAK_HOLD_SECS {
            self.peak = raw.max(self.peak - fall);
        }
    }
}

/// Brightness of an activity light 0..1: full right at the event, linear down
/// to nothing after `LIGHT_FADE_SECS`. None means it never happened.
pub fn light_intensity(seconds_since_event: Option<f64>) -> f32 {
    match seconds_since_event {
        Some(t) if t >= 0.0 => (1.0 - t / LIGHT_FADE_SECS).clamp(0.0, 1.0) as f32,
        Some(_) => 1.0,
        None => 0.0,
    }
}

const RATE_WINDOW_SECS: f64 = 0.5;

/// Events per second from a counter that only grows, measured over windows of
/// at least half a second so a 44 Hz stream does not flicker between 43 and 45.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RateTracker {
    window_start: f64,
    window_count: u64,
    pub rate: f64,
    primed: bool,
}

impl RateTracker {
    pub fn update(&mut self, now: f64, count: u64) -> f64 {
        // A counter that went down belongs to a replaced source: start over.
        if !self.primed || count < self.window_count {
            *self = Self { window_start: now, window_count: count, rate: 0.0, primed: true };
            return 0.0;
        }
        let dt = now - self.window_start;
        if dt >= RATE_WINDOW_SECS {
            self.rate = (count - self.window_count) as f64 / dt;
            self.window_start = now;
            self.window_count = count;
        }
        self.rate
    }
}

/// The rate of `count` for the thing identified by `id`, kept between frames.
pub fn counter_rate(ui: &Ui, id: impl Hash, count: u64) -> f64 {
    let id = ui.make_persistent_id(("rate", id));
    let now = ui.input(|i| i.time);
    ui.data_mut(|d| d.get_temp_mut_or_default::<RateTracker>(id).update(now, count))
}

/// Takes a new reading (linear peak, 0..1 full scale) for the meter of `id`
/// and returns what to draw: (bar, held peak) on the dB scale.
pub fn meter_levels(ui: &Ui, id: impl Hash, peak: f32) -> (f32, f32) {
    let id = ui.make_persistent_id(("meter", id));
    let now = ui.input(|i| i.time);
    ui.data_mut(|d| {
        let m = d.get_temp_mut_or_default::<MeterState>(id);
        m.update(level_from_peak(peak), now);
        (m.level, m.peak)
    })
}

const METER_SIZE: Vec2 = Vec2::new(96.0, 8.0);

/// A small horizontal level meter, green into amber into red. `level` and
/// `peak_hold` are 0..1 on the meter's scale (see `meter_levels`).
pub fn level_meter(ui: &mut Ui, level: f32, peak_hold: f32) -> Response {
    let (resp, painter) = ui.allocate_painter(METER_SIZE, Sense::hover());
    let r = resp.rect;
    painter.rect_filled(r, 2.0, theme::BG_DEEP);
    let at = |f: f32| r.min.x + r.width() * f.clamp(0.0, 1.0);
    let zones = [
        (0.0, METER_AMBER_FROM, theme::SEM_SUCCESS),
        (METER_AMBER_FROM, METER_RED_FROM, theme::SEM_WARNING),
        (METER_RED_FROM, 1.0, theme::SEM_DANGER),
    ];
    for (from, to, color) in zones {
        let to = to.min(level);
        if to > from {
            painter.rect_filled(egui::Rect::from_min_max(egui::pos2(at(from), r.min.y), egui::pos2(at(to), r.max.y)), 0.0, color);
        }
    }
    if peak_hold > 0.01 {
        let color = if peak_hold >= METER_RED_FROM {
            theme::SEM_DANGER
        } else if peak_hold >= METER_AMBER_FROM {
            theme::SEM_WARNING
        } else {
            theme::SEM_SUCCESS
        };
        let x = at(peak_hold).min(r.max.x - 1.0);
        painter.line_segment([egui::pos2(x, r.min.y), egui::pos2(x, r.max.y)], egui::Stroke::new(2.0_f32, color));
    }
    painter.rect_stroke(r, 2.0, egui::Stroke::new(1.0_f32, theme::STROKE), egui::StrokeKind::Inside);
    resp
}

/// A small dot that lights up when something just happened and fades out in
/// half a second. `seconds_since_last_event` is None when nothing ever did.
pub fn activity_light(ui: &mut Ui, seconds_since_last_event: Option<f64>) -> Response {
    let (resp, painter) = ui.allocate_painter(Vec2::splat(12.0), Sense::hover());
    let color = theme::mix_color(theme::STROKE, theme::SEM_SUCCESS, light_intensity(seconds_since_last_event));
    painter.circle_filled(resp.rect.center(), 4.5, color);
    resp
}

/// Hover text for an activity light: when the last event was.
pub fn last_event_text(seconds_since_last_event: Option<f64>, what: &str) -> String {
    match seconds_since_last_event {
        None => format!("No {what} yet"),
        Some(t) if t < 1.0 => format!("Last {what} just now"),
        Some(t) if t < 60.0 => format!("Last {what} {t:.0} s ago"),
        Some(t) => format!("Last {what} {:.0} min ago", t / 60.0),
    }
}

/// Returns the label's response so a caller can attach a hover text.
pub fn status_badge(ui: &mut Ui, status: Status) -> Response {
    ui.colored_label(status.color(), status.label())
}

/// The one wording for hardware that is set up but not present, or none when
/// everything is there. Status bar and both hardware tabs show this text.
pub fn not_found_text(missing: &[String]) -> Option<String> {
    if missing.is_empty() {
        None
    } else {
        Some(format!("Not found: {}", missing.join(", ")))
    }
}

/// The Rescan button of the hardware tabs. Returns true when clicked; the app
/// then rescans controllers, audio inputs and MIDI together.
pub fn rescan_button(ui: &mut Ui) -> bool {
    ui.button(format!("{} Rescan", icon::ARROWS_CLOCKWISE))
        .on_hover_text("Look again for controllers, audio inputs and MIDI devices")
        .clicked()
}

/// Rescan button plus the "Not found" banner. Returns true when Rescan was clicked.
pub fn hardware_bar(ui: &mut Ui, missing: &[String]) -> bool {
    ui.horizontal(|ui| {
        let clicked = rescan_button(ui);
        if let Some(text) = not_found_text(missing) {
            ui.colored_label(theme::SEM_WARNING, text);
        }
        clicked
    })
    .inner
}

// ---------------------------------------------------------------------------
// Collapsible item
// ---------------------------------------------------------------------------

/// Live feedback in an item's header row.
#[derive(Clone, Copy, Debug)]
pub enum Live {
    Meter { level: f32, peak: f32 },
    Activity { seconds_since: Option<f64>, what: &'static str },
}

/// What goes into the header row of a collapsible item. The name is edited
/// inside the body, the header only shows it.
pub struct ItemHeader<'a> {
    /// A meter or light shown left of the status.
    pub live: Option<Live>,
    pub title: &'a str,
    pub status: Option<Status>,
    /// Shows an "Enabled" checkbox with this value.
    pub enabled: Option<bool>,
    /// Hover text of the duplicate button; none for items that cannot be copied.
    pub duplicate: Option<&'a str>,
    pub delete: &'a str,
}

impl<'a> ItemHeader<'a> {
    pub fn new(title: &'a str, delete: &'a str) -> Self {
        Self { title, live: None, status: None, enabled: None, duplicate: None, delete }
    }
}

#[derive(Default)]
pub struct HeaderActions {
    pub delete: bool,
    pub duplicate: bool,
    /// The new value when the Enabled checkbox was toggled.
    pub enabled: Option<bool>,
}

/// How many items start open: all of them when there is only one.
pub fn open_by_default(item_count: usize) -> bool {
    item_count == 1
}

/// A collapsible item: arrow and name on the left, then on the right status,
/// enabled, duplicate and delete. Clicking the name opens and closes it.
pub fn item_header(
    ui: &mut Ui,
    id: impl Hash,
    default_open: bool,
    header: ItemHeader,
    body: impl FnOnce(&mut Ui),
) -> HeaderActions {
    let state_id = ui.make_persistent_id(("setup_item", id));
    let mut state = CollapsingState::load_with_default_open(ui.ctx(), state_id, default_open);
    let mut actions = HeaderActions::default();

    let row = ui.horizontal(|ui| {
        let prev_spacing = ui.spacing().item_spacing.x;
        ui.spacing_mut().item_spacing.x = 0.0;
        state.show_toggle_button(ui, paint_default_icon);
        ui.spacing_mut().item_spacing.x = prev_spacing;

        let title = if header.title.is_empty() { "(unnamed)" } else { header.title };
        let name = ui.add(egui::Label::new(RichText::new(title).strong()).sense(egui::Sense::click()));
        if name.clicked() {
            state.toggle(ui);
        }

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if delete_button(ui, header.delete) {
                actions.delete = true;
            }
            if let Some(hover) = header.duplicate
                && duplicate_button(ui, hover)
            {
                actions.duplicate = true;
            }
            if let Some(on) = header.enabled {
                let mut v = on;
                if ui.checkbox(&mut v, "Enabled").changed() {
                    actions.enabled = Some(v);
                }
            }
            if let Some(status) = header.status {
                status_badge(ui, status);
            }
            match header.live {
                Some(Live::Meter { level, peak }) => {
                    level_meter(ui, level, peak).on_hover_text("Input level");
                }
                Some(Live::Activity { seconds_since, what }) => {
                    activity_light(ui, seconds_since).on_hover_text(last_event_text(seconds_since, what));
                }
                None => {}
            }
        });
    });

    // Scoped by the item, so widgets in two bodies never share an id.
    state.show_body_indented(&row.response, ui, |ui| {
        ui.push_id(state_id, body);
    });
    actions
}

// ---------------------------------------------------------------------------
// DMX address
// ---------------------------------------------------------------------------

/// Net, subnet and universe as `net.sub.universe`, the order Art-Net writes a
/// port address in. Returns true when any of them changed.
pub fn dmx_address(ui: &mut Ui, net: &mut u8, sub: &mut u8, universe: &mut u8) -> bool {
    fn part(ui: &mut Ui, value: &mut u8, max: i32, name: &str) -> bool {
        let mut v = i32::from(*value);
        let changed = ui.add(egui::DragValue::new(&mut v).range(0..=max)).on_hover_text(name).changed();
        if changed {
            *value = v as u8;
        }
        changed
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let mut changed = part(ui, net, 127, "Net");
        ui.label(".");
        changed |= part(ui, sub, 15, "Subnet");
        ui.label(".");
        changed |= part(ui, universe, 15, "Universe");
        changed
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn move_swaps_neighbours() {
        let mut v = vec![1, 2, 3];
        assert!(apply_move(&mut v, 1, Move::Up));
        assert_eq!(v, [2, 1, 3]);
        assert!(apply_move(&mut v, 1, Move::Down));
        assert_eq!(v, [2, 3, 1]);
    }

    #[test]
    fn move_stops_at_the_ends() {
        let mut v = vec![1, 2];
        assert!(!apply_move(&mut v, 0, Move::Up));
        assert!(!apply_move(&mut v, 1, Move::Down));
        assert_eq!(v, [1, 2]);
    }

    #[test]
    fn units_are_written_with_a_space_before_them() {
        assert_eq!(Unit::Milliseconds.suffix(), " ms");
        assert_eq!(Unit::Seconds.suffix(), " s");
        assert_eq!(Unit::Kelvin.suffix(), " K");
    }

    #[test]
    fn copies_are_named_copy() {
        assert_eq!(copy_name("Par"), "Par copy");
    }

    #[test]
    fn not_found_text_lists_names_or_nothing() {
        assert_eq!(not_found_text(&[]), None);
        let m = vec!["X1".to_string(), "Mic".to_string()];
        assert_eq!(not_found_text(&m).as_deref(), Some("Not found: X1, Mic"));
    }

    #[test]
    fn counts_only_matching_references() {
        assert_eq!(use_count(2, &[1, 2, 2, 3]), 2);
        assert_eq!(use_count(9, &[1, 2]), 0);
        assert_eq!(use_count(1, &[]), 0);
    }

    #[test]
    fn delete_hover_names_the_users() {
        assert_eq!(delete_hover("Delete template", 0, "object"), "Delete template");
        assert_eq!(delete_hover("Delete template", 1, "object"), "Delete template (used by 1 object)");
        assert_eq!(delete_hover("Delete template", 3, "object"), "Delete template (used by 3 objects)");
    }

    #[test]
    fn the_light_is_full_at_the_event_and_gone_after_half_a_second() {
        assert_eq!(light_intensity(None), 0.0);
        assert_eq!(light_intensity(Some(0.0)), 1.0);
        assert!((light_intensity(Some(0.25)) - 0.5).abs() < 1e-6);
        assert_eq!(light_intensity(Some(0.5)), 0.0);
        assert_eq!(light_intensity(Some(30.0)), 0.0);
    }

    #[test]
    fn the_meter_scale_runs_from_minus_60_db_to_full_scale() {
        assert_eq!(level_from_peak(0.0), 0.0);
        assert_eq!(level_from_peak(0.0001), 0.0);
        assert!((level_from_peak(1.0) - 1.0).abs() < 1e-6);
        assert!((level_from_peak(0.5) - (1.0 - 6.0206 / 60.0)).abs() < 1e-3);
        assert_eq!(level_from_peak(4.0), 1.0);
    }

    #[test]
    fn the_bar_jumps_up_and_falls_the_peak_holds_then_falls() {
        let mut m = MeterState::default();
        m.update(0.8, 10.0);
        assert_eq!((m.level, m.peak), (0.8, 0.8));
        m.update(0.0, 10.2);
        assert!((m.level - 0.5).abs() < 1e-5, "{}", m.level);
        assert_eq!(m.peak, 0.8);
        m.update(0.0, 11.5);
        assert!(m.peak < 0.8);
        m.update(0.0, 20.0);
        assert_eq!((m.level, m.peak), (0.0, 0.0));
    }

    #[test]
    fn a_rate_is_the_count_over_the_window() {
        let mut r = RateTracker::default();
        assert_eq!(r.update(0.0, 100), 0.0);
        assert_eq!(r.update(0.2, 108), 0.0);
        assert!((r.update(1.0, 144) - 44.0).abs() < 1e-9);
        assert!((r.update(1.2, 153) - 44.0).abs() < 1e-9);
    }

    #[test]
    fn a_counter_that_restarts_starts_the_rate_over() {
        let mut r = RateTracker::default();
        r.update(0.0, 0);
        r.update(1.0, 44);
        assert_eq!(r.update(2.0, 3), 0.0);
        assert!((r.update(3.0, 47) - 44.0).abs() < 1e-9);
    }

    #[test]
    fn last_event_is_told_in_plain_words() {
        assert_eq!(last_event_text(None, "message"), "No message yet");
        assert_eq!(last_event_text(Some(0.3), "message"), "Last message just now");
        assert_eq!(last_event_text(Some(12.4), "message"), "Last message 12 s ago");
        assert_eq!(last_event_text(Some(130.0), "packet"), "Last packet 2 min ago");
    }

    #[test]
    fn single_item_starts_open() {
        assert!(open_by_default(1));
        assert!(!open_by_default(0));
        assert!(!open_by_default(2));
    }
}

/// Ticked rows of a table, for tables whose rows live elsewhere (a hub, a
/// manager) and so have no struct of their own to keep a selection in. The
/// rule that goes with it: an edit made on a ticked row is made on every
/// ticked row (`targets`); an edit on another row is that row's alone.
#[derive(Clone, Default)]
pub struct RowSelection {
    selected: Vec<u32>,
    last_clicked: Option<u32>,
}

impl RowSelection {
    /// The selection kept under `id`, without the rows that are gone.
    pub fn load(ui: &Ui, id: egui::Id, order: &[u32]) -> Self {
        let mut selection: Self = ui.data(|d| d.get_temp(id)).unwrap_or_default();
        selection.selected.retain(|s| order.contains(s));
        selection
    }

    pub fn store(self, ui: &Ui, id: egui::Id) {
        ui.data_mut(|d| d.insert_temp(id, self));
    }

    pub fn len(&self) -> usize {
        self.selected.len()
    }

    pub fn contains(&self, id: u32) -> bool {
        self.selected.contains(&id)
    }

    pub fn clear(&mut self) {
        self.selected.clear();
    }

    /// The rows an edit on row `id` is for.
    pub fn targets(&self, id: u32) -> Vec<u32> {
        if self.contains(id) { self.selected.clone() } else { vec![id] }
    }

    /// The checkbox of the header: all or none.
    pub fn header_checkbox(&mut self, ui: &mut Ui, order: &[u32]) {
        let mut on = !order.is_empty() && self.selected.len() == order.len();
        if ui.checkbox(&mut on, "").on_hover_text("Select all or none").changed() {
            self.selected = if on { order.to_vec() } else { Vec::new() };
        }
    }

    /// The checkbox of row `id`; Shift+click takes the rows since the last click along.
    pub fn row_checkbox(&mut self, ui: &mut Ui, order: &[u32], id: u32) {
        ui.push_id(("select", id), |ui| {
            let mut on = self.contains(id);
            let hover = "Select; Shift+click selects a range. A change made on a selected row is made on all selected rows";
            if ui.checkbox(&mut on, "").on_hover_text(hover).changed() {
                let range = ui.input(|i| i.modifiers.shift);
                crate::objects::patch::click_select(&mut self.selected, order, &mut self.last_clicked, id, on, range);
            }
        });
    }
}

#[cfg(test)]
mod row_selection_tests {
    use super::RowSelection;

    #[test]
    fn an_edit_on_a_selected_row_is_for_all_selected_and_otherwise_for_that_row() {
        let s = RowSelection { selected: vec![2, 5, 7], last_clicked: None };
        assert_eq!(s.targets(5), [2, 5, 7]);
        assert_eq!(s.targets(3), [3]);
        assert_eq!(RowSelection::default().targets(3), [3]);
    }
}
