//! "Which one is this?": a lighting desk's highlight. A button turns it on and
//! the same button turns it off: the objects asked for go to full white and
//! full dimmer through the same per-byte overrides the DMX monitor uses, and
//! when it ends every byte goes back to what it was before, which may be an
//! override the user made in the monitor.
//!
//! All of it runs on the UI thread; the overrides are read by the engine's
//! DMX tick from the shared state, so nothing here waits for the engine.

use std::collections::{HashMap, HashSet};

use egui::Ui;
use egui_phosphor::regular as icon;

use crate::dmx_io::{DmxSharedState, SharedDmxState, UniverseKey};
use crate::objects::channel::{Channel, ChannelKind};
use crate::objects::group::Group;
use crate::objects::object::Object;
use crate::theme;

/// 0..1, a slow swell. Asks for repaints, so call it only while something shows it.
fn pulse(ctx: &egui::Context) -> f32 {
    ctx.request_repaint_after(std::time::Duration::from_millis(40));
    0.5 + 0.5 * (ctx.input(|i| i.time) as f32 * std::f32::consts::TAU * 0.7).sin()
}

/// The bytes a channel would send for `values` (its own meaning: RGB for a
/// colour or one strip pixel, a level for a dimmer, pan and tilt), made by the
/// same `Channel::write_dmx` the live output uses, so white modes, CMY, 16 bit
/// and the white level of a Separate layout come out exactly as on the wire.
/// A strip yields the bytes of ONE pixel.
pub fn encode_value(channel: &Channel, values: &[f32]) -> Vec<u8> {
    let kind = match &channel.kind {
        ChannelKind::LedStrip { format, .. } => ChannelKind::LedStrip { count: 1, format: format.clone() },
        other => other.clone(),
    };
    let probe = Channel { name: String::new(), kind, offset: 0, values: values.to_vec(), white_level: channel.white_level };
    let mut buf = [0u8; 512];
    probe.write_dmx(&mut buf, 0);
    buf[..probe.kind.dmx_channel_count().min(512)].to_vec()
}

/// What an object sends when it is "full": (0-based channel in its universe,
/// byte). Colours are white, dimmers 1.0, every pixel of a strip white; pan,
/// tilt and raw channels are not part of it. The white level of a Separate
/// layout is 1.0 too, since the live level belongs to the stack that is not
/// asked here.
pub fn full_bytes(object: &Object) -> Vec<(usize, u8)> {
    let base = object.address.base_offset() as usize;
    let mut out = Vec::new();
    for channel in &object.channels {
        let start = base + channel.offset as usize;
        let bytes: Vec<u8> = match &channel.kind {
            ChannelKind::Dimmer => encode_value(channel, &[1.0]),
            ChannelKind::Color { .. } => encode_value(&lit(channel), &[1.0, 1.0, 1.0]),
            ChannelKind::LedStrip { format, .. } if format.bytes_per_pixel() > 0 => {
                let pixel = encode_value(&lit(channel), &[1.0, 1.0, 1.0]);
                pixel.into_iter().cycle().take(channel.kind.dmx_channel_count()).collect()
            }
            _ => continue,
        };
        out.extend((start..512).zip(bytes));
    }
    out
}

fn lit(channel: &Channel) -> Channel {
    Channel { white_level: 1.0, ..channel.clone() }
}

/// The bytes to override for the objects of `ids` that are sent somewhere.
pub fn wanted_bytes(objects: &[Object], ids: &[u32]) -> Vec<(UniverseKey, usize, u8)> {
    objects.iter()
        .filter(|o| o.interface_id != 0 && ids.contains(&o.id))
        .flat_map(|o| {
            let key = UniverseKey::of(o);
            full_bytes(o).into_iter().map(move |(ch, byte)| (key, ch, byte))
        })
        .collect()
}

/// What identify is lit for. Equality is what tells a button whether it is the
/// lit one, so each button builds the same value every frame.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Target {
    Fixture(u32),
    /// The ticked rows, sorted: a snapshot, so ticking another row later does
    /// not change what is lit under the user's hands.
    Selection(Vec<u32>),
    /// Follows the group's members as they change.
    Group(u32),
    /// One member of a group, as picked in its Space picture.
    Member { group: u32, object: u32 },
}

impl Target {
    pub fn selection(ids: &[u32]) -> Self {
        let mut ids = ids.to_vec();
        ids.sort_unstable();
        ids.dedup();
        Target::Selection(ids)
    }
}

/// The objects a target stands for right now, or None when what it names is
/// gone (deleted fixture or group, a member that left its group).
pub fn resolve(target: &Target, objects: &[Object], groups: &[Group]) -> Option<Vec<u32>> {
    let exists = |id: &u32| objects.iter().any(|o| o.id == *id);
    match target {
        Target::Fixture(id) => exists(id).then(|| vec![*id]),
        Target::Selection(ids) => {
            let alive: Vec<u32> = ids.iter().copied().filter(exists).collect();
            (!alive.is_empty()).then_some(alive)
        }
        Target::Group(gid) => groups
            .iter()
            .find(|g| g.id == *gid)
            .map(|g| g.object_ids.iter().copied().filter(exists).collect()),
        Target::Member { group, object } => groups
            .iter()
            .find(|g| g.id == *group && g.object_ids.contains(object))
            .and_then(|_| exists(object).then(|| vec![*object])),
    }
}

/// The ones of `ids` that are sent somewhere, which is all identify can light.
fn sendable(ids: &[u32], objects: &[Object]) -> Vec<u32> {
    objects.iter().filter(|o| o.interface_id != 0 && ids.contains(&o.id)).map(|o| o.id).collect()
}

/// The banner's sentence. `lit` is how many fixtures are actually lit.
pub fn banner_text(target: &Target, objects: &[Object], groups: &[Group], lit: usize) -> String {
    let name_of = |id: u32| objects.iter().find(|o| o.id == id).map_or(String::new(), |o| o.name.clone());
    let count = if lit == 1 { "1 fixture".to_string() } else { format!("{lit} fixtures") };
    match target {
        Target::Fixture(id) => format!("Identifying: {}", name_of(*id)),
        Target::Member { object, .. } => format!("Identifying: {}", name_of(*object)),
        Target::Selection(_) => {
            let word = if lit == 1 { "fixture" } else { "fixtures" };
            format!("Identifying: {lit} selected {word}")
        }
        Target::Group(gid) => {
            let name = groups.iter().find(|g| g.id == *gid).map_or("", |g| g.name.as_str());
            let name = if name.is_empty() { "(unnamed)" } else { name };
            format!("Identifying: {name} ({count})")
        }
    }
}

/// The identify state of the app: which target is on, and what is overridden
/// for it and what each of those bytes was before.
#[derive(Default)]
pub struct Identify {
    target: Option<Target>,
    /// What `target` resolved to at the last `update`: only fixtures that are sent.
    ids: Vec<u32>,
    text: String,
    /// Per byte: the override that was there before (None: there was none).
    saved: HashMap<(UniverseKey, usize), Option<u8>>,
}

impl Identify {
    pub fn is_on(&self, target: &Target) -> bool {
        self.target.as_ref() == Some(target)
    }

    pub fn active(&self) -> bool {
        self.target.is_some()
    }

    /// The fixtures lit right now, for marking them where they are drawn.
    pub fn ids(&self) -> &[u32] {
        &self.ids
    }

    /// A click on an Identify button: turns it on, moves it from another
    /// target, or turns it off when it was this one.
    pub fn toggle(&mut self, target: Target) {
        self.target = if self.is_on(&target) { None } else { Some(target) };
    }

    /// Ends it. The bytes are handed back by the next `update`, which the app
    /// runs every frame.
    pub fn stop(&mut self) {
        self.target = None;
    }

    /// Once per frame, whether or not the Setup window is open: follows
    /// addresses, outputs and group members as they change, ends it when what
    /// it names is gone, and gives bytes back that are no longer wanted.
    pub fn update(&mut self, shared: &SharedDmxState, objects: &[Object], groups: &[Group]) {
        let lit = self.target.as_ref().and_then(|t| {
            let ids = sendable(&resolve(t, objects, groups)?, objects);
            (!ids.is_empty()).then_some(ids)
        });
        match (&self.target, lit) {
            (Some(target), Some(ids)) => {
                self.text = banner_text(target, objects, groups, ids.len());
                self.ids = ids;
            }
            _ => {
                // Gone, or nothing of it is sent anywhere any more: there is
                // nothing left to show, so it ends rather than lingering.
                self.target = None;
                self.ids.clear();
                self.text.clear();
            }
        }
        if self.target.is_none() && self.saved.is_empty() {
            return;
        }
        let wanted = wanted_bytes(objects, &self.ids);
        self.apply(&mut shared.lock(), &wanted);
    }

    /// Why identify would show nothing, if a global switch says so.
    pub fn blocked_by(shared: &SharedDmxState) -> Option<&'static str> {
        let state = shared.lock();
        if state.blackout {
            Some("Blackout is on, so nothing lights.")
        } else if state.bypass {
            Some("Bypass is on, so nothing is sent.")
        } else {
            None
        }
    }

    /// The same as a banner line.
    pub fn blocked_notice(shared: &SharedDmxState) -> Option<&'static str> {
        let state = shared.lock();
        if state.blackout {
            Some("Blackout is on: nothing lights")
        } else if state.bypass {
            Some("Bypass is on: nothing is sent")
        } else {
            None
        }
    }

    /// The slim bar at the top of every Setup page while it is on. True when
    /// Stop was clicked.
    pub fn show_banner(&self, ui: &mut Ui, notice: Option<&str>) -> bool {
        if !self.active() {
            return false;
        }
        let fill = theme::mix_color(theme::BG_DEEP, theme::IDENTIFY, 0.12 + 0.2 * pulse(ui.ctx()));
        let mut stop = false;
        egui::Frame::new()
            .fill(fill)
            .stroke(egui::Stroke::new(1.0_f32, theme::IDENTIFY))
            .corner_radius(3.0)
            .inner_margin(6.0)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(icon::LIGHTBULB).color(theme::IDENTIFY).strong());
                    ui.label(egui::RichText::new(&self.text).color(theme::TEXT_BRIGHT).strong());
                    if let Some(notice) = notice {
                        ui.colored_label(theme::SEM_WARNING_BRIGHT, notice);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        stop = ui.button("Stop").on_hover_text("Turn identify off (Esc in the Setup window does the same)").clicked();
                    });
                });
            });
        ui.add_space(4.0);
        stop
    }

    /// The lit "Identify" button of the status bar. True when clicked.
    pub fn show_status(&self, ui: &mut Ui) -> bool {
        if !self.active() {
            return false;
        }
        let lit = theme::mix_color(theme::IDENTIFY, theme::BG_DEEP, 0.35 * (1.0 - pulse(ui.ctx())));
        let text = egui::RichText::new(format!("{} Identify", icon::LIGHTBULB)).color(theme::IDENTIFY_ON).strong();
        ui.add(egui::Button::new(text).fill(lit))
            .on_hover_text(format!("{}\nClick to stop", self.text))
            .clicked()
    }

    /// How many bytes the user overrides by hand (the DMX monitor): the
    /// overridden ones that are not identify's own, and those identify
    /// took over from the user and will give back.
    pub fn manual_overrides(&self, state: &DmxSharedState) -> usize {
        state.universes.iter()
            .flat_map(|(key, uni)| uni.overrides.active.iter().enumerate().map(move |(ch, on)| (*key, ch, *on)))
            .filter(|(key, ch, on)| *on && self.saved.get(&(*key, *ch)).is_none_or(Option::is_some))
            .count()
    }

    /// Hands every byte the user overrides by hand back to the show. What
    /// identify lights stays lit, and it no longer gives those bytes back to
    /// an override afterwards.
    pub fn release_manual_overrides(&mut self, state: &mut DmxSharedState) {
        for (key, uni) in &mut state.universes {
            let overridden: Vec<usize> = uni.overrides.active.iter().enumerate().filter_map(|(ch, on)| on.then_some(ch)).collect();
            for ch in overridden {
                match self.saved.get_mut(&(*key, ch)) {
                    Some(before) => *before = None,
                    None => uni.overrides.clear(ch),
                }
            }
        }
    }

    fn apply(&mut self, state: &mut DmxSharedState, wanted: &[(UniverseKey, usize, u8)]) {
        let keep: HashSet<(UniverseKey, usize)> = wanted.iter().map(|(key, ch, _)| (*key, *ch)).collect();
        let stale: Vec<(UniverseKey, usize)> = self.saved.keys().filter(|k| !keep.contains(k)).copied().collect();
        for at in stale {
            if let Some(before) = self.saved.remove(&at) {
                restore_byte(state, at, before);
            }
        }
        for (key, ch, byte) in wanted {
            let Some(uni) = state.universes.get_mut(key) else { continue };
            // Only the first time: a later frame must not take its own value for the user's.
            self.saved.entry((*key, *ch)).or_insert_with(|| uni.overrides.active[*ch].then_some(uni.overrides.values[*ch]));
            uni.overrides.set(*ch, *byte);
        }
    }
}

fn restore_byte(state: &mut DmxSharedState, (key, ch): (UniverseKey, usize), before: Option<u8>) {
    let Some(uni) = state.universes.get_mut(&key) else { return };
    match before {
        Some(value) => uni.overrides.set(ch, value),
        None => uni.overrides.clear(ch),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dmx_io::UniverseOutput;
    use crate::objects::channel::{ColorMode, PixelFormat, WhiteMode};
    use crate::objects::fixture::{DmxAddress, Fixture};

    fn object(channels: Vec<Channel>, start: u16) -> Object {
        let mut f = Fixture::new(1, "F");
        for c in channels {
            f.add_channel(c);
        }
        let mut o = Object::new(1, "o", &f, DmxAddress { start_channel: start, ..Default::default() });
        o.interface_id = 1;
        o
    }

    fn state_with(key: UniverseKey) -> DmxSharedState {
        let mut s = DmxSharedState::new();
        s.universes.insert(key, UniverseOutput::new());
        s
    }

    /// Whether a byte of the object's universe is overridden. Copies the answer
    /// out: a guard kept in a test would deadlock the next `update`.
    fn lit_at(shared: &SharedDmxState, o: &Object, ch: usize) -> bool {
        shared.lock().universes[&UniverseKey::of(o)].overrides.active[ch]
    }

    fn shared_with(objects: &[Object]) -> SharedDmxState {
        let shared: SharedDmxState = std::sync::Arc::new(parking_lot::Mutex::new(DmxSharedState::new()));
        for o in objects {
            shared.lock().universes.insert(UniverseKey::of(o), UniverseOutput::new());
        }
        shared
    }

    #[test]
    fn a_dimmer_and_a_colour_go_full_and_pan_and_raw_stay() {
        let o = object(vec![
            Channel::dimmer("D"),
            Channel::color("C", ColorMode::rgb()),
            Channel::pan_tilt("P", false),
        ], 10);
        assert_eq!(full_bytes(&o), [(9, 255), (10, 255), (11, 255), (12, 255)]);
    }

    #[test]
    fn white_modes_are_respected_by_the_live_encoder() {
        let o = object(vec![Channel::color("C", ColorMode::Leds(PixelFormat::rgbw(4000)))], 1);
        // Blend: the white LED takes over part of what R, G and B would show.
        let bytes = full_bytes(&o);
        assert_eq!(bytes[3], (3, 255));
        assert!(bytes[0].1 < 255 && bytes[2].1 < 255);
        let add = PixelFormat::rgbw(4000).with_white(WhiteMode::Add);
        let o = object(vec![Channel::color("C", ColorMode::Leds(add))], 1);
        assert_eq!(full_bytes(&o), [(0, 255), (1, 255), (2, 255), (3, 255)]);
    }

    #[test]
    fn a_separate_white_is_full_although_no_stack_asks_for_it() {
        let sep = PixelFormat::rgbw(4000).with_white(WhiteMode::Separate);
        let o = object(vec![Channel::color("C", ColorMode::Leds(sep))], 1);
        assert_eq!(full_bytes(&o)[3], (3, 255));
    }

    #[test]
    fn every_pixel_of_a_strip_is_white_and_the_end_of_the_universe_cuts() {
        let o = object(vec![Channel::led_strip("S", 3, PixelFormat::rgb())], 505);
        let bytes = full_bytes(&o);
        assert_eq!(bytes.len(), 8);
        assert!(bytes.iter().all(|(_, b)| *b == 255));
        assert_eq!(bytes.last().map(|b| b.0), Some(511));
    }

    #[test]
    fn an_object_without_an_interface_is_left_out() {
        let mut o = object(vec![Channel::dimmer("D")], 1);
        o.interface_id = 0;
        assert!(wanted_bytes(&[o.clone()], &[1]).is_empty());
        o.interface_id = 2;
        assert_eq!(wanted_bytes(&[o], &[1]).len(), 1);
        assert!(wanted_bytes(&[], &[1]).is_empty());
    }

    #[test]
    fn letting_go_restores_the_users_override_and_clears_the_rest() {
        let o = object(vec![Channel::color("C", ColorMode::rgb())], 1);
        let key = UniverseKey::of(&o);
        let mut state = state_with(key);
        state.universes.entry(key).or_insert_with(UniverseOutput::new).overrides.set(1, 77);
        let mut id = Identify::default();
        let wanted = wanted_bytes(&[o], &[1]);
        id.apply(&mut state, &wanted);
        // A second frame must not mistake its own bytes for the user's.
        id.apply(&mut state, &wanted);
        let ov = &state.universes[&key].overrides;
        assert_eq!((ov.active[0], ov.values[1], ov.values[2]), (true, 255, 255));
        id.apply(&mut state, &[]);
        let ov = &state.universes[&key].overrides;
        assert!(!ov.active[0] && !ov.active[2]);
        assert!(ov.active[1] && ov.values[1] == 77);
        assert!(id.saved.is_empty());
    }

    #[test]
    fn overrides_made_by_hand_are_counted_and_released_without_touching_identify() {
        let o = object(vec![Channel::color("C", ColorMode::rgb())], 1);
        let key = UniverseKey::of(&o);
        let mut state = state_with(key);
        let uni = state.universes.entry(key).or_insert_with(UniverseOutput::new);
        uni.overrides.set(1, 77);
        uni.overrides.set(40, 9);
        let mut id = Identify::default();
        assert_eq!(id.manual_overrides(&state), 2);
        // Identify takes three bytes, one of them the user's: still two by hand.
        id.apply(&mut state, &wanted_bytes(&[o], &[1]));
        assert_eq!(id.manual_overrides(&state), 2);
        id.release_manual_overrides(&mut state);
        assert_eq!(id.manual_overrides(&state), 0);
        let ov = &state.universes[&key].overrides;
        assert!(ov.active[0] && ov.active[1] && ov.active[2] && !ov.active[40]);
        // And the released byte does not come back when identify ends.
        id.apply(&mut state, &[]);
        assert!(state.universes[&key].overrides.active.iter().all(|on| !on));
    }

    #[test]
    fn bytes_that_are_no_longer_wanted_are_handed_back_at_once() {
        let a = object(vec![Channel::dimmer("D")], 1);
        let mut b = object(vec![Channel::dimmer("D")], 5);
        b.id = 2;
        let key = UniverseKey::of(&a);
        let mut state = state_with(key);
        let mut id = Identify::default();
        id.apply(&mut state, &wanted_bytes(&[a.clone(), b.clone()], &[1, 2]));
        id.apply(&mut state, &wanted_bytes(&[a, b], &[2]));
        let ov = &state.universes[&key].overrides;
        assert!(!ov.active[0] && ov.active[4]);
    }

    #[test]
    fn a_click_turns_it_on_stays_on_and_the_same_click_turns_it_off() {
        let shared = shared_with(&[object(vec![Channel::dimmer("D")], 1)]);
        let o = object(vec![Channel::dimmer("D")], 1);
        let mut id = Identify::default();
        id.toggle(Target::Fixture(1));
        for _ in 0..3 {
            id.update(&shared, std::slice::from_ref(&o), &[]);
            assert!(id.is_on(&Target::Fixture(1)));
            assert!(shared.lock().universes[&UniverseKey::of(&o)].overrides.active[0]);
        }
        id.toggle(Target::Fixture(1));
        assert!(!id.is_on(&Target::Fixture(1)));
        id.update(&shared, std::slice::from_ref(&o), &[]);
        assert!(!shared.lock().universes[&UniverseKey::of(&o)].overrides.active[0]);
        assert!(id.saved.is_empty());
    }

    #[test]
    fn another_target_replaces_it_and_hands_the_first_back() {
        let a = object(vec![Channel::dimmer("D")], 1);
        let mut b = object(vec![Channel::dimmer("D")], 5);
        b.id = 2;
        let objects = [a.clone(), b];
        let shared = shared_with(&objects);
        let mut id = Identify::default();
        id.toggle(Target::Fixture(1));
        id.update(&shared, &objects, &[]);
        id.toggle(Target::Fixture(2));
        id.update(&shared, &objects, &[]);
        assert_eq!((lit_at(&shared, &a, 0), lit_at(&shared, &a, 4)), (false, true));
        assert!(!id.is_on(&Target::Fixture(1)) && id.is_on(&Target::Fixture(2)));
    }

    #[test]
    fn it_ends_when_what_it_names_is_gone() {
        let o = object(vec![Channel::dimmer("D")], 1);
        let shared = shared_with(std::slice::from_ref(&o));
        let mut id = Identify::default();
        id.toggle(Target::Fixture(1));
        id.update(&shared, std::slice::from_ref(&o), &[]);
        id.update(&shared, &[], &[]);
        assert!(!id.active());
        assert!(!shared.lock().universes[&UniverseKey::of(&o)].overrides.active[0]);
    }

    #[test]
    fn it_ends_when_nothing_of_it_is_sent_any_more() {
        let mut o = object(vec![Channel::dimmer("D")], 1);
        let shared = shared_with(std::slice::from_ref(&o));
        let mut id = Identify::default();
        id.toggle(Target::Fixture(1));
        id.update(&shared, std::slice::from_ref(&o), &[]);
        o.interface_id = 0;
        id.update(&shared, std::slice::from_ref(&o), &[]);
        assert!(!id.active() && id.saved.is_empty());
    }

    #[test]
    fn a_group_follows_its_members() {
        let a = object(vec![Channel::dimmer("D")], 1);
        let mut b = object(vec![Channel::dimmer("D")], 5);
        b.id = 2;
        let objects = [a.clone(), b];
        let shared = shared_with(&objects);
        let mut group = Group::new(7, "Shelf".to_string());
        group.object_ids = vec![1];
        let mut id = Identify::default();
        id.toggle(Target::Group(7));
        id.update(&shared, &objects, std::slice::from_ref(&group));
        assert_eq!(id.ids(), [1]);
        group.object_ids = vec![2];
        id.update(&shared, &objects, std::slice::from_ref(&group));
        assert_eq!(id.ids(), [2]);
        assert_eq!((lit_at(&shared, &a, 0), lit_at(&shared, &a, 4)), (false, true));
        id.update(&shared, &objects, &[]);
        assert!(!id.active() && !lit_at(&shared, &a, 4));
    }

    #[test]
    fn the_users_override_survives_a_toggle_cycle() {
        let o = object(vec![Channel::dimmer("D")], 1);
        let shared = shared_with(std::slice::from_ref(&o));
        if let Some(u) = shared.lock().universes.get_mut(&UniverseKey::of(&o)) {
            u.overrides.set(0, 33);
        }
        let mut id = Identify::default();
        id.toggle(Target::Fixture(1));
        id.update(&shared, std::slice::from_ref(&o), &[]);
        id.stop();
        id.update(&shared, std::slice::from_ref(&o), &[]);
        let ov = &shared.lock().universes[&UniverseKey::of(&o)].overrides;
        assert!(ov.active[0] && ov.values[0] == 33);
    }

    #[test]
    fn targets_resolve_against_objects_and_groups() {
        let a = object(vec![Channel::dimmer("D")], 1);
        let mut b = object(vec![Channel::dimmer("D")], 5);
        b.id = 2;
        let objects = [a, b];
        let mut g = Group::new(3, "G".to_string());
        g.object_ids = vec![2, 9];
        let groups = [g];
        assert_eq!(resolve(&Target::Fixture(2), &objects, &groups), Some(vec![2]));
        assert_eq!(resolve(&Target::Fixture(9), &objects, &groups), None);
        assert_eq!(resolve(&Target::Group(3), &objects, &groups), Some(vec![2]));
        assert_eq!(resolve(&Target::Group(4), &objects, &groups), None);
        assert_eq!(resolve(&Target::Member { group: 3, object: 2 }, &objects, &groups), Some(vec![2]));
        assert_eq!(resolve(&Target::Member { group: 3, object: 1 }, &objects, &groups), None);
        assert_eq!(resolve(&Target::selection(&[2, 1, 2, 8]), &objects, &groups), Some(vec![1, 2]));
        assert_eq!(Target::selection(&[2, 1]), Target::selection(&[1, 2]));
    }

    #[test]
    fn the_banner_counts_only_what_is_lit() {
        let objects = [object(vec![Channel::dimmer("D")], 1)];
        let mut g = Group::new(3, "Shelf".to_string());
        g.object_ids = vec![1];
        let groups = [g];
        assert_eq!(banner_text(&Target::Group(3), &objects, &groups, 6), "Identifying: Shelf (6 fixtures)");
        assert_eq!(banner_text(&Target::Group(3), &objects, &groups, 1), "Identifying: Shelf (1 fixture)");
        assert_eq!(banner_text(&Target::Fixture(1), &objects, &groups, 1), "Identifying: o");
        assert_eq!(banner_text(&Target::selection(&[1]), &objects, &groups, 3), "Identifying: 3 selected fixtures");
        assert_eq!(banner_text(&Target::selection(&[1]), &objects, &groups, 1), "Identifying: 1 selected fixture");
    }

    #[test]
    fn a_universe_that_is_not_there_is_skipped() {
        let o = object(vec![Channel::dimmer("D")], 1);
        let mut state = DmxSharedState::new();
        let mut id = Identify::default();
        id.apply(&mut state, &wanted_bytes(&[o], &[1]));
        assert!(id.saved.is_empty());
    }
}
