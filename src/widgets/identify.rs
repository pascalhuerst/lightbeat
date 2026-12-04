//! "Which one is this?": a lighting desk's highlight. While a button is held,
//! the objects asked for go to full white and full dimmer through the same
//! per-byte overrides the DMX monitor uses, and when it is let go every byte
//! goes back to what it was before, which may be an override the user made in
//! the monitor.
//!
//! All of it runs on the UI thread; the overrides are read by the engine's
//! DMX tick from the shared state, so nothing here waits for the engine.

use std::collections::{HashMap, HashSet};

use crate::dmx_io::{DmxSharedState, SharedDmxState, UniverseKey};
use crate::objects::channel::{Channel, ChannelKind};
use crate::objects::object::Object;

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

/// The identify state of the app: what is overridden for it and what each of
/// those bytes was before.
#[derive(Default)]
pub struct Identify {
    held: bool,
    /// Per byte: the override that was there before (None: there was none).
    saved: HashMap<(UniverseKey, usize), Option<u8>>,
}

impl Identify {
    /// Called every frame the identify button of `ids` is held.
    pub fn hold(&mut self, shared: &SharedDmxState, objects: &[Object], ids: &[u32]) {
        self.held = true;
        let wanted = wanted_bytes(objects, ids);
        self.apply(&mut shared.lock(), &wanted);
    }

    /// Hands everything back. Safe to call when nothing is active.
    pub fn end(&mut self, shared: &SharedDmxState) {
        if self.saved.is_empty() {
            return;
        }
        self.restore_all(&mut shared.lock());
    }

    /// Called once per frame by the app, whether or not the Setup window is
    /// open: a frame in which no button was held ends it, so closing the
    /// window or switching tabs cannot leave a light on.
    pub fn frame_end(&mut self, shared: &SharedDmxState) {
        if !self.held {
            self.end(shared);
        }
        self.held = false;
    }

    #[cfg(test)]
    pub fn is_active(&self) -> bool {
        !self.saved.is_empty()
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

    fn restore_all(&mut self, state: &mut DmxSharedState) {
        for (at, before) in self.saved.drain() {
            restore_byte(state, at, before);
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
        id.restore_all(&mut state);
        let ov = &state.universes[&key].overrides;
        assert!(!ov.active[0] && !ov.active[2]);
        assert!(ov.active[1] && ov.values[1] == 77);
        assert!(!id.is_active());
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
    fn a_frame_without_a_hold_ends_it() {
        let shared: SharedDmxState = std::sync::Arc::new(parking_lot::Mutex::new(DmxSharedState::new()));
        let o = object(vec![Channel::dimmer("D")], 1);
        shared.lock().universes.insert(UniverseKey::of(&o), UniverseOutput::new());
        let mut id = Identify::default();
        id.hold(&shared, std::slice::from_ref(&o), &[1]);
        id.frame_end(&shared);
        assert!(id.is_active());
        id.hold(&shared, std::slice::from_ref(&o), &[1]);
        id.frame_end(&shared);
        assert!(id.is_active());
        id.frame_end(&shared);
        assert!(!id.is_active());
        assert!(!shared.lock().universes[&UniverseKey::of(&o)].overrides.active[0]);
    }

    #[test]
    fn a_universe_that_is_not_there_is_skipped() {
        let o = object(vec![Channel::dimmer("D")], 1);
        let mut state = DmxSharedState::new();
        let mut id = Identify::default();
        id.apply(&mut state, &wanted_bytes(&[o], &[1]));
        assert!(!id.is_active());
    }
}
