use egui::{self, Ui};

use crate::objects::channel::{Channel, ChannelKind, ColorMode, PixelChannel, PixelFormat, WhiteMode};
use crate::objects::fixture::Fixture;
use crate::objects::fixture_presets::{self, DEFAULT_PIXELS};
use crate::widgets::setup_ui::{self, ItemHeader, Move};

/// Manages fixture templates (channel definitions, no addresses).
pub struct FixtureManager {
    pub fixtures: Vec<Fixture>,
    next_id: u32,
}

impl FixtureManager {
    pub fn new() -> Self {
        Self { fixtures: Vec::new(), next_id: 1 }
    }

    pub fn from_fixtures(fixtures: Vec<Fixture>) -> Self {
        let next_id = fixtures.iter().map(|f| f.id).max().unwrap_or(0) + 1;
        Self { fixtures, next_id }
    }

    /// `object_fixture_ids`: the template id of every object, to say what uses a template.
    pub fn show(&mut self, ui: &mut Ui, object_fixture_ids: &[u32]) {
        if self.fixtures.is_empty() {
            setup_ui::empty_state(ui, "No fixture types yet. Add one below.");
        }

        let open = setup_ui::open_by_default(self.fixtures.len());
        let mut remove_id = None;
        let mut duplicate_id = None;

        for fixture in &mut self.fixtures {
            let title = fixture.name.clone();
            let delete_hover = setup_ui::delete_hover("Delete fixture type", setup_ui::use_count(fixture.id, object_fixture_ids), "fixture");
            let mut header = ItemHeader::new(&title, &delete_hover);
            header.duplicate = Some("Duplicate fixture type");
            let actions = setup_ui::item_header(ui, fixture.id, open, header, |ui| {
                setup_ui::name_field(ui, &mut fixture.name);
                setup_ui::info_row(ui, "Footprint", &format!("{} DMX channels", fixture.dmx_footprint()));

                ui.add_space(4.0);
                setup_ui::section(ui, "Channels");
                show_channels(ui, fixture);
                ui.add_space(4.0);
            });
            if actions.delete {
                remove_id = Some(fixture.id);
            }
            if actions.duplicate {
                duplicate_id = Some(fixture.id);
            }
        }

        if let Some(id) = remove_id {
            self.fixtures.retain(|f| f.id != id);
        }
        if let Some(id) = duplicate_id {
            self.duplicate(id);
        }

        ui.separator();
        ui.horizontal(|ui| {
            if setup_ui::add_button(ui, "Add fixture type") {
                let id = self.next_id;
                self.next_id += 1;
                let mut fixture = Fixture::new(id, format!("Fixture type {}", id));
                fixture.add_channel(Channel::dimmer("Dimmer"));
                fixture.add_channel(Channel::color("Color", ColorMode::rgb()));
                self.fixtures.push(fixture);
            }
            let items = fixture_presets::presets().iter().enumerate()
                .map(|(i, p)| (i, p.name.to_string()))
                .collect();
            if let Some(i) = setup_ui::add_menu(ui, "add_from_preset", "Add from preset", items) {
                let preset = &fixture_presets::presets()[i];
                self.add(preset.build(DEFAULT_PIXELS, &PixelFormat::rgb()));
            }
        });
    }

    /// Adds a template under a fresh id and returns it. A template with the
    /// same name and channels is used instead of making a twin.
    pub fn add(&mut self, mut fixture: Fixture) -> u32 {
        if let Some(same) = self.fixtures.iter().find(|f| f.name == fixture.name && f.channels == fixture.channels) {
            return same.id;
        }
        fixture.id = self.next_id;
        self.next_id += 1;
        let id = fixture.id;
        self.fixtures.push(fixture);
        id
    }

    /// A copy right after the original, with a fresh id.
    fn duplicate(&mut self, id: u32) {
        let Some(pos) = self.fixtures.iter().position(|f| f.id == id) else { return };
        let mut copy = self.fixtures[pos].clone();
        copy.id = self.next_id;
        self.next_id += 1;
        copy.name = setup_ui::copy_name(&copy.name);
        self.fixtures.insert(pos + 1, copy);
    }
}

/// Every kind a channel can have, with the base name a new one gets.
const NEW_CHANNEL_KINDS: &[(&str, &str)] = &[
    ("Dimmer", "Dimmer"),
    ("Color (RGB, RGBW, ...)", "Color"),
    ("CMY color", "Color"),
    ("Hue and saturation", "Color"),
    ("Pan/tilt", "PanTilt"),
    ("Pan/tilt 16 bit", "PanTilt"),
    ("Raw channels", "Raw"),
    ("LED strip", "Strip"),
];

fn new_channel(kind_index: usize, number: usize) -> Channel {
    let name = format!("{} {}", NEW_CHANNEL_KINDS[kind_index].1, number);
    match kind_index {
        0 => Channel::dimmer(&name),
        1 => Channel::color(&name, ColorMode::rgb()),
        2 => Channel::color(&name, ColorMode::Cmy),
        3 => Channel::color(&name, ColorMode::Hs),
        4 => Channel::pan_tilt(&name, false),
        5 => Channel::pan_tilt(&name, true),
        6 => Channel { name, kind: ChannelKind::Raw { count: 1 }, offset: 0, values: vec![0.0], white_level: 0.0 },
        _ => Channel::led_strip(&name, 60, PixelFormat::rgb()),
    }
}

/// Which entry of `NEW_CHANNEL_KINDS` a channel is.
fn kind_index(kind: &ChannelKind) -> usize {
    match kind {
        ChannelKind::Dimmer => 0,
        ChannelKind::Color { mode: ColorMode::Leds(_) } => 1,
        ChannelKind::Color { mode: ColorMode::Cmy } => 2,
        ChannelKind::Color { mode: ColorMode::Hs } => 3,
        ChannelKind::PanTilt { fine: false } => 4,
        ChannelKind::PanTilt { fine: true } => 5,
        ChannelKind::Raw { .. } => 6,
        ChannelKind::LedStrip { .. } => 7,
    }
}

/// Makes the channel another kind where it stands: name and place stay, the
/// kind starts from its defaults. A strip and a colour hand their layout to
/// each other, since that is the part somebody set up by hand.
fn change_kind(channel: &mut Channel, kind_index: usize) {
    let layout = match &channel.kind {
        ChannelKind::LedStrip { format, .. } | ChannelKind::Color { mode: ColorMode::Leds(format) } => Some(format.clone()),
        _ => None,
    };
    let fresh = new_channel(kind_index, 0);
    channel.kind = fresh.kind;
    channel.values = fresh.values;
    if let Some(layout) = layout {
        match &mut channel.kind {
            ChannelKind::LedStrip { format, .. } | ChannelKind::Color { mode: ColorMode::Leds(format) } => *format = layout,
            _ => {}
        }
    }
}

/// Offsets follow the order of the list, so every change that reorders or
/// removes a channel renumbers them.
fn remove_channel(fixture: &mut Fixture, index: usize) {
    if index < fixture.channels.len() {
        fixture.channels.remove(index);
        fixture.recalc_offsets();
    }
}

fn move_channel(fixture: &mut Fixture, index: usize, mv: Move) {
    if setup_ui::apply_move(&mut fixture.channels, index, mv) {
        fixture.recalc_offsets();
    }
}

fn show_channels(ui: &mut Ui, fixture: &mut Fixture) {
    let mut channels_changed = false;
    let mut remove = None;
    let mut mv = None;
    let n = fixture.channels.len();
    for (i, ch) in fixture.channels.iter_mut().enumerate() {
        ui.push_id(i, |ui| {
            ui.horizontal(|ui| {
                if let Some(m) = setup_ui::move_buttons(ui, i, n) {
                    mv = Some((i, m));
                }
                ui.add(egui::TextEdit::singleline(&mut ch.name).desired_width(110.0));
                let current = kind_index(&ch.kind);
                let mut picked = None;
                egui::ComboBox::from_id_salt("kind")
                    .selected_text(kind_label(&ch.kind))
                    .show_ui(ui, |ui| {
                        for (k, (label, _)) in NEW_CHANNEL_KINDS.iter().enumerate() {
                            if ui.selectable_label(k == current, *label).clicked() && k != current {
                                picked = Some(k);
                            }
                        }
                    })
                    .response
                    .on_hover_text("What this channel is. Changing it keeps the name and the place in the list.");
                if let Some(k) = picked {
                    change_kind(ch, k);
                    channels_changed = true;
                }
                match &mut ch.kind {
                    ChannelKind::LedStrip { count, .. } => {
                        let mut c = *count as i32;
                        if ui.add(egui::DragValue::new(&mut c).range(1..=512).prefix("LEDs ")).changed() {
                            *count = c.max(1) as usize;
                            ch.values.resize(*count * 3, 0.0);
                            channels_changed = true;
                        }

                    }
                    ChannelKind::Raw { count } => {
                        let mut c = *count as i32;
                        if ui.add(setup_ui::unit_drag(&mut c, setup_ui::Unit::Channels).range(1..=512)).changed() {
                            *count = c.max(1) as usize;
                            ch.values.resize(*count, 0.0);
                            channels_changed = true;
                        }
                    }
                    _ => {}
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if setup_ui::delete_button(ui, "Delete channel") {
                        remove = Some(i);
                    }
                });
            });
            let format = match &mut ch.kind {
                ChannelKind::LedStrip { format, .. } => Some(format),
                ChannelKind::Color { mode: ColorMode::Leds(format) } => Some(format),
                _ => None,
            };
            if let Some(format) = format {
                ui.horizontal(|ui| {
                    ui.add_space(24.0);
                    if show_layout(ui, i, format) {
                        channels_changed = true;
                    }
                });
            }
        });
    }
    if channels_changed {
        fixture.recalc_offsets();
    }
    if let Some((i, m)) = mv {
        move_channel(fixture, i, m);
    }
    if let Some(i) = remove {
        remove_channel(fixture, i);
    }

    let kinds = NEW_CHANNEL_KINDS.iter().enumerate().map(|(i, (label, _))| (i, label.to_string())).collect();
    if let Some(k) = setup_ui::add_menu(ui, ("add_channel", fixture.id), "Add channel...", kinds) {
        let number = fixture.channels.len() + 1;
        fixture.add_channel(new_channel(k, number));
    }
}

fn kind_label(kind: &ChannelKind) -> String {
    match kind {
        ChannelKind::Dimmer => "Dimmer".into(),
        ChannelKind::Color { mode } => match mode {
            ColorMode::Leds(format) => format.label(),
            ColorMode::Cmy => "CMY".into(),
            ColorMode::Hs => "H/S".into(),
        },
        ChannelKind::PanTilt { fine } => if *fine { "Pan/tilt 16 bit" } else { "Pan/tilt" }.into(),
        ChannelKind::Raw { .. } => "Raw".into(),
        ChannelKind::LedStrip { .. } => "LED strip".into(),
    }
}

/// The layouts people ask for most.
fn layout_presets() -> [(&'static str, PixelFormat); 7] {
    [
        ("W (one white only)", PixelFormat::new(vec![PixelChannel::White { temperature_k: 2700 }]).with_white(WhiteMode::Brightness)),
        ("RGB", PixelFormat::rgb()),
        ("GRB", PixelFormat::grb()),
        ("RGBW", PixelFormat::rgbw(6500)),
        ("GRBW", PixelFormat::grbw(6500)),
        ("GRBWW", PixelFormat::grbww(3000, 6500)),
        ("RGBWW (warm + cold)", PixelFormat::rgbww(3000, 6500)),
    ]
}

fn white_mode_options() -> [(WhiteMode, &'static str, &'static str); 4] {
    [
        (WhiteMode::Blend, "Blend with colour", "The white LEDs take over the part of the colour they can make and red, green and blue are reduced by it. The colour stays right."),
        (WhiteMode::Add, "Add on top", "Red, green and blue go out as they are and white is added on top: brighter, less saturated."),
        (WhiteMode::Separate, "Separate level", "White is not made from the colour. Its level comes from the White setting of the Effect Stack that writes this fixture."),
        (WhiteMode::Brightness, "Follow brightness", "White is as bright as the strongest of red, green and blue, whatever the colour. For a lamp that is only white: it follows every effect. On a fixture that also has colours it washes saturated ones out."),
    ]
}

/// The row that describes how the LEDs of a pixel are ordered: the letters,
/// presets, one temperature per W and what the whites do. True when the
/// layout changed.
fn show_layout(ui: &mut Ui, index: usize, format: &mut PixelFormat) -> bool {
    let mut changed = false;

    // While the field has focus its text is kept apart, so that an empty
    // field (not a layout) can be typed through on the way to another one.
    let text_id = ui.id().with(("layout_text", index));
    let focused = ui.memory(|m| m.has_focus(text_id));
    let mut text = if focused {
        ui.data_mut(|d| d.get_temp::<String>(text_id)).unwrap_or_else(|| format.label())
    } else {
        format.label()
    };
    let response = ui.add(egui::TextEdit::singleline(&mut text).id(text_id).desired_width(70.0).char_limit(32))
        .on_hover_text("The order of the LEDs, as letters: R, G, B and W (up to 8)");
    if response.changed() {
        let parsed = PixelFormat::from_letters(&text, &format.channels);
        text = parsed.iter().map(|c| c.label()).collect();
        if !parsed.is_empty() && parsed != format.channels {
            format.channels = parsed;
            changed = true;
        }
        ui.data_mut(|d| d.insert_temp(text_id, text));
    }

    egui::ComboBox::from_id_salt(("layout_preset", index))
        .selected_text("Preset")
        .show_ui(ui, |ui| {
            for (label, preset) in layout_presets() {
                if ui.selectable_label(false, label).clicked() {
                    // Only a preset that needs its mode brings one: a layout
                    // picked again must not undo the mode chosen for it.
                    if preset.white != WhiteMode::default() {
                        format.white = preset.white;
                    }
                    format.channels = preset.channels;
                    ui.data_mut(|d| d.remove::<String>(text_id));
                    changed = true;
                }
            }
        });

    let mut n = 0;
    for ch in format.channels.iter_mut() {
        if let PixelChannel::White { temperature_k } = ch {
            n += 1;
            let mut t = i32::from(*temperature_k);
            if ui.add(setup_ui::unit_drag(&mut t, setup_ui::Unit::Kelvin).range(2000..=10000).prefix(format!("W{n} "))).changed() {
                *temperature_k = t.clamp(2000, 10000) as u16;
                changed = true;
            }
        }
    }

    if format.has_white()
        && setup_ui::choice_combo(ui, ("layout_white", index), "White", &mut format.white, &white_mode_options())
    {
        changed = true;
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Fixture {
        let mut f = Fixture::new(1, "Par");
        f.add_channel(Channel::dimmer("Dimmer"));
        f.add_channel(Channel::color("Color", ColorMode::rgb()));
        f.add_channel(Channel::pan_tilt("Pan", false));
        f
    }

    fn offsets(f: &Fixture) -> Vec<u16> {
        f.channels.iter().map(|c| c.offset).collect()
    }

    #[test]
    fn deleting_a_channel_closes_the_gap() {
        let mut f = sample();
        assert_eq!(offsets(&f), [0, 1, 4]);
        remove_channel(&mut f, 1);
        assert_eq!(offsets(&f), [0, 1]);
        assert_eq!(f.dmx_footprint(), 3);
    }

    #[test]
    fn moving_a_channel_renumbers_offsets() {
        let mut f = sample();
        move_channel(&mut f, 1, Move::Down);
        assert_eq!(f.channels[1].name, "Pan");
        assert_eq!(offsets(&f), [0, 1, 3]);
        move_channel(&mut f, 0, Move::Up);
        assert_eq!(offsets(&f), [0, 1, 3]);
    }

    #[test]
    fn a_channel_changes_kind_where_it_stands() {
        let mut f = sample();
        for k in 0..NEW_CHANNEL_KINDS.len() {
            change_kind(&mut f.channels[0], k);
            assert_eq!(kind_index(&f.channels[0].kind), k);
            assert_eq!(f.channels[0].values.len(), new_channel(k, 0).values.len());
        }
        change_kind(&mut f.channels[0], 0);
        f.recalc_offsets();
        assert_eq!((f.channels[0].name.as_str(), offsets(&f)), ("Dimmer", vec![0, 1, 4]));

        // A colour's layout goes along to a strip and back, and not to a dimmer.
        f.channels[1].kind = ChannelKind::Color { mode: ColorMode::Leds(PixelFormat::grbww(3000, 6500)) };
        change_kind(&mut f.channels[1], 7);
        assert!(matches!(&f.channels[1].kind, ChannelKind::LedStrip { format, .. } if format.label() == "GRBWW"));
        change_kind(&mut f.channels[1], 1);
        assert_eq!(kind_label(&f.channels[1].kind), "GRBWW");
        change_kind(&mut f.channels[1], 0);
        change_kind(&mut f.channels[1], 1);
        assert_eq!(kind_label(&f.channels[1].kind), "RGB");
    }

    #[test]
    fn every_new_kind_builds_a_channel() {
        let mut f = Fixture::new(1, "All");
        for k in 0..NEW_CHANNEL_KINDS.len() {
            let n = f.channels.len() + 1;
            f.add_channel(new_channel(k, n));
        }
        assert_eq!(f.channels.len(), NEW_CHANNEL_KINDS.len());
        assert_eq!(f.dmx_footprint(), 1 + 3 + 3 + 2 + 2 + 4 + 1 + 180);
    }

    #[test]
    fn a_colour_channel_is_named_by_its_layout_and_a_changed_layout_moves_the_next_offsets() {
        let mut f = sample();
        assert_eq!(kind_label(&f.channels[1].kind), "RGB");
        assert_eq!(offsets(&f), [0, 1, 4]);
        f.channels[1].kind = ChannelKind::Color { mode: ColorMode::Leds(PixelFormat::grbww(3000, 6500)) };
        f.recalc_offsets();
        assert_eq!(kind_label(&f.channels[1].kind), "GRBWW");
        assert_eq!(offsets(&f), [0, 1, 6]);
        assert_eq!(f.dmx_footprint(), 8);
    }

    #[test]
    fn presets_and_typed_layouts_agree() {
        for (label, preset) in layout_presets() {
            if !label.contains(' ') {
                assert_eq!(preset.label(), label);
            }
            assert_eq!(PixelFormat::from_letters(&preset.label(), &preset.channels), preset.channels);
        }
    }

    #[test]
    fn adding_the_same_preset_twice_reuses_the_template() {
        let mut m = FixtureManager::from_fixtures(vec![sample()]);
        let a = m.add(fixture_presets::rgb());
        let b = m.add(fixture_presets::rgb());
        assert_eq!(a, b);
        assert_eq!(m.fixtures.len(), 2);
        assert_eq!(a, 2);
        let strip = m.add(fixture_presets::led_strip(10, PixelFormat::grb()));
        assert_ne!(strip, a);
        assert_ne!(m.add(fixture_presets::led_strip(11, PixelFormat::grb())), strip);
    }

    #[test]
    fn duplicate_gets_a_fresh_id_and_name() {
        let mut m = FixtureManager::from_fixtures(vec![sample()]);
        m.duplicate(1);
        assert_eq!(m.fixtures.len(), 2);
        assert_eq!(m.fixtures[1].id, 2);
        assert_eq!(m.fixtures[1].name, "Par copy");
        assert_eq!(m.fixtures[1].channels, m.fixtures[0].channels);
    }
}
