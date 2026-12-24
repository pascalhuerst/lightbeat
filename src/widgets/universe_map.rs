//! The universe map of the Objects tab: one bar per universe in use, 512
//! channels wide, every object a block from its first to its last channel.
//! It shows where the free channels are and which objects share some, and
//! blocks can be dragged to another start channel.
//!
//! Each bar is one rect, painted and hit-tested by hand; the geometry
//! (channel to x, snapping, clamping, which block is under a point) is in
//! plain functions at the top.

use std::collections::HashMap;

use egui::text::{LayoutJob, TextWrapping};
use egui::{Color32, CursorIcon, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Ui, Vec2};

use crate::dmx_io::UniverseKey;
use crate::objects::fixture::Fixture;
use crate::objects::object::Object;
use crate::objects::patch::{self, UNIVERSE_CHANNELS};
use crate::theme;
use crate::widgets::setup_ui;

const BAR_HEIGHT: f32 = 26.0;
const TICK_HEIGHT: f32 = 12.0;
const TICK_EVERY: usize = 64;
/// How near (in pixels) a dragged block has to come to a neighbour to stick to it.
const SNAP_PIXELS: f32 = 6.0;
/// Blocks narrower than this carry no name.
const MIN_LABEL_WIDTH: f32 = 28.0;
/// Universes that only exist as a pending Add are drawn up to this many.
const MAX_GHOST_BARS: usize = 4;

// ---------------------------------------------------------------------------
// Geometry
// ---------------------------------------------------------------------------

/// Left edge of channel `channel` (1-based; 513 is the right end of the bar).
pub fn channel_left(left: f32, width: f32, channel: f32) -> f32 {
    left + (channel - 1.0) / UNIVERSE_CHANNELS as f32 * width
}

/// The channel under `x`, fractional: 1.0 is the left edge of channel 1.
pub fn channel_at(left: f32, width: f32, x: f32) -> f32 {
    (x - left) / width * UNIVERSE_CHANNELS as f32 + 1.0
}

/// What the map knows of an object.
#[derive(Debug, Clone, PartialEq)]
struct Block {
    id: u32,
    /// First and last channel shown (1-based, cut at 512).
    first: usize,
    last: usize,
    /// The footprint, which may run past the end.
    len: usize,
    fixture_id: u32,
    name: String,
    color: Color32,
}

/// The index in `blocks` (in drawing order, the last on top) of the block at
/// `channel`.
fn hit_block(blocks: &[Block], channel: f32) -> Option<usize> {
    blocks.iter().rposition(|b| channel >= b.first as f32 && channel < (b.last + 1) as f32)
}

/// The change of start channel nearest to `delta` that keeps every block
/// (start, length) inside 1..=512. Lengths past a universe pin the block to 1.
fn clamp_delta(members: &[(usize, usize)], delta: i32) -> i32 {
    let lowest = members.iter().map(|(start, _)| 1 - *start as i32).max().unwrap_or(0);
    let highest = members.iter()
        .map(|(start, len)| (UNIVERSE_CHANNELS as i32 + 1 - (*len).min(UNIVERSE_CHANNELS) as i32).max(1) - *start as i32)
        .min()
        .unwrap_or(0);
    if lowest > highest { 0 } else { delta.clamp(lowest, highest) }
}

/// `delta` moved so that the block (`start`, `len`) sits flush against a
/// neighbour (first, last) or an end of the universe, when that is within
/// `threshold` pixels.
fn snap_delta(start: usize, len: usize, delta: i32, others: &[(usize, usize)], pixels_per_channel: f32, threshold: f32) -> i32 {
    let len = len.min(UNIVERSE_CHANNELS) as i32;
    let wanted = start as i32 + delta;
    let mut places = vec![1, UNIVERSE_CHANNELS as i32 + 1 - len];
    for (first, last) in others {
        places.push(*last as i32 + 1);
        places.push(*first as i32 - len);
    }
    places.into_iter()
        .filter(|p| ((p - wanted).abs() as f32) * pixels_per_channel <= threshold)
        .min_by_key(|p| (p - wanted).abs())
        .map_or(delta, |p| p - start as i32)
}

/// How many channels of the universe the spans cover, shared ones once.
fn used_channels(spans: &[(usize, usize)]) -> usize {
    let mut sorted = spans.to_vec();
    sorted.sort_unstable();
    let mut used = 0;
    let mut reached = 0;
    for (first, last) in sorted {
        let from = first.max(reached + 1);
        if last >= from {
            used += last - from + 1;
        }
        reached = reached.max(last);
    }
    used
}

fn span_rect(bar: Rect, first: usize, last: usize) -> Rect {
    let left = channel_left(bar.left(), bar.width(), first as f32);
    let right = channel_left(bar.left(), bar.width(), (last + 1) as f32).max(left + 1.0);
    Rect::from_min_max(Pos2::new(left, bar.top()), Pos2::new(right, bar.bottom()))
}

// ---------------------------------------------------------------------------
// Input and output
// ---------------------------------------------------------------------------

/// Where the Add step would put one new object.
#[derive(Debug, Clone, PartialEq)]
pub struct Ghost {
    pub key: UniverseKey,
    pub first: usize,
    pub len: usize,
}

pub struct MapInput<'a> {
    pub objects: &'a mut [Object],
    pub fixtures: &'a [Fixture],
    pub interface_names: &'a [(u32, String)],
    pub selected: &'a [u32],
    /// The fixtures Identify is lighting: outlined in its colour.
    pub identified: &'a [u32],
    pub ghosts: &'a [Ghost],
}

/// A click on a block (`id`) or on free space (None), with the modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Click {
    pub id: Option<u32>,
    pub ctrl: bool,
    pub shift: bool,
}

#[derive(Default)]
pub struct MapOutput {
    pub click: Option<Click>,
    /// A drag began on a block that was not selected: the selection becomes it.
    pub select_only: Option<u32>,
    /// A start channel changed.
    pub moved: bool,
}

#[derive(Default)]
struct Bar {
    blocks: Vec<Block>,
    ghosts: Vec<Ghost>,
}

/// What a drag in progress holds on to, kept in egui's memory per bar.
#[derive(Clone, Default)]
struct Drag {
    origin_x: f32,
    primary: u32,
    /// (id, start channel when the drag began, footprint)
    members: Vec<(u32, usize, usize)>,
}

/// Draws the map and handles clicks and drags. Moves are written to the
/// objects as they happen.
pub fn show(ui: &mut Ui, input: MapInput) -> MapOutput {
    let MapInput { objects, fixtures, interface_names, selected, identified, ghosts } = input;
    let mut out = MapOutput::default();

    let mut bars: HashMap<UniverseKey, Bar> = HashMap::new();
    for o in objects.iter() {
        let Some((first, last)) = patch::span(o) else { continue };
        bars.entry(UniverseKey::of(o)).or_default().blocks.push(Block {
            id: o.id,
            first,
            last,
            len: o.dmx_footprint(),
            fixture_id: o.fixture_id,
            name: o.name.clone(),
            color: theme::link_color(&o.name),
        });
    }
    for g in ghosts {
        bars.entry(g.key).or_default().ghosts.push(g.clone());
    }
    let index: HashMap<u32, usize> = objects.iter().enumerate().map(|(i, o)| (o.id, i)).collect();

    let mut keys: Vec<UniverseKey> = bars.keys().copied().collect();
    keys.sort_by_key(|k| {
        let place = interface_names.iter().position(|(id, _)| *id == k.interface_id).unwrap_or(usize::MAX);
        (place, k.interface_id, k.net, k.subnet, k.universe)
    });
    let mut ghost_only = 0;
    keys.retain(|k| {
        if !bars[k].blocks.is_empty() {
            return true;
        }
        ghost_only += 1;
        ghost_only <= MAX_GHOST_BARS
    });

    for key in &keys {
        let Some(bar) = bars.get_mut(key) else { continue };
        bar.blocks.sort_by_key(|b| (b.first, b.id));
        let interface = match interface_names.iter().find(|(id, _)| *id == key.interface_id) {
            Some((_, name)) => name.as_str(),
            None if key.interface_id == 0 => "(none)",
            None => setup_ui::MISSING,
        };
        let title = format!("{} {}.{}.{}", interface, key.net, key.subnet, key.universe);
        show_bar(ui, *key, &title, bar, &mut Context { objects, index: &index, fixtures, selected, identified, out: &mut out });
        ui.add_space(4.0);
    }
    if ghost_only > MAX_GHOST_BARS {
        ui.colored_label(theme::TEXT_DIM, format!("... and {} more universes for the new fixtures", ghost_only - MAX_GHOST_BARS));
    }
    out
}

struct Context<'a> {
    objects: &'a mut [Object],
    index: &'a HashMap<u32, usize>,
    fixtures: &'a [Fixture],
    selected: &'a [u32],
    identified: &'a [u32],
    out: &'a mut MapOutput,
}

fn show_bar(ui: &mut Ui, key: UniverseKey, title: &str, bar: &mut Bar, cx: &mut Context) {
    let spans: Vec<(usize, usize)> = bar.blocks.iter().map(|b| (b.first, b.last)).collect();
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).strong());
        if !spans.is_empty() {
            ui.colored_label(theme::TEXT_DIM, format!("{} of {} channels used", used_channels(&spans), UNIVERSE_CHANNELS));
        }
    });

    // The bars follow the window, but not the width a horizontal scroll area
    // would let the content grow to.
    let width = (ui.available_width().min(ui.clip_rect().width()) - 2.0).max(96.0);
    let (_, area) = ui.allocate_space(Vec2::new(width, BAR_HEIGHT + TICK_HEIGHT));
    let rect = Rect::from_min_size(area.min, Vec2::new(width, BAR_HEIGHT));
    let id = ui.id().with(("universe_bar", key));
    let response = ui.interact(rect, id, Sense::click_and_drag());
    let per_channel = width / UNIVERSE_CHANNELS as f32;
    let channel_under = |x: f32| channel_at(rect.left(), rect.width(), x);

    if response.drag_started_by(egui::PointerButton::Primary)
        && let Some(origin) = ui.input(|i| i.pointer.press_origin())
        && let Some(hit) = hit_block(&bar.blocks, channel_under(origin.x))
    {
        let primary = bar.blocks[hit].id;
        let group = cx.selected.contains(&primary);
        if !group {
            cx.out.select_only = Some(primary);
        }
        let members = bar.blocks.iter()
            .filter(|b| b.id == primary || (group && cx.selected.contains(&b.id)))
            .map(|b| (b.id, b.first, b.len))
            .collect();
        ui.data_mut(|d| d.insert_temp(id, Drag { origin_x: origin.x, primary, members }));
    }
    let drag: Option<Drag> = ui.data(|d| d.get_temp(id));
    if let Some(drag) = drag.filter(|_| response.dragged())
        && let Some(pos) = response.interact_pointer_pos()
    {
        let raw = ((pos.x - drag.origin_x) / per_channel).round() as i32;
        let still: Vec<(usize, usize)> = bar.blocks.iter()
            .filter(|b| !drag.members.iter().any(|m| m.0 == b.id))
            .map(|b| (b.first, b.last))
            .collect();
        let (start, len) = drag.members.iter().find(|m| m.0 == drag.primary).map_or((1, 1), |m| (m.1, m.2));
        let sized: Vec<(usize, usize)> = drag.members.iter().map(|m| (m.1, m.2)).collect();
        let delta = clamp_delta(&sized, snap_delta(start, len, clamp_delta(&sized, raw), &still, per_channel, SNAP_PIXELS));
        for (member, from, len) in &drag.members {
            let to = (*from as i32 + delta) as usize;
            if let Some(obj) = cx.index.get(member).and_then(|i| cx.objects.get_mut(*i))
                && usize::from(obj.address.start_channel) != to
            {
                obj.address.start_channel = to as u16;
                cx.out.moved = true;
            }
            if let Some(block) = bar.blocks.iter_mut().find(|b| b.id == *member) {
                block.first = to;
                block.last = (to + len - 1).min(UNIVERSE_CHANNELS);
            }
        }
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    }
    if response.drag_stopped() {
        ui.data_mut(|d| d.remove_temp::<Drag>(id));
    }

    let pointer = response.hover_pos();
    let under = pointer.and_then(|p| hit_block(&bar.blocks, channel_under(p.x)));
    if response.clicked() && let Some(p) = response.interact_pointer_pos() {
        let (ctrl, shift) = ui.input(|i| (i.modifiers.command, i.modifiers.shift));
        let id = hit_block(&bar.blocks, channel_under(p.x)).map(|i| bar.blocks[i].id);
        cx.out.click = Some(Click { id, ctrl, shift });
    }
    if under.is_some() && !response.dragged() {
        ui.ctx().set_cursor_icon(CursorIcon::Grab);
    }

    paint_bar(ui, rect, bar, cx.selected, cx.identified);

    if let Some(i) = under.filter(|_| !response.dragged()) {
        let block = &bar.blocks[i];
        let kind = cx.fixtures.iter().find(|f| f.id == block.fixture_id).map_or(setup_ui::MISSING, |f| f.name.as_str());
        let note = if block.len > block.last + 1 - block.first {
            format!("\n{} channels, the last {} are cut off", block.len, block.len - (block.last + 1 - block.first))
        } else {
            String::new()
        };
        response.on_hover_ui_at_pointer(|ui| {
            ui.label(RichText::new(&block.name).strong());
            ui.label(format!("{kind}\nChannels {}-{}{note}", block.first, block.last));
        });
    }
}

fn paint_bar(ui: &Ui, rect: Rect, bar: &Bar, selected: &[u32], identified: &[u32]) {
    let painter = ui.painter_at(rect.expand2(Vec2::new(0.0, TICK_HEIGHT)));
    painter.rect_filled(rect, 2.0, theme::DMX_CELL_BG);

    let tick_font = FontId::proportional(9.0);
    for at in (TICK_EVERY..=UNIVERSE_CHANNELS).step_by(TICK_EVERY) {
        let x = channel_left(rect.left(), rect.width(), (at + 1) as f32).min(rect.right() - 0.5);
        painter.line_segment([Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())], Stroke::new(1.0_f32, theme::DMX_CELL_BORDER));
        let align = if at == UNIVERSE_CHANNELS { egui::Align2::RIGHT_TOP } else { egui::Align2::CENTER_TOP };
        painter.text(Pos2::new(x, rect.bottom() + 1.0), align, at.to_string(), tick_font.clone(), theme::TEXT_DIM);
    }

    for block in &bar.blocks {
        let r = span_rect(rect, block.first, block.last);
        painter.rect_filled(r, 2.0, block.color);
        painter.rect_stroke(r, 2.0, Stroke::new(1.0_f32, theme::MAP_BLOCK_EDGE), StrokeKind::Inside);
        if block.len > block.last + 1 - block.first {
            painter.rect_stroke(r, 2.0, Stroke::new(2.0_f32, theme::SEM_DANGER), StrokeKind::Inside);
        }
        if r.width() >= MIN_LABEL_WIDTH {
            let mut job = LayoutJob::simple_singleline(block.name.clone(), FontId::proportional(10.0), theme::MAP_BLOCK_TEXT);
            job.wrap = TextWrapping::truncate_at_width(r.width() - 6.0);
            let galley = painter.layout_job(job);
            let at = Pos2::new(r.left() + 3.0, r.center().y - galley.size().y / 2.0);
            painter.with_clip_rect(r).galley(at, galley, theme::MAP_BLOCK_TEXT);
        }
    }

    let spans: Vec<(usize, usize)> = bar.blocks.iter().map(|b| (b.first, b.last)).collect();
    for (_, _, first, last) in patch::intersecting(&spans) {
        painter.rect_filled(span_rect(rect, first, last), 1.0, theme::SEM_DANGER);
    }

    for block in bar.blocks.iter().filter(|b| identified.contains(&b.id)) {
        let r = span_rect(rect, block.first, block.last);
        painter.rect_filled(r, 2.0, theme::IDENTIFY_FILL);
        painter.rect_stroke(r, 2.0, Stroke::new(2.0_f32, theme::IDENTIFY), StrokeKind::Outside);
    }

    for block in bar.blocks.iter().filter(|b| selected.contains(&b.id)) {
        painter.rect_stroke(span_rect(rect, block.first, block.last), 2.0, Stroke::new(2.0_f32, theme::SEM_PRIMARY), StrokeKind::Inside);
    }

    for ghost in &bar.ghosts {
        let last = (ghost.first + ghost.len.max(1) - 1).min(UNIVERSE_CHANNELS);
        let r = span_rect(rect, ghost.first.max(1), last);
        painter.rect_filled(r, 2.0, theme::SEM_PRIMARY_FILL);
        painter.rect_stroke(r, 2.0, Stroke::new(1.0_f32, theme::SEM_PRIMARY), StrokeKind::Inside);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(id: u32, first: usize, last: usize) -> Block {
        Block { id, first, last, len: last - first + 1, fixture_id: 1, name: format!("b{id}"), color: Color32::GRAY }
    }

    #[test]
    fn channels_and_x_map_both_ways() {
        let (left, width) = (10.0, 512.0);
        assert_eq!(channel_left(left, width, 1.0), 10.0);
        assert_eq!(channel_left(left, width, 513.0), 522.0);
        assert_eq!(channel_left(left, width, 257.0), 266.0);
        assert!((channel_at(left, width, 266.0) - 257.0).abs() < 1e-4);
        assert_eq!(channel_at(left, width, 10.0), 1.0);
    }

    #[test]
    fn a_span_covers_whole_channels_and_is_never_thinner_than_a_pixel() {
        let bar = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(512.0, 20.0));
        let r = span_rect(bar, 3, 5);
        assert_eq!((r.left(), r.right()), (2.0, 5.0));
        let thin = span_rect(Rect::from_min_size(Pos2::ZERO, Vec2::new(100.0, 20.0)), 1, 1);
        assert!(thin.width() >= 1.0);
    }

    #[test]
    fn the_block_drawn_last_wins_where_two_overlap() {
        let blocks = [block(1, 1, 10), block(2, 5, 8)];
        assert_eq!(hit_block(&blocks, 6.5), Some(1));
        assert_eq!(hit_block(&blocks, 2.0), Some(0));
        assert_eq!(hit_block(&blocks, 11.0), None);
        assert_eq!(hit_block(&blocks, 0.9), None);
        // Channel 10 reaches up to 11.0 and not beyond.
        assert_eq!(hit_block(&blocks, 10.99), Some(0));
    }

    #[test]
    fn a_move_stays_inside_the_universe_with_its_footprint() {
        assert_eq!(clamp_delta(&[(10, 3)], -50), -9);
        assert_eq!(clamp_delta(&[(10, 3)], 1000), 500);
        assert_eq!(clamp_delta(&[(10, 3)], 5), 5);
    }

    #[test]
    fn a_group_stops_when_its_first_member_stops() {
        let group = [(2, 3), (10, 3), (508, 5)];
        assert_eq!(clamp_delta(&group, -5), -1);
        assert_eq!(clamp_delta(&group, 100), 0);
        assert_eq!(clamp_delta(&group, 0), 0);
    }

    #[test]
    fn a_block_longer_than_the_universe_is_pinned_to_channel_one() {
        assert_eq!(clamp_delta(&[(7, 600)], 20), -6);
    }

    #[test]
    fn a_dragged_block_sticks_to_the_end_of_a_neighbour() {
        // The neighbour ends on 9; the block wants to start on 11 and is 3 long.
        assert_eq!(snap_delta(20, 3, -9, &[(5, 9)], 1.5, 6.0), -10);
        // Too far to stick (5 channels at 2 px).
        assert_eq!(snap_delta(20, 3, -5, &[(5, 9)], 2.0, 6.0), -5);
    }

    #[test]
    fn a_dragged_block_sticks_to_the_start_of_a_neighbour_and_the_ends() {
        // Neighbour starts on 30; a 3 long block ending flush starts on 27.
        assert_eq!(snap_delta(10, 3, 16, &[(30, 40)], 2.0, 6.0), 17);
        assert_eq!(snap_delta(10, 3, -8, &[], 2.0, 6.0), -9);
        assert_eq!(snap_delta(100, 3, 408, &[], 2.0, 6.0), 410);
    }

    #[test]
    fn the_nearer_of_two_places_wins() {
        // Places 10 (after 5-9) and 13 (before 16 when 3 long); wanting 12.
        assert_eq!(snap_delta(20, 3, -8, &[(5, 9), (16, 20)], 1.0, 6.0), -7);
    }

    #[test]
    fn shared_channels_count_once() {
        assert_eq!(used_channels(&[(1, 3), (2, 5), (10, 10)]), 6);
        assert_eq!(used_channels(&[]), 0);
        assert_eq!(used_channels(&[(1, 512)]), 512);
    }
}
