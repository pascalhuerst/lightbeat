//! Input controllers: the user-configurable bridge between physical input
//! devices (MIDI, later: keyboard/HID/joystick) and the node graph.
//!
//! Design:
//! - An `InputController` is a persistent virtual slot with a kind-specific
//!   binding (e.g. a MIDI port name to match). Connection to the hardware is
//!   lazy/reconnectable — if the hardware is absent, the virtual controller
//!   still exists and emits 0s.
//! - Each controller owns a list of `LearnedInput`s that route specific
//!   incoming events (MIDI CC #7, MIDI Note 60, ...) to a named output.
//! - Per-input `InputBindingMode` (Value / TriggerOnPress / TriggerOnRelease)
//!   is applied by the engine node when reading, so the shared state can stay
//!   minimal (just the "raw current value").
//!
//! Threading:
//! - The midir backend callback runs on midir's internal thread. It writes
//!   into `ControllerRuntime::values` under a short Mutex lock.
//! - Absent hardware is looked for on setup load, when a controller is edited,
//!   and when the user asks for a rescan; never on a timer.
//! - The engine thread reads values; the UI thread reads values + consumes
//!   the learn buffer.

pub mod midi;
pub mod x1;

use std::collections::VecDeque;
use std::sync::Arc;
use parking_lot::Mutex;

use serde::{Deserialize, Serialize};

use self::midi::{MidiSession, MidiSource};
use self::x1::{X1Session, X1Source};

// ---------------------------------------------------------------------------
// Persistent types (stored in SetupFile)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InputController {
    pub id: u32,
    pub name: String,
    pub kind: InputControllerKind,
    #[serde(default)]
    pub inputs: Vec<LearnedInput>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum InputControllerKind {
    Midi {
        /// Hardware port display name (matched against system-enumerated
        /// ports at reconnect time). Empty = no mapping.
        hw_port_name: String,
    },
    /// Behringer BCF2000 with factory preset 1. Fixed 44-input layout,
    /// bidirectional CC (motor faders, LED rings, button LEDs driven by the
    /// graph). `hw_output_port` is required for any of the feedback to work.
    Bcf2000 {
        hw_input_port: String,
        #[serde(default)]
        hw_output_port: String,
    },
    /// Ableton Push 1 in User mode. Fixed layout covering pads (64),
    /// encoders (11 relative-1), transport, navigation, row buttons, and the
    /// touch strip. `hw_output_port` drives pad + button LEDs.
    Push1 {
        hw_input_port: String,
        #[serde(default)]
        hw_output_port: String,
    },
    /// Native Instruments Kontrol X1 (Mk1). USB HID (not MIDI) — auto-found
    /// by VID/PID (0x17CC / 0x2305); no port config needed. Fixed layout,
    /// no learn mode.
    X1,
    /// Novation Launchpad S. Class-compliant MIDI device. 8×8 velocity-
    /// sensitive pad grid, 8 scene/launch buttons along the right, 8 mode
    /// buttons along the top. Per-pad LED feedback with 4-level red
    /// brightness encoding (green/amber/orange available in the hardware
    /// but not exposed by the current feedback path).
    LaunchpadS {
        hw_input_port: String,
        #[serde(default)]
        hw_output_port: String,
    },
}

impl InputControllerKind {
    pub fn label(&self) -> &'static str {
        match self {
            InputControllerKind::Midi { .. } => "MIDI",
            InputControllerKind::Bcf2000 { .. } => "BCF2000",
            InputControllerKind::Push1 { .. } => "Push 1",
            InputControllerKind::X1 => "X1",
            InputControllerKind::LaunchpadS { .. } => "Launchpad S",
        }
    }

    /// MIDI input port name (empty when not configured). X1 is USB HID, not
    /// MIDI, so it returns an empty string — the reconcile loop branches on
    /// the variant directly.
    pub fn input_port(&self) -> &str {
        match self {
            InputControllerKind::Midi { hw_port_name } => hw_port_name,
            InputControllerKind::Bcf2000 { hw_input_port, .. } => hw_input_port,
            InputControllerKind::Push1 { hw_input_port, .. } => hw_input_port,
            InputControllerKind::LaunchpadS { hw_input_port, .. } => hw_input_port,
            InputControllerKind::X1 => "",
        }
    }

    /// MIDI output port name, if the kind supports feedback (empty string if not set).
    pub fn output_port(&self) -> &str {
        match self {
            InputControllerKind::Midi { .. } => "",
            InputControllerKind::Bcf2000 { hw_output_port, .. } => hw_output_port,
            InputControllerKind::Push1 { hw_output_port, .. } => hw_output_port,
            InputControllerKind::LaunchpadS { hw_output_port, .. } => hw_output_port,
            InputControllerKind::X1 => "",
        }
    }

    /// True if the kind supports graph → device feedback.
    pub fn has_feedback(&self) -> bool {
        matches!(
            self,
            InputControllerKind::Bcf2000 { .. }
                | InputControllerKind::Push1 { .. }
                | InputControllerKind::X1
                | InputControllerKind::LaunchpadS { .. }
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LearnedInput {
    pub id: u32,
    pub name: String,
    pub source: InputSource,
    #[serde(default = "default_binding_mode")]
    pub mode: InputBindingMode,
    /// When true, this mapping does not receive feedback from the graph:
    /// no MIDI is sent back to the device for it, and the input controller
    /// node does not expose a feedback input port for it.
    #[serde(default)]
    pub disable_feedback: bool,
}

fn default_binding_mode() -> InputBindingMode { InputBindingMode::Value }

impl LearnedInput {
    /// True when this input is a push button to the graph and the mappings: a
    /// source that can only be on or off, or any other one read as a button.
    /// A CC or a note with velocity does not say what kind of control sends
    /// it, so the mode is where that is decided.
    pub fn is_button(&self) -> bool {
        self.source.is_binary() || self.mode != InputBindingMode::Value
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum InputSource {
    Midi(MidiSource),
    X1(X1Source),
}

impl InputSource {
    /// True if this source produces a discrete on/off state (vs. a continuous
    /// 0..1 value). Determines which modes are meaningful.
    pub fn is_binary(&self) -> bool {
        match self {
            InputSource::Midi(m) => m.is_binary(),
            InputSource::X1(s) => s.is_binary(),
        }
    }

    /// True for an endless encoder whose value runs round and round 0..1: a
    /// phase, not a level. MIDI relative encoders stop at 0 and 1 instead.
    pub fn wraps(&self) -> bool {
        matches!(self, InputSource::X1(X1Source::Encoder(_)))
    }

    /// True for a control with no resting position, which cannot be read as
    /// a button: there is no "down" to cross.
    pub fn is_encoder(&self) -> bool {
        self.wraps() || matches!(self, InputSource::Midi(midi::MidiSource::CcRelative { .. }))
    }

    pub fn label(&self) -> String {
        match self {
            InputSource::Midi(m) => m.label(),
            InputSource::X1(s) => s.label(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum InputBindingMode {
    /// Continuous value, or "1 while held" for binary sources.
    Value,
    /// On while the control is above one half: a push button that arrives as
    /// a CC or as a note with velocity.
    Button,
    /// 1.0 pulse for one engine tick on activation.
    TriggerOnPress,
    /// 1.0 pulse for one engine tick on deactivation.
    TriggerOnRelease,
}

impl InputBindingMode {
    pub fn label(&self) -> &'static str {
        match self {
            InputBindingMode::Value => "Value",
            InputBindingMode::Button => "Button",
            InputBindingMode::TriggerOnPress => "Trigger on Press",
            InputBindingMode::TriggerOnRelease => "Trigger on Release",
        }
    }
}

// ---------------------------------------------------------------------------
// Runtime shared state
// ---------------------------------------------------------------------------

/// One entry in the controller activity log — used by the debug panel to
/// show what the device is actually sending. Capped to a small ring in
/// `ControllerRuntime::activity_log`.
#[derive(Debug, Clone)]
pub struct ActivityLogEntry {
    /// Raw wire-level bytes when available (MIDI kinds). `None` for
    /// controllers that don't have a meaningful byte-level representation
    /// (e.g. X1 USB HID — the driver decodes the packet into structured
    /// events before we see them).
    pub raw: Option<Vec<u8>>,
    /// None when the message couldn't be parsed to a known source.
    pub decoded: Option<(InputSource, f32)>,
    /// Index into `inputs` of the learned input this matched, if any.
    pub matched_input_idx: Option<usize>,
}

/// Per-controller live state. Shared between midir callback, engine, and UI.
pub struct ControllerRuntime {
    pub id: u32,
    pub name: String,
    pub kind: InputControllerKind,
    pub inputs: Vec<LearnedInput>,
    /// One entry per input, same order as `inputs`. Raw current value:
    /// continuous 0..1, or 0.0/1.0 for binary (1 while held).
    pub values: Vec<f32>,
    /// Graph → device feedback values, same length as `inputs`. Only used by
    /// kinds where `has_feedback()` is true. The session's feedback worker
    /// thread polls this and emits MIDI CC when values change.
    pub out_values: Vec<f32>,
    /// Connection status for UI badges.
    pub status: ConnectionStatus,
    /// When Some, incoming raw events are captured into `learn_buffer` for
    /// the UI to pick the next as a new learned input.
    pub learning: bool,
    pub learn_buffer: VecDeque<InputSource>,
    /// Rolling log of the most recent controller events. Used by the debug
    /// panel to verify what the hardware is sending. Always populated; cheap
    /// (a few pushes per message), capped via `ACTIVITY_LOG_CAPACITY`.
    pub activity_log: VecDeque<ActivityLogEntry>,
    /// Debug panel open/closed in the UI. Purely cosmetic; the log itself is
    /// always collected.
    pub debug_open: bool,
    /// When true, the engine input-controller node stops writing the graph's
    /// inputs into `out_values` — leaving the debug panel's test sliders in
    /// sole control. Flip off to hand control back to the graph.
    pub debug_feedback_override: bool,
    /// When true (and `debug_feedback_override` is on), debug-slider writes
    /// to `out_values` are also mirrored into `values` so the engine node's
    /// *output* ports reflect the slider — lets you probe graph consumers
    /// without moving the hardware.
    pub debug_loopback: bool,
    /// When true, touching a control on the device causes the inputs table
    /// to jump to the matching row and highlight it briefly. Useful for
    /// discovering which Pad / Encoder / CC the hardware is sending.
    pub debug_highlight_on_touch: bool,
    /// Last matched input index (for highlighting). Updated by the MIDI
    /// handler whenever `debug_highlight_on_touch` is on.
    pub last_match_idx: Option<usize>,
    pub last_match_instant: Option<std::time::Instant>,
    /// When set, the next MIDI message replaces the source of the input
    /// with this id. Cleared on first match. Used by the per-row "Learn"
    /// button to fix mis-mapped factory preset CCs.
    pub relearn_input_id: Option<u32>,
    /// When the device last sent anything, whether or not it matched an
    /// input. The activity light of the Setup tab reads it; the log above is
    /// capped, so its length cannot say this.
    pub last_event: Option<std::time::Instant>,
    /// How many events the device has sent, ever. The log is capped and has
    /// no numbers, so this is how a reader (the mappings' learn) knows how
    /// many of its entries are new.
    pub event_seq: u64,
}

/// Keep the log small so UI rendering stays cheap on Push-class devices that
/// can blast hundreds of messages per second during a pad sweep.
pub const ACTIVITY_LOG_CAPACITY: usize = 128;

impl ControllerRuntime {
    /// Appends to the activity log (kept small) and notes that the device is alive.
    pub fn log_event(&mut self, entry: ActivityLogEntry) {
        self.activity_log.push_back(entry);
        while self.activity_log.len() > ACTIVITY_LOG_CAPACITY {
            self.activity_log.pop_front();
        }
        self.last_event = Some(std::time::Instant::now());
        self.event_seq += 1;
    }

    pub fn from_persistent(c: &InputController) -> Self {
        // Kinds that ship with a canonical layout: use the saved inputs if
        // the user has customised anything (non-empty list from a previous
        // session), otherwise fall back to the factory defaults. This means
        // the shipped CC numbers are just the starting point — once the
        // user re-learns a row, that edit sticks.
        let inputs = match &c.kind {
            InputControllerKind::Bcf2000 { .. } if c.inputs.is_empty() => bcf2000_preset1_inputs(),
            InputControllerKind::Push1 { .. } if c.inputs.is_empty() => push1_preset_inputs(),
            InputControllerKind::X1 if c.inputs.is_empty() => x1::x1_preset_inputs(1),
            InputControllerKind::LaunchpadS { .. } if c.inputs.is_empty() => launchpad_preset_inputs(),
            _ => c.inputs.clone(),
        };
        let n = inputs.len();
        Self {
            id: c.id,
            name: c.name.clone(),
            kind: c.kind.clone(),
            inputs,
            values: vec![0.0; n],
            out_values: vec![0.0; n],
            status: ConnectionStatus::Disconnected,
            learning: false,
            learn_buffer: VecDeque::new(),
            activity_log: VecDeque::with_capacity(ACTIVITY_LOG_CAPACITY),
            debug_open: false,
            debug_feedback_override: false,
            debug_loopback: false,
            debug_highlight_on_touch: false,
            last_match_idx: None,
            last_match_instant: None,
            relearn_input_id: None,
            last_event: None,
            event_seq: 0,
        }
    }

    pub fn to_persistent(&self) -> InputController {
        // Always serialize the inputs — including for kinds that ship with a
        // factory preset. If the user re-learned CCs or renamed rows those
        // edits must persist across app restarts.
        let inputs = self.inputs.clone();
        InputController {
            id: self.id,
            name: self.name.clone(),
            kind: self.kind.clone(),
            inputs,
        }
    }

    pub fn resize_values(&mut self) {
        self.values.resize(self.inputs.len(), 0.0);
        self.out_values.resize(self.inputs.len(), 0.0);
    }
}

// ---------------------------------------------------------------------------
// BCF2000 factory preset 1 layout
// ---------------------------------------------------------------------------

/// Canonical BCF2000 preset 1 control map. All channel 1. Widely documented as
/// the out-of-the-box factory default; the device manual doesn't spell it out
/// per-control but Behringer's community preset library and decades of
/// DAW-template work converge on these CC numbers.
pub fn bcf2000_preset1_inputs() -> Vec<LearnedInput> {
    use self::midi::MidiSource;
    let ch = 1u8;
    let mut inputs = Vec::with_capacity(44);
    let mut id: u32 = 1;

    let push_cc = |inputs: &mut Vec<LearnedInput>, id: &mut u32, name: &str, cc: u8, mode: InputBindingMode| {
        inputs.push(LearnedInput {
            id: *id,
            name: name.to_string(),
            source: InputSource::Midi(MidiSource::Cc { channel: ch, controller: cc }),
            mode,
            disable_feedback: false,
        });
        *id += 1;
    };
    let (value, button) = (InputBindingMode::Value, InputBindingMode::Button);

    // 8 faders → CC 81..88 (continuous).
    for i in 0..8 { push_cc(&mut inputs, &mut id, &format!("Fader {}", i + 1), 81 + i as u8, value); }
    // 8 encoder rotations → CC 1..8 (continuous).
    for i in 0..8 { push_cc(&mut inputs, &mut id, &format!("Enc {}", i + 1), 1 + i as u8, value); }
    // 8 encoder pushes → CC 33..40 (binary).
    for i in 0..8 { push_cc(&mut inputs, &mut id, &format!("Enc {} Push", i + 1), 33 + i as u8, button); }
    // Top row buttons → CC 65..72 (binary).
    for i in 0..8 { push_cc(&mut inputs, &mut id, &format!("Btn Top {}", i + 1), 65 + i as u8, button); }
    // Bottom row buttons → CC 73..80 (binary).
    for i in 0..8 { push_cc(&mut inputs, &mut id, &format!("Btn Bot {}", i + 1), 73 + i as u8, button); }
    // 4 free buttons → CC 89..92 (binary).
    for i in 0..4 { push_cc(&mut inputs, &mut id, &format!("Btn Free {}", i + 1), 89 + i as u8, button); }

    inputs
}

// ---------------------------------------------------------------------------
// Ableton Push 1 — User Mode layout
// ---------------------------------------------------------------------------

/// Canonical Push 1 User Mode mapping. Notes and CCs match the Push 2 MIDI
/// map (Ableton kept the layout identical across hardware where possible);
/// the pushmod firmware and Carlborg/hardpush confirm the same numbers on
/// Push 1. All messages on MIDI channel 1.
///
/// Pads are laid out with row 1 = bottom row (as shipped), so pad 0 is
/// bottom-left and pad 63 is top-right. Inner layout: `Pad r{row}c{col}`
/// where row 1 is the bottom row.
pub fn push1_preset_inputs() -> Vec<LearnedInput> {
    use self::midi::MidiSource;
    let ch = 1u8;
    let mut inputs = Vec::with_capacity(120);
    let mut id: u32 = 1;

    let push = |inputs: &mut Vec<LearnedInput>, id: &mut u32, name: String, source: MidiSource| {
        // Every plain CC of the Push is a button; its encoders are relative.
        let mode = if matches!(source, MidiSource::Cc { .. }) { InputBindingMode::Button } else { InputBindingMode::Value };
        inputs.push(LearnedInput {
            id: *id,
            name,
            source: InputSource::Midi(source),
            mode,
            disable_feedback: false,
        });
        *id += 1;
    };

    // Pads — 64 notes (36..99). Velocity-preserving.
    for row in 1..=8u8 {
        for col in 1..=8u8 {
            let note = 36 + (row - 1) * 8 + (col - 1);
            push(
                &mut inputs, &mut id,
                format!("Pad r{}c{}", row, col),
                MidiSource::NoteVelocity { channel: ch, note },
            );
        }
    }

    // Relative encoders.
    let encoders: &[(u8, &str)] = &[
        (14, "Enc Tempo"),
        (15, "Enc Swing"),
        (71, "Enc Track 1"),
        (72, "Enc Track 2"),
        (73, "Enc Track 3"),
        (74, "Enc Track 4"),
        (75, "Enc Track 5"),
        (76, "Enc Track 6"),
        (77, "Enc Track 7"),
        (78, "Enc Track 8"),
        (79, "Enc Master"),
    ];
    for (cc, name) in encoders {
        push(
            &mut inputs, &mut id,
            (*name).to_string(),
            MidiSource::CcRelative { channel: ch, controller: *cc },
        );
    }

    // Encoder touch sensors (Notes 0..10).
    let touches: &[(u8, &str)] = &[
        (0, "Touch Track 1"),
        (1, "Touch Track 2"),
        (2, "Touch Track 3"),
        (3, "Touch Track 4"),
        (4, "Touch Track 5"),
        (5, "Touch Track 6"),
        (6, "Touch Track 7"),
        (7, "Touch Track 8"),
        (8, "Touch Master"),
        (9, "Touch Swing"),
        (10, "Touch Tempo"),
    ];
    for (note, name) in touches {
        push(
            &mut inputs, &mut id,
            (*name).to_string(),
            MidiSource::Note { channel: ch, note: *note },
        );
    }

    // Touch strip / ribbon — 14-bit pitch bend.
    push(
        &mut inputs, &mut id,
        "Slider".to_string(),
        MidiSource::PitchBend { channel: ch },
    );

    // Row buttons.
    for i in 0..8u8 {
        push(
            &mut inputs, &mut id,
            format!("Btn Top {}", i + 1),
            MidiSource::Cc { channel: ch, controller: 102 + i },
        );
    }
    for i in 0..8u8 {
        push(
            &mut inputs, &mut id,
            format!("Btn Bot {}", i + 1),
            MidiSource::Cc { channel: ch, controller: 20 + i },
        );
    }

    // Transport + navigation + a few common control buttons. Mapping per
    // Push2-map.json (identical for Push 1 where the button exists).
    let buttons: &[(u8, &str)] = &[
        (85, "Play"),
        (86, "Record"),
        (29, "Stop"),
        (49, "Shift"),
        (48, "Select"),
        (46, "Up"),
        (47, "Down"),
        (44, "Left"),
        (45, "Right"),
        (55, "Octave Up"),
        (54, "Octave Down"),
        (62, "Page Left"),
        (63, "Page Right"),
        (50, "Note"),
        (51, "Session"),
        (60, "Mute"),
        (61, "Solo"),
        (28, "Master"),
        (9, "Metronome"),
        (3, "Tap Tempo"),
        (119, "Undo"),
        (118, "Delete"),
    ];
    for (cc, name) in buttons {
        push(
            &mut inputs, &mut id,
            (*name).to_string(),
            MidiSource::Cc { channel: ch, controller: *cc },
        );
    }

    inputs
}

// ---------------------------------------------------------------------------
// Novation Launchpad S — preset layout
// ---------------------------------------------------------------------------

/// Canonical Launchpad S mapping in the default X-Y layout. Everything on
/// channel 1. Grid pads + 8 side (scene-launch) buttons share the same
/// note-number space: `note = row * 16 + col`, with col 0..=7 for grid and
/// col 8 for the side button. Rows run top (0) to bottom (7). Top mode
/// buttons are CC 104..=111.
pub fn launchpad_preset_inputs() -> Vec<LearnedInput> {
    use self::midi::MidiSource;
    let ch = 1u8;
    let mut inputs = Vec::with_capacity(64 + 8 + 8);
    let mut id: u32 = 1;

    // 8×8 grid — a note per pad. The Launchpad S does not sense how hard a
    // pad is hit, so every control of it is a button.
    for row in 0..8u8 {
        for col in 0..8u8 {
            inputs.push(LearnedInput {
                id,
                name: format!("Pad r{}c{}", row + 1, col + 1),
                source: InputSource::Midi(MidiSource::NoteVelocity {
                    channel: ch,
                    note: row * 16 + col,
                }),
                mode: InputBindingMode::Button,
                disable_feedback: false,
            });
            id += 1;
        }
    }

    // 8 side (scene-launch) buttons — also notes, col=8 in the same grid.
    for row in 0..8u8 {
        inputs.push(LearnedInput {
            id,
            name: format!("Side {}", row + 1),
            source: InputSource::Midi(MidiSource::NoteVelocity {
                channel: ch,
                note: row * 16 + 8,
            }),
            mode: InputBindingMode::Button,
            disable_feedback: false,
        });
        id += 1;
    }

    // 8 top mode buttons — CC 104..=111.
    let top_names = ["Up", "Down", "Left", "Right", "Session", "User 1", "User 2", "Mixer"];
    for (i, label) in top_names.iter().enumerate() {
        inputs.push(LearnedInput {
            id,
            name: format!("Top {}", label),
            source: InputSource::Midi(MidiSource::Cc {
                channel: ch,
                controller: 104 + i as u8,
            }),
            mode: InputBindingMode::Button,
            disable_feedback: false,
        });
        id += 1;
    }

    inputs
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionStatus {
    Disconnected,
    Connected,
    /// Port is configured but not currently available on the system.
    Waiting,
}

pub type SharedControllers = Arc<Mutex<Vec<ControllerRuntime>>>;

// ---------------------------------------------------------------------------
// Manager
// ---------------------------------------------------------------------------

/// An active session for one hardware controller. Midi-based kinds use
/// `Midi`; the USB-HID Kontrol X1 uses `X1`.
enum Session {
    Midi(MidiSession),
    X1(X1Session),
}

impl Session {
    fn controller_id(&self) -> u32 {
        match self {
            Session::Midi(s) => s.controller_id,
            Session::X1(s) => s.controller_id,
        }
    }
}

/// Owns active sessions and a reconnect worker. Controllers themselves
/// live inside `SharedControllers`.
pub struct InputControllerManager {
    pub shared: SharedControllers,
    /// Active per-controller sessions (dropped on disconnect / removal).
    sessions: Vec<Session>,
    next_input_id: u32,
    /// Why the X1 could not be opened last time, so a rescan only reports a
    /// reason when it changes.
    x1_error: Option<String>,
}

impl InputControllerManager {
    pub fn new() -> Self {
        Self {
            shared: Arc::new(Mutex::new(Vec::new())),
            sessions: Vec::new(),
            next_input_id: 1,
            x1_error: None,
        }
    }

    /// Replace the entire controller set (called on setup load/undo/redo).
    /// Drops and rebuilds sessions as needed.
    pub fn set_controllers(&mut self, controllers: &[InputController]) {
        // Close all existing sessions; we'll rebuild below as needed.
        self.sessions.clear();

        let mut state = self.shared.lock();
        *state = controllers.iter().map(ControllerRuntime::from_persistent).collect();
        drop(state);

        // Ensure next_input_id stays above any existing ids.
        self.next_input_id = controllers.iter()
            .flat_map(|c| c.inputs.iter().map(|i| i.id))
            .max()
            .unwrap_or(0)
            .saturating_add(1)
            .max(1);

        self.reconcile_sessions();
    }

    /// Export current controllers for setup save.
    pub fn export(&self) -> Vec<InputController> {
        let state = self.shared.lock();
        state.iter().map(ControllerRuntime::to_persistent).collect()
    }

    pub fn add_controller(&mut self, name: String) -> u32 {
        let mut state = self.shared.lock();
        let id = state.iter().map(|c| c.id).max().unwrap_or(0) + 1;
        state.push(ControllerRuntime {
            id,
            name,
            kind: InputControllerKind::Midi { hw_port_name: String::new() },
            inputs: Vec::new(),
            values: Vec::new(),
            out_values: Vec::new(),
            status: ConnectionStatus::Disconnected,
            learning: false,
            learn_buffer: VecDeque::new(),
            activity_log: VecDeque::with_capacity(ACTIVITY_LOG_CAPACITY),
            debug_open: false,
            debug_feedback_override: false,
            debug_loopback: false,
            debug_highlight_on_touch: false,
            last_match_idx: None,
            last_match_instant: None,
            relearn_input_id: None,
            last_event: None,
            event_seq: 0,
        });
        drop(state);
        self.reconcile_sessions();
        id
    }

    /// Add an Ableton Push 1 controller — fixed layout for User Mode.
    pub fn add_push1(&mut self, name: String) -> u32 {
        let mut state = self.shared.lock();
        let id = state.iter().map(|c| c.id).max().unwrap_or(0) + 1;
        let inputs = push1_preset_inputs();
        let n = inputs.len();
        let max_input_id = inputs.iter().map(|i| i.id).max().unwrap_or(0);
        if max_input_id >= self.next_input_id {
            self.next_input_id = max_input_id + 1;
        }
        state.push(ControllerRuntime {
            id,
            name,
            kind: InputControllerKind::Push1 {
                hw_input_port: String::new(),
                hw_output_port: String::new(),
            },
            inputs,
            values: vec![0.0; n],
            out_values: vec![0.0; n],
            status: ConnectionStatus::Disconnected,
            learning: false,
            learn_buffer: VecDeque::new(),
            activity_log: VecDeque::with_capacity(ACTIVITY_LOG_CAPACITY),
            debug_open: false,
            debug_feedback_override: false,
            debug_loopback: false,
            debug_highlight_on_touch: false,
            last_match_idx: None,
            last_match_instant: None,
            relearn_input_id: None,
            last_event: None,
            event_seq: 0,
        });
        drop(state);
        self.reconcile_sessions();
        id
    }

    /// Add a Novation Launchpad S. MIDI-based; factory layout is
    /// 64 grid pads + 8 side + 8 top CC buttons.
    pub fn add_launchpad(&mut self, name: String) -> u32 {
        let mut state = self.shared.lock();
        let id = state.iter().map(|c| c.id).max().unwrap_or(0) + 1;
        let inputs = launchpad_preset_inputs();
        let n = inputs.len();
        let max_input_id = inputs.iter().map(|i| i.id).max().unwrap_or(0);
        if max_input_id >= self.next_input_id {
            self.next_input_id = max_input_id + 1;
        }
        state.push(ControllerRuntime {
            id,
            name,
            kind: InputControllerKind::LaunchpadS {
                hw_input_port: String::new(),
                hw_output_port: String::new(),
            },
            inputs,
            values: vec![0.0; n],
            out_values: vec![0.0; n],
            status: ConnectionStatus::Disconnected,
            learning: false,
            learn_buffer: VecDeque::new(),
            activity_log: VecDeque::with_capacity(ACTIVITY_LOG_CAPACITY),
            debug_open: false,
            debug_feedback_override: false,
            debug_loopback: false,
            debug_highlight_on_touch: false,
            last_match_idx: None,
            last_match_instant: None,
            relearn_input_id: None,
            last_event: None,
            event_seq: 0,
        });
        drop(state);
        self.reconcile_sessions();
        id
    }

    /// Add a BCF2000 controller — preset-1 input layout is populated
    /// automatically. `add_controller` is the generic path.
    pub fn add_bcf2000(&mut self, name: String) -> u32 {
        let mut state = self.shared.lock();
        let id = state.iter().map(|c| c.id).max().unwrap_or(0) + 1;
        let inputs = bcf2000_preset1_inputs();
        let n = inputs.len();
        // Bump next_input_id so any future learn/add doesn't collide.
        let max_input_id = inputs.iter().map(|i| i.id).max().unwrap_or(0);
        if max_input_id >= self.next_input_id {
            self.next_input_id = max_input_id + 1;
        }
        state.push(ControllerRuntime {
            id,
            name,
            kind: InputControllerKind::Bcf2000 {
                hw_input_port: String::new(),
                hw_output_port: String::new(),
            },
            inputs,
            values: vec![0.0; n],
            out_values: vec![0.0; n],
            status: ConnectionStatus::Disconnected,
            learning: false,
            learn_buffer: VecDeque::new(),
            activity_log: VecDeque::with_capacity(ACTIVITY_LOG_CAPACITY),
            debug_open: false,
            debug_feedback_override: false,
            debug_loopback: false,
            debug_highlight_on_touch: false,
            last_match_idx: None,
            last_match_instant: None,
            relearn_input_id: None,
            last_event: None,
            event_seq: 0,
        });
        drop(state);
        self.reconcile_sessions();
        id
    }

    /// Add a Native Instruments Kontrol X1 controller — fixed factory input
    /// layout, no MIDI port config (USB HID, auto-found by VID/PID).
    pub fn add_x1(&mut self, name: String) -> u32 {
        let mut state = self.shared.lock();
        let id = state.iter().map(|c| c.id).max().unwrap_or(0) + 1;
        let inputs = x1::x1_preset_inputs(self.next_input_id);
        let n = inputs.len();
        let max_input_id = inputs.iter().map(|i| i.id).max().unwrap_or(0);
        if max_input_id >= self.next_input_id {
            self.next_input_id = max_input_id + 1;
        }
        state.push(ControllerRuntime {
            id,
            name,
            kind: InputControllerKind::X1,
            inputs,
            values: vec![0.0; n],
            out_values: vec![0.0; n],
            status: ConnectionStatus::Disconnected,
            learning: false,
            learn_buffer: VecDeque::new(),
            activity_log: VecDeque::with_capacity(ACTIVITY_LOG_CAPACITY),
            debug_open: false,
            debug_feedback_override: false,
            debug_loopback: false,
            debug_highlight_on_touch: false,
            last_match_idx: None,
            last_match_instant: None,
            relearn_input_id: None,
            last_event: None,
            event_seq: 0,
        });
        drop(state);
        self.reconcile_sessions();
        id
    }

    pub fn remove_controller(&mut self, id: u32) {
        let mut state = self.shared.lock();
        state.retain(|c| c.id != id);
        drop(state);
        self.reconcile_sessions();
    }

    /// Change the hardware input port mapping for a controller. Triggers
    /// reconnect. Preserves the kind's extra fields (e.g. BCF2000's output
    /// port mapping).
    pub fn set_hw_port(&mut self, id: u32, port: String) {
        {
            let mut state = self.shared.lock();
            if let Some(c) = state.iter_mut().find(|c| c.id == id) {
                match &mut c.kind {
                    InputControllerKind::Midi { hw_port_name } => *hw_port_name = port,
                    InputControllerKind::Bcf2000 { hw_input_port, .. } => *hw_input_port = port,
                    InputControllerKind::Push1 { hw_input_port, .. } => *hw_input_port = port,
                    InputControllerKind::LaunchpadS { hw_input_port, .. } => *hw_input_port = port,
                    InputControllerKind::X1 => {} // no port config
                }
                c.status = ConnectionStatus::Disconnected;
            }
        }
        self.reconcile_sessions();
    }

    /// Change the hardware output port (used for motor fader / LED feedback
    /// on BCF2000 / Push 1 / any feedback-capable kinds). No-op for plain MIDI.
    pub fn set_hw_output_port(&mut self, id: u32, port: String) {
        {
            let mut state = self.shared.lock();
            if let Some(c) = state.iter_mut().find(|c| c.id == id) {
                match &mut c.kind {
                    InputControllerKind::Bcf2000 { hw_output_port, .. } => *hw_output_port = port,
                    InputControllerKind::Push1 { hw_output_port, .. } => *hw_output_port = port,
                    InputControllerKind::LaunchpadS { hw_output_port, .. } => *hw_output_port = port,
                    _ => {}
                }
                c.status = ConnectionStatus::Disconnected;
            }
        }
        self.reconcile_sessions();
    }

    pub fn rename(&mut self, id: u32, name: String) {
        let mut state = self.shared.lock();
        if let Some(c) = state.iter_mut().find(|c| c.id == id) {
            c.name = name;
        }
    }

    pub fn set_learning(&mut self, id: u32, learning: bool) {
        let mut state = self.shared.lock();
        if let Some(c) = state.iter_mut().find(|c| c.id == id) {
            c.learning = learning;
            c.learn_buffer.clear();
        }
    }

    /// Consume one learned event from the buffer and add it as an input.
    /// Returns the new input id if something was added.
    pub fn consume_learn(&mut self, id: u32) -> Option<u32> {
        let source = {
            let mut state = self.shared.lock();
            let c = state.iter_mut().find(|c| c.id == id)?;
            c.learn_buffer.pop_front()?
        };
        // Check for a duplicate source - don't add twice.
        {
            let state = self.shared.lock();
            let c = state.iter().find(|c| c.id == id)?;
            if c.inputs.iter().any(|i| i.source == source) {
                return None;
            }
        }
        self.add_input(id, source)
    }

    /// Add `source` to a controller as a learned input of its own and return
    /// the new input's id; the id of the one it already is when the controller
    /// has it. `None` for a controller that does not exist.
    pub fn add_input(&mut self, controller_id: u32, source: InputSource) -> Option<u32> {
        let mut state = self.shared.lock();
        let c = state.iter_mut().find(|c| c.id == controller_id)?;
        if let Some(i) = c.inputs.iter().find(|i| i.source == source) {
            return Some(i.id);
        }
        let new_id = self.next_input_id;
        self.next_input_id += 1;
        let name = source.label();
        c.inputs.push(LearnedInput { id: new_id, name, source, mode: InputBindingMode::Value, disable_feedback: false });
        c.resize_values();
        Some(new_id)
    }

    pub fn remove_input(&mut self, controller_id: u32, input_id: u32) {
        let mut state = self.shared.lock();
        if let Some(c) = state.iter_mut().find(|c| c.id == controller_id) {
            c.inputs.retain(|i| i.id != input_id);
            c.resize_values();
        }
    }

    pub fn rename_input(&mut self, controller_id: u32, input_id: u32, name: String) {
        let mut state = self.shared.lock();
        if let Some(c) = state.iter_mut().find(|c| c.id == controller_id)
            && let Some(i) = c.inputs.iter_mut().find(|i| i.id == input_id) {
                i.name = name;
            }
    }

    /// Arm per-row relearn: the next MIDI message that controller receives
    /// will replace the source of the input with `input_id`. Pass `None` to
    /// cancel.
    pub fn set_relearn(&mut self, controller_id: u32, input_id: Option<u32>) {
        let mut state = self.shared.lock();
        if let Some(c) = state.iter_mut().find(|c| c.id == controller_id) {
            c.relearn_input_id = input_id;
        }
    }

    /// Reset a factory-preset controller's inputs back to the code defaults.
    /// No-op for generic MIDI (their layout is learned, not factory).
    pub fn reset_factory_layout(&mut self, controller_id: u32) {
        let mut state = self.shared.lock();
        if let Some(c) = state.iter_mut().find(|c| c.id == controller_id) {
            let factory = match &c.kind {
                InputControllerKind::Bcf2000 { .. } => Some(bcf2000_preset1_inputs()),
                InputControllerKind::Push1 { .. } => Some(push1_preset_inputs()),
                InputControllerKind::LaunchpadS { .. } => Some(launchpad_preset_inputs()),
                InputControllerKind::X1 => Some(x1::x1_preset_inputs(self.next_input_id)),
                _ => None,
            };
            if let Some(inputs) = factory {
                let n = inputs.len();
                c.inputs = inputs;
                c.values = vec![0.0; n];
                c.out_values = vec![0.0; n];
                let max_id = c.inputs.iter().map(|i| i.id).max().unwrap_or(0);
                if max_id >= self.next_input_id {
                    self.next_input_id = max_id + 1;
                }
            }
        }
    }

    pub fn set_input_mode(&mut self, controller_id: u32, input_id: u32, mode: InputBindingMode) {
        let mut state = self.shared.lock();
        if let Some(c) = state.iter_mut().find(|c| c.id == controller_id)
            && let Some(i) = c.inputs.iter_mut().find(|i| i.id == input_id) {
                i.mode = mode;
            }
    }

    pub fn set_input_feedback_disabled(&mut self, controller_id: u32, input_id: u32, disabled: bool) {
        let mut state = self.shared.lock();
        if let Some(c) = state.iter_mut().find(|c| c.id == controller_id)
            && let Some(i) = c.inputs.iter_mut().find(|i| i.id == input_id) {
                i.disable_feedback = disabled;
            }
    }

    /// List currently available MIDI input ports on the system.
    pub fn available_midi_ports() -> Vec<String> {
        midi::available_ports()
    }

    /// List currently available MIDI output ports on the system.
    pub fn available_midi_output_ports() -> Vec<String> {
        midi::available_output_ports()
    }

    /// Called every frame. Only notices sessions that died on their own
    /// (an X1 whose worker exited after an unplug) and marks them `Waiting`;
    /// it never probes for hardware. Retrying absent devices every frame
    /// enumerated USB and MIDI ports at UI rate and spammed the log, so
    /// looking for hardware is left to `rescan`.
    pub fn reap_lost_sessions(&mut self) {
        let before = self.sessions.len();
        self.sessions.retain(|s| match s {
            Session::X1(x) => !x.is_finished(),
            Session::Midi(_) => true,
        });
        if self.sessions.len() == before {
            return;
        }
        let mut state = self.shared.lock();
        for c in state.iter_mut() {
            let active = self.sessions.iter().any(|s| s.controller_id() == c.id);
            if !active && c.status == ConnectionStatus::Connected {
                c.status = ConnectionStatus::Waiting;
            }
        }
    }

    /// Look for configured hardware again. Triggered by the user, not by a timer.
    pub fn rescan(&mut self) {
        self.reconcile_sessions();
    }

    /// Names of configured controllers whose hardware is not currently found.
    pub fn missing_controllers(&self) -> Vec<String> {
        let state = self.shared.lock();
        state
            .iter()
            .filter(|c| c.status == ConnectionStatus::Waiting)
            .map(|c| c.name.clone())
            .collect()
    }

    /// Rebuild sessions to match `shared` state + port availability.
    fn reconcile_sessions(&mut self) {
        let ports = midi::available_ports();
        let out_ports = midi::available_output_ports();

        // Snapshot of each controller's desired session target.
        // (controller_id, TargetKind)
        enum TargetKind {
            Midi { input: String, output: Option<String> },
            X1,
        }
        let controllers: Vec<(u32, TargetKind)> = {
            let state = self.shared.lock();
            state.iter()
                .filter_map(|c| match &c.kind {
                    InputControllerKind::Midi { hw_port_name }
                    | InputControllerKind::Bcf2000 { hw_input_port: hw_port_name, .. }
                    | InputControllerKind::Push1 { hw_input_port: hw_port_name, .. }
                    | InputControllerKind::LaunchpadS { hw_input_port: hw_port_name, .. } => {
                        if hw_port_name.is_empty() { return None; }
                        // Saved names carry ALSA addresses that differ between
                        // machines; use the port the device has now.
                        let input = midi::resolve_port(hw_port_name, &ports)
                            .unwrap_or_else(|| hw_port_name.clone());
                        let op = c.kind.output_port();
                        let op = (!op.is_empty())
                            .then(|| midi::resolve_port(op, &out_ports).unwrap_or_else(|| op.to_string()));
                        Some((c.id, TargetKind::Midi { input, output: op }))
                    }
                    InputControllerKind::X1 => Some((c.id, TargetKind::X1)),
                })
                .collect()
        };

        // Drop sessions that no longer match (controller gone, port changed,
        // device disappeared, kind swapped).
        self.sessions.retain(|s| {
            let desc = controllers.iter().find(|(id, _)| *id == s.controller_id());
            match (s, desc) {
                (Session::Midi(ms), Some((_, TargetKind::Midi { input, output }))) => {
                    input == &ms.port_name
                        && output == &ms.output_port_name
                        && ports.contains(&ms.port_name)
                        && ms.output_port_name.as_ref().map(|p| out_ports.contains(p)).unwrap_or(true)
                }
                (Session::X1(x), Some((_, TargetKind::X1))) => !x.is_finished(),
                _ => false,
            }
        });

        // Open sessions for controllers that need one.
        for (cid, target) in &controllers {
            let has_session = self.sessions.iter().any(|s| s.controller_id() == *cid);
            if has_session { continue; }
            match target {
                TargetKind::Midi { input, output } => {
                    if !ports.contains(input) {
                        let mut state = self.shared.lock();
                        if let Some(c) = state.iter_mut().find(|c| c.id == *cid) {
                            c.status = ConnectionStatus::Waiting;
                        }
                        continue;
                    }
                    match MidiSession::open(*cid, input.clone(), output.clone(), self.shared.clone()) {
                        Ok(session) => {
                            self.sessions.push(Session::Midi(session));
                            let mut state = self.shared.lock();
                            if let Some(c) = state.iter_mut().find(|c| c.id == *cid) {
                                c.status = ConnectionStatus::Connected;
                            }
                        }
                        Err(e) => eprintln!("Failed to open MIDI port '{}': {}", input, e),
                    }
                }
                TargetKind::X1 => {
                    match X1Session::open(*cid, self.shared.clone()) {
                        Ok(session) => {
                            self.x1_error = None;
                            self.sessions.push(Session::X1(session));
                            let mut state = self.shared.lock();
                            if let Some(c) = state.iter_mut().find(|c| c.id == *cid) {
                                c.status = ConnectionStatus::Connected;
                            }
                        }
                        Err(e) => {
                            // Usually just unplugged, so it stays Waiting; but
                            // a USB permission problem looks the same, so say
                            // why once per distinct reason.
                            if self.x1_error.as_deref() != Some(e.as_str()) {
                                eprintln!("X1 not opened: {e}");
                                self.x1_error = Some(e);
                            }
                            let mut state = self.shared.lock();
                            if let Some(c) = state.iter_mut().find(|c| c.id == *cid) {
                                c.status = ConnectionStatus::Waiting;
                            }
                        }
                    }
                }
            }
        }

        // Update status for controllers without an active session.
        let mut state = self.shared.lock();
        for c in state.iter_mut() {
            let active = self.sessions.iter().any(|s| s.controller_id() == c.id);
            if !active {
                // X1 has no port config — if no session is active it's
                // waiting for the USB device to reappear. For MIDI kinds
                // an empty port means the user hasn't picked one yet.
                c.status = match c.kind {
                    InputControllerKind::X1 => ConnectionStatus::Waiting,
                    _ => {
                        let ip = c.kind.input_port();
                        if ip.is_empty() {
                            ConnectionStatus::Disconnected
                        } else {
                            ConnectionStatus::Waiting
                        }
                    }
                };
            }
        }
    }
}
