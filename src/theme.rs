//! Central theme constants for the UI.
//!
//! Three-tier palette:
//! - **Neutrals** (`TEXT_*`, `BG_*`, `STROKE`) — single grayscale ramp used for
//!   all chrome, backgrounds, and text.
//! - **Semantic states** (`SEM_*`) — four roles that describe *why* something
//!   has a colour: primary/selection, success/ok, warning, danger.
//! - **Data-type palette** (`TYPE_*`) — one colour per `PortType`. These are
//!   intentionally distinct hues so ports read at a glance.
//!
//! `ACCENT_SUBGRAPH` is the one special case — it's neither a semantic state
//! nor a data type, it just marks "this is a container".

use egui::Color32;

// ---------------------------------------------------------------------------
// Neutrals — grayscale ramp, named by role (bright → dark)
// ---------------------------------------------------------------------------

pub const TEXT_BRIGHT: Color32 = Color32::WHITE;
pub const TEXT: Color32 = Color32::from_gray(220);
pub const TEXT_MUTED: Color32 = Color32::from_gray(180);
pub const TEXT_DIM: Color32 = Color32::from_gray(140);
pub const STROKE: Color32 = Color32::from_gray(80);
pub const BG_HIGH: Color32 = Color32::from_gray(55);
pub const BG: Color32 = Color32::from_gray(40);
pub const BG_GRID: Color32 = Color32::from_gray(30);
pub const BG_DEEP: Color32 = Color32::from_gray(22);
/// "No fill": a button or cell that should show what is behind it.
pub const CLEAR: Color32 = Color32::TRANSPARENT;
/// Text and glyphs on light or saturated fills (a pressed button, a lit port).
pub const ON_LIGHT: Color32 = Color32::BLACK;
/// Drop shadow under a node.
pub const SHADOW: Color32 = Color32::from_black_alpha(60);
/// Dark plate behind small labels drawn over the canvas.
pub const OVERLAY_BG: Color32 = Color32::from_black_alpha(200);
/// What the help view dims the window with.
pub const HELP_BACKDROP: Color32 = Color32::from_black_alpha(215);
/// The leader line from a help text to its port.
pub const HELP_LEADER: Color32 = Color32::from_rgba_premultiplied(120, 120, 130, 210);
/// Ring of the on/off switch in a node's title bar while the node is enabled.
pub const SWITCH_ON_RING: Color32 = Color32::from_rgb(200, 240, 220);
/// Colour a new canvas frame starts with.
pub const FRAME_DEFAULT: Color32 = Color32::from_rgb(200, 160, 80);

// ---------------------------------------------------------------------------
// Semantic states
// ---------------------------------------------------------------------------

/// Blue — selection, active UI, interactive highlight.
pub const SEM_PRIMARY: Color32 = Color32::from_rgb(100, 160, 255);
/// Green — live indicators, success, meter low-band.
pub const SEM_SUCCESS: Color32 = Color32::from_rgb(80, 200, 140);
/// Amber — overrides, warnings, portal peer.
pub const SEM_WARNING: Color32 = Color32::from_rgb(220, 150, 40);
/// Brighter amber for warning icons that need to pop against dark chrome.
pub const SEM_WARNING_BRIGHT: Color32 = Color32::from_rgb(255, 180, 60);
/// Red — danger, clip, untyped / unknown.
pub const SEM_DANGER: Color32 = Color32::from_rgb(230, 80, 70);

// ---------------------------------------------------------------------------
// Setup window
// ---------------------------------------------------------------------------

/// Text of a list row that an event just touched (controller input table).
pub const ROW_HIGHLIGHT: Color32 = Color32::from_rgb(255, 220, 90);
/// Two greys of the checkerboard drawn behind translucent previews.
pub const CHECKER_DARK: Color32 = Color32::from_gray(40);
pub const CHECKER_LIGHT: Color32 = Color32::from_gray(70);
/// DMX monitor grid.
pub const DMX_CELL_BG: Color32 = Color32::from_rgb(30, 30, 34);
pub const DMX_CELL_HOVER: Color32 = Color32::from_rgb(45, 45, 52);
pub const DMX_CELL_BORDER: Color32 = Color32::from_rgb(50, 50, 56);
pub const DMX_LABEL: Color32 = Color32::from_rgb(160, 160, 170);
pub const DMX_VALUE: Color32 = Color32::from_rgb(200, 200, 210);
pub const DMX_OVERRIDE: Color32 = Color32::from_rgb(240, 160, 40);
/// Name inside a block of the universe map (the blocks are light, see `link_color`).
pub const MAP_BLOCK_TEXT: Color32 = Color32::from_gray(20);
/// Thin outline that keeps two touching blocks of the universe map apart.
pub const MAP_BLOCK_EDGE: Color32 = Color32::from_rgb(20, 20, 24);

// ---------------------------------------------------------------------------
// Data-type palette — one colour per PortType (consumed by `PortTypeUi::color`)
// ---------------------------------------------------------------------------

pub const TYPE_LOGIC: Color32 = Color32::from_rgb(240, 200, 40);
pub const TYPE_PHASE: Color32 = Color32::from_rgb(180, 100, 220);
pub const TYPE_COLOR: Color32 = Color32::from_rgb(60, 200, 220);
pub const TYPE_POSITION: Color32 = SEM_SUCCESS;
pub const TYPE_PALETTE: Color32 = Color32::from_rgb(220, 180, 100);
pub const TYPE_GRADIENT: Color32 = Color32::from_rgb(40, 200, 180);
pub const TYPE_UNTYPED: Color32 = SEM_DANGER;
pub const TYPE_ANY: Color32 = TEXT_DIM;

// ---------------------------------------------------------------------------
// Plots, controls and indicators drawn inside node bodies
// ---------------------------------------------------------------------------

/// Background of a plot (scope, envelope, transition, XY pad).
pub const PLOT_BG: Color32 = Color32::from_gray(22);
/// Frame of a plot or a meter.
pub const PLOT_BORDER: Color32 = Color32::from_gray(60);
/// Gridlines and scale ticks.
pub const PLOT_GRID: Color32 = Color32::from_gray(70);
/// A brighter outline: separators between steps, a hovered button.
pub const PLOT_FRAME: Color32 = Color32::from_gray(90);
/// A curve drawn in a plot (envelope, transition).
pub const CURVE: Color32 = Color32::from_rgb(80, 200, 160);
/// Cyan that marks the current position or selection in a plot.
pub const HIGHLIGHT: Color32 = Color32::from_rgb(80, 200, 240);
/// Unlit button, LED or switch.
pub const OFF_GREY: Color32 = Color32::from_gray(60);
/// Playing / running indicator.
pub const PLAY_GREEN: Color32 = Color32::from_rgb(80, 240, 120);
/// The line through the middle of a bipolar fader.
pub const CENTER_LINE: Color32 = Color32::from_gray(110);
/// Fill of a fader and of the controls that look like one.
pub const FADER_FILL: Color32 = Color32::from_rgb(80, 180, 240);
/// A fader that is being overridden by the mouse.
pub const FADER_ACTIVE: Color32 = Color32::from_rgb(240, 160, 40);
/// Lighter violet for the lock icon of a macro, readable on the macro tint.
pub const MACRO_LOCK: Color32 = Color32::from_rgb(180, 160, 220);
/// Alternate row shading in lists.
pub const ROW_STRIPE: Color32 = Color32::from_rgba_premultiplied(6, 6, 6, 6);

/// The checkerboard drawn behind translucent previews.
pub fn draw_checkerboard(painter: &egui::Painter, rect: egui::Rect, cell: f32) {
    let cols = (rect.width() / cell).ceil() as i32;
    let rows = (rect.height() / cell).ceil() as i32;
    for y in 0..rows {
        for x in 0..cols {
            let color = if (x + y) % 2 == 0 { CHECKER_DARK } else { CHECKER_LIGHT };
            let cell_rect = egui::Rect::from_min_size(
                egui::pos2(rect.min.x + x as f32 * cell, rect.min.y + y as f32 * cell),
                egui::Vec2::splat(cell),
            )
            .intersect(rect);
            painter.rect_filled(cell_rect, 0.0, color);
        }
    }
}

// ---------------------------------------------------------------------------
// Scope traces
// ---------------------------------------------------------------------------

/// One colour per Scope input. Hues are spread around the wheel and the
/// lightness is varied so neighbouring traces stay apart for colour-blind
/// viewers too, all bright enough for the dark scope background. Order
/// matters: the first colours are the most commonly used inputs.
pub const SCOPE_TRACES: [Color32; 8] = [
    Color32::from_rgb(80, 230, 110),
    Color32::from_rgb(255, 150, 60),
    Color32::from_rgb(90, 175, 255),
    Color32::from_rgb(250, 230, 70),
    Color32::from_rgb(235, 90, 190),
    Color32::from_rgb(190, 160, 255),
    Color32::from_rgb(255, 85, 85),
    Color32::from_rgb(235, 235, 235),
];

// ---------------------------------------------------------------------------
// Special accent (neither state nor type)
// ---------------------------------------------------------------------------

/// Rose/magenta — "this is a container" accent for Subgraph nodes.
pub const ACCENT_SUBGRAPH: Color32 = Color32::from_rgb(190, 90, 150);
/// Violet — "this is a packaged macro instance" accent. Locked Subgraphs
/// (macros instantiated from the library) use this so they read as distinct
/// from editable Subgraphs at a glance.
pub const ACCENT_MACRO: Color32 = Color32::from_rgb(140, 110, 220);
/// Mappings: the pulsing frame of a control waiting for its source and the
/// LED of everything that is mapped. Lime, which no selection, link, macro,
/// type or warning colour is.
pub const MAPPING: Color32 = Color32::from_rgb(190, 230, 60);
/// The text on a `MAPPING` tag.
pub const MAPPING_ON: Color32 = Color32::from_rgb(30, 40, 10);
/// Identify: the lit button, the banner, the status-bar light and the outline
/// of what is lit. A pale lamp yellow, apart from the warning amber, the
/// mapping lime and the danger red.
pub const IDENTIFY: Color32 = Color32::from_rgb(255, 232, 130);
/// Text on a lit `IDENTIFY` button.
pub const IDENTIFY_ON: Color32 = Color32::from_rgb(50, 38, 0);
/// Tint of a table row whose fixture is lit.
pub const IDENTIFY_FILL: Color32 = Color32::from_rgba_premultiplied(40, 36, 20, 40);
/// The "xN" badge of a linked subgraph and the banner inside its definition.
pub const LINK_BADGE: Color32 = Color32::from_rgb(120, 200, 220);
/// The "x16" on a node that runs once per lane of a bus.
pub const LANE_BADGE: Color32 = Color32::from_rgb(240, 190, 80);
pub const LINK_BANNER_FILL: Color32 = Color32::from_rgba_premultiplied(20, 44, 52, 220);

/// Linear blend from `a` toward `b` by `t` (0..=1). Used to tint accent
/// colours with the neutral title-bar dark so white text stays readable.
pub fn mix_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let lerp = |x: u8, y: u8| ((1.0 - t) * x as f32 + t * y as f32).round() as u8;
    Color32::from_rgba_unmultiplied(
        lerp(a.r(), b.r()),
        lerp(a.g(), b.g()),
        lerp(a.b(), b.b()),
        255,
    )
}

// ---------------------------------------------------------------------------
// Alpha overlays (premultiplied form required for const)
// ---------------------------------------------------------------------------

/// Selection rectangle fill — semi-transparent primary.
/// A selectable thing under the pointer: the selection's blue, half as strong.
pub const SEM_PRIMARY_SOFT: Color32 = Color32::from_rgba_premultiplied(50, 80, 128, 128);
pub const SEM_PRIMARY_FILL: Color32 = Color32::from_rgba_premultiplied(100, 160, 255, 30);
/// Wash drawn on top of overridden controls.
pub const SEM_WARNING_FILL: Color32 = Color32::from_rgba_premultiplied(220, 150, 40, 130);
/// White halo behind selected wires — premultiplied form of white at α180.
pub const WIRE_HALO: Color32 = Color32::from_rgba_premultiplied(180, 180, 180, 180);
/// A cable that carries wires of different port types.
pub const WIRE_CABLE: Color32 = Color32::from_gray(175);
/// Factor applied to wires that are not part of the focused selection or run.
pub const WIRE_DIM: f32 = 0.22;
/// Wash drawn on top of disabled nodes to flatten them.
pub const DISABLED_WASH: Color32 = Color32::from_rgba_premultiplied(25, 25, 26, 225);
/// Darker band drawn over peak-meter bars to indicate RMS level.
pub const RMS_WASH: Color32 = Color32::from_rgba_premultiplied(20, 20, 20, 128);

// ---------------------------------------------------------------------------
// Linked sets
// ---------------------------------------------------------------------------

/// A colour for a named link (the stack an effect belongs to), the same every
/// time for the same name, with hues spread so neighbouring names differ.
pub fn link_color(name: &str) -> Color32 {
    let mut h: u32 = 2_166_136_261;
    for b in name.bytes() {
        h = (h ^ b as u32).wrapping_mul(16_777_619);
    }
    let hue = (h % 360) as f32 / 360.0;
    egui::ecolor::Hsva::new(hue, 0.55, 0.85, 1.0).into()
}
