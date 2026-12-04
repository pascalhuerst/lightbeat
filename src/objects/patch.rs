//! Patching arithmetic on objects, kept free of any UI: where the next
//! fixture fits, how a run of fixtures is laid out over universes, and the
//! bulk edits of several selected rows.
//!
//! An object never spans universes: `Channel::write_dmx` drops every byte past
//! channel 512 of its universe. So a fixture that does not fit in what is left
//! of a universe starts at channel 1 of the next one, and a footprint above
//! 512 cannot be patched whole at all.

use super::fixture::DmxAddress;
use super::object::Object;

pub const UNIVERSE_CHANNELS: usize = 512;

/// Highest 15-bit Art-Net port address (net 127, subnet 15, universe 15).
const MAX_PORT_ADDRESS: u16 = 0x7FFF;

fn port_address(a: &DmxAddress) -> u16 {
    u16::from(a.net) << 8 | u16::from(a.subnet) << 4 | u16::from(a.universe)
}

/// The universe after this one, channel 1; None past the last port address.
pub fn universe_after(a: &DmxAddress) -> Option<DmxAddress> {
    let next = port_address(a) + 1;
    (next <= MAX_PORT_ADDRESS).then_some(DmxAddress {
        net: (next >> 8) as u8,
        subnet: ((next >> 4) & 0xF) as u8,
        universe: (next & 0xF) as u8,
        start_channel: 1,
    })
}

/// First channel where `footprint` channels fit between the objects already
/// on this interface and universe. None when the universe has no such gap
/// (the caller then proposes channel 1 of the next one).
pub fn next_free_channel(
    objects: &[Object],
    interface_id: u32,
    net: u8,
    subnet: u8,
    universe: u8,
    footprint: usize,
) -> Option<u16> {
    let fp = footprint.max(1);
    if fp > UNIVERSE_CHANNELS {
        return None;
    }
    let mut spans: Vec<(usize, usize)> = objects.iter()
        .filter(|o| {
            o.interface_id == interface_id
                && o.address.net == net
                && o.address.subnet == subnet
                && o.address.universe == universe
        })
        .map(|o| {
            let start = usize::from(o.address.start_channel).max(1);
            (start, (start + o.dmx_footprint().max(1) - 1).min(UNIVERSE_CHANNELS))
        })
        .collect();
    spans.sort_unstable();
    let mut cursor = 1;
    for (start, end) in spans {
        if start >= cursor + fp {
            break;
        }
        cursor = cursor.max(end + 1);
    }
    (cursor + fp - 1 <= UNIVERSE_CHANNELS).then_some(cursor as u16)
}

/// Hands out addresses one after the other, moving on to channel 1 of the next
/// universe whenever the next fixture would run past channel 512.
struct Cursor {
    at: DmxAddress,
}

impl Cursor {
    fn new(first: &DmxAddress) -> Self {
        let mut at = first.clone();
        at.start_channel = at.start_channel.clamp(1, UNIVERSE_CHANNELS as u16);
        Self { at }
    }

    /// None when `footprint` can never be patched or the universes ran out.
    fn take(&mut self, footprint: usize, gap: usize) -> Option<DmxAddress> {
        if footprint == 0 || footprint > UNIVERSE_CHANNELS {
            return None;
        }
        if usize::from(self.at.start_channel) + footprint - 1 > UNIVERSE_CHANNELS {
            self.at = universe_after(&self.at)?;
        }
        let taken = self.at.clone();
        // 513 or more makes the next call move on, whatever its footprint.
        let next = usize::from(taken.start_channel) + footprint + gap;
        self.at.start_channel = next.min(UNIVERSE_CHANNELS + 1) as u16;
        Some(taken)
    }
}

/// The addresses of `count` equal fixtures from `first`, `gap` channels apart.
/// Shorter than `count` only when the footprint cannot be patched or the last
/// universe is reached.
pub fn place_sequence(first: &DmxAddress, footprint: usize, gap: usize, count: usize) -> Vec<DmxAddress> {
    let mut cursor = Cursor::new(first);
    std::iter::from_fn(|| cursor.take(footprint, gap)).take(count).collect()
}

/// Patches the objects of `ids`, in the order of `objects`, one after the other
/// from `start_channel` of the first one's universe. Objects whose footprint
/// cannot be patched are left as they are. Returns how many were moved.
pub fn renumber(objects: &mut [Object], ids: &[u32], start_channel: u16, gap: usize) -> usize {
    let Some(first) = objects.iter().find(|o| ids.contains(&o.id)) else { return 0 };
    let mut cursor = Cursor::new(&DmxAddress { start_channel, ..first.address.clone() });
    let mut moved = 0;
    for obj in objects.iter_mut().filter(|o| ids.contains(&o.id)) {
        if let Some(at) = cursor.take(obj.dmx_footprint(), gap) {
            obj.address = at;
            moved += 1;
        }
    }
    moved
}

/// Sends the objects of `ids` through one interface (0 = none).
pub fn set_output(objects: &mut [Object], ids: &[u32], interface_id: u32) {
    for obj in objects.iter_mut().filter(|o| ids.contains(&o.id)) {
        obj.interface_id = interface_id;
    }
}

/// Moves the objects of `ids` to one universe, keeping their start channels.
pub fn set_address(objects: &mut [Object], ids: &[u32], net: u8, subnet: u8, universe: u8) {
    for obj in objects.iter_mut().filter(|o| ids.contains(&o.id)) {
        obj.address.net = net;
        obj.address.subnet = subnet;
        obj.address.universe = universe;
    }
}

/// The interface a new object starts with: the one last used, else the one most
/// objects use, else the first; 0 only when there is no interface at all.
pub fn default_output(objects: &[Object], interface_ids: &[u32], last_used: Option<u32>) -> u32 {
    if let Some(last) = last_used.filter(|l| interface_ids.contains(l)) {
        return last;
    }
    interface_ids.iter().copied()
        // max_by_key keeps the last of equals; reversed, a tie goes to the first interface.
        .rev()
        .max_by_key(|id| objects.iter().filter(|o| o.interface_id == *id).count())
        .unwrap_or(0)
}

/// Applies a click on the checkbox of row `id`, turning it `on` or off. With
/// `range` and an earlier click still in `order`, every row between the two
/// follows it.
pub fn click_select(selected: &mut Vec<u32>, order: &[u32], last: &mut Option<u32>, id: u32, on: bool, range: bool) {
    let from_last = last.and_then(|l| order.iter().position(|o| *o == l));
    let here = order.iter().position(|o| *o == id);
    let span: Vec<u32> = match (range, from_last, here) {
        (true, Some(a), Some(b)) => order[a.min(b)..=a.max(b)].to_vec(),
        _ => vec![id],
    };
    selected.retain(|s| !span.contains(s));
    if on {
        selected.extend(span);
    }
    *last = Some(id);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::objects::channel::{Channel, ColorMode};
    use crate::objects::fixture::Fixture;

    fn fixture(footprint: usize) -> Fixture {
        let mut f = Fixture::new(1, "F");
        match footprint {
            3 => { f.add_channel(Channel::color("C", ColorMode::rgb())); }
            n => {
                for i in 0..n {
                    f.add_channel(Channel::dimmer(format!("D{i}")));
                }
            }
        }
        f
    }

    fn obj(id: u32, iface: u32, universe: u8, start: u16, footprint: usize) -> Object {
        let mut o = Object::new(id, format!("o{id}"), &fixture(footprint), DmxAddress { universe, start_channel: start, ..Default::default() });
        o.interface_id = iface;
        o
    }

    #[test]
    fn next_free_is_channel_one_on_an_empty_universe() {
        assert_eq!(next_free_channel(&[], 1, 0, 0, 0, 3), Some(1));
    }

    #[test]
    fn next_free_follows_the_last_object() {
        let objs = [obj(1, 1, 0, 1, 3), obj(2, 1, 0, 4, 3)];
        assert_eq!(next_free_channel(&objs, 1, 0, 0, 0, 3), Some(7));
    }

    #[test]
    fn next_free_takes_the_first_gap_that_fits() {
        let objs = [obj(1, 1, 0, 1, 3), obj(2, 1, 0, 6, 3)];
        assert_eq!(next_free_channel(&objs, 1, 0, 0, 0, 2), Some(4));
        assert_eq!(next_free_channel(&objs, 1, 0, 0, 0, 3), Some(9));
    }

    #[test]
    fn next_free_ignores_other_interfaces_and_universes() {
        let objs = [obj(1, 2, 0, 1, 3), obj(2, 1, 1, 1, 3)];
        assert_eq!(next_free_channel(&objs, 1, 0, 0, 0, 3), Some(1));
    }

    #[test]
    fn next_free_is_none_when_full_or_too_big() {
        let objs = [obj(1, 1, 0, 1, 510)];
        assert_eq!(next_free_channel(&objs, 1, 0, 0, 0, 3), None);
        assert_eq!(next_free_channel(&objs, 1, 0, 0, 0, 2), Some(511));
        assert_eq!(next_free_channel(&[], 1, 0, 0, 0, 513), None);
    }

    #[test]
    fn next_free_handles_overlapping_objects() {
        let objs = [obj(1, 1, 0, 1, 10), obj(2, 1, 0, 3, 2)];
        assert_eq!(next_free_channel(&objs, 1, 0, 0, 0, 1), Some(11));
    }

    #[test]
    fn a_sequence_moves_on_to_the_next_universe_instead_of_running_past_512() {
        let first = DmxAddress { start_channel: 505, ..Default::default() };
        let at = place_sequence(&first, 3, 0, 4);
        let spots: Vec<_> = at.iter().map(|a| (a.universe, a.start_channel)).collect();
        assert_eq!(spots, [(0, 505), (0, 508), (1, 1), (1, 4)]);
    }

    #[test]
    fn a_sequence_keeps_the_gap() {
        let at = place_sequence(&DmxAddress::default(), 3, 2, 3);
        let chs: Vec<_> = at.iter().map(|a| a.start_channel).collect();
        assert_eq!(chs, [1, 6, 11]);
    }

    #[test]
    fn a_sequence_fills_a_universe_exactly() {
        let at = place_sequence(&DmxAddress::default(), 4, 0, 129);
        assert_eq!(at[127].start_channel, 509);
        assert_eq!((at[128].universe, at[128].start_channel), (1, 1));
    }

    #[test]
    fn a_footprint_above_a_universe_places_nothing() {
        assert!(place_sequence(&DmxAddress::default(), 513, 0, 2).is_empty());
        assert!(place_sequence(&DmxAddress::default(), 0, 0, 2).is_empty());
    }

    #[test]
    fn universes_carry_into_subnet_and_stop_at_the_end() {
        let a = DmxAddress { net: 0, subnet: 0, universe: 15, start_channel: 9 };
        let n = universe_after(&a).unwrap();
        assert_eq!((n.net, n.subnet, n.universe, n.start_channel), (0, 1, 0, 1));
        let last = DmxAddress { net: 127, subnet: 15, universe: 15, start_channel: 1 };
        assert!(universe_after(&last).is_none());
        let at = place_sequence(&DmxAddress { net: 127, subnet: 15, universe: 15, start_channel: 510 }, 3, 0, 2);
        assert_eq!(at.len(), 1);
    }

    #[test]
    fn renumber_patches_the_selected_one_after_the_other() {
        let mut objs = vec![obj(1, 1, 2, 100, 3), obj(2, 1, 0, 1, 3), obj(3, 1, 0, 50, 3)];
        let moved = renumber(&mut objs, &[3, 1], 10, 1);
        assert_eq!(moved, 2);
        assert_eq!((objs[0].address.universe, objs[0].address.start_channel), (2, 10));
        assert_eq!((objs[2].address.universe, objs[2].address.start_channel), (2, 14));
        assert_eq!(objs[1].address.start_channel, 1);
    }

    #[test]
    fn renumber_moves_on_to_the_next_universe() {
        let mut objs = vec![obj(1, 1, 0, 1, 3), obj(2, 1, 0, 1, 3)];
        renumber(&mut objs, &[1, 2], 510, 0);
        assert_eq!((objs[0].address.universe, objs[0].address.start_channel), (0, 510));
        assert_eq!((objs[1].address.universe, objs[1].address.start_channel), (1, 1));
    }

    #[test]
    fn renumber_leaves_what_cannot_be_patched() {
        let mut objs = vec![obj(1, 1, 0, 7, 600), obj(2, 1, 0, 9, 3)];
        assert_eq!(renumber(&mut objs, &[1, 2], 1, 0), 1);
        assert_eq!(objs[0].address.start_channel, 7);
        assert_eq!(objs[1].address.start_channel, 1);
        assert_eq!(renumber(&mut objs, &[], 1, 0), 0);
    }

    #[test]
    fn output_and_address_change_only_the_selected() {
        let mut objs = vec![obj(1, 1, 0, 5, 3), obj(2, 1, 0, 8, 3)];
        set_output(&mut objs, &[2], 7);
        assert_eq!((objs[0].interface_id, objs[1].interface_id), (1, 7));
        set_address(&mut objs, &[1], 1, 2, 3);
        assert_eq!((objs[0].address.net, objs[0].address.subnet, objs[0].address.universe), (1, 2, 3));
        assert_eq!(objs[0].address.start_channel, 5);
        assert_eq!(objs[1].address.universe, 0);
    }

    #[test]
    fn default_output_prefers_last_then_most_used_then_first() {
        let objs = [obj(1, 2, 0, 1, 3), obj(2, 2, 0, 4, 3), obj(3, 3, 0, 7, 3)];
        assert_eq!(default_output(&objs, &[1, 2, 3], Some(3)), 3);
        assert_eq!(default_output(&objs, &[1, 2, 3], Some(9)), 2);
        assert_eq!(default_output(&objs, &[1, 2, 3], None), 2);
        assert_eq!(default_output(&[], &[4, 5], None), 4);
        assert_eq!(default_output(&objs, &[], Some(2)), 0);
        // Objects on a deleted interface do not vote.
        assert_eq!(default_output(&objs, &[1, 3], None), 3);
    }

    #[test]
    fn shift_click_selects_the_range_from_the_last_click() {
        let order = [1, 2, 3, 4, 5];
        let mut sel = Vec::new();
        let mut last = None;
        click_select(&mut sel, &order, &mut last, 2, true, false);
        click_select(&mut sel, &order, &mut last, 4, true, true);
        sel.sort_unstable();
        assert_eq!(sel, [2, 3, 4]);
        click_select(&mut sel, &order, &mut last, 2, false, true);
        assert!(sel.is_empty());
    }
}
