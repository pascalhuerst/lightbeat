use crate::LightBeatApp;
use crate::engine;
use crate::widgets;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use crate::beat_clock::BeatListener;
use crate::engine::types::{NodeId, SharedState};
use crate::widgets::nodes::node::NodeWidget;
use crate::beat_clock::BeatPattern;
use crate::engine::types::{new_shared_state, EngineCommand, PortType, ProcessNode, SubgraphInnerCmd, MAX_LANES};
use crate::engine::nodes::display::color_display::ColorDisplayProcessNode;
use crate::engine::nodes::display::scope::ScopeProcessNode;
use crate::engine::nodes::display::led_display::LedDisplayProcessNode;
use crate::engine::nodes::display::value_display::ValueDisplayProcessNode;
use crate::engine::nodes::io::audio_input::AudioInputProcessNode;
use crate::engine::nodes::io::clock::ClockProcessNode;
use crate::engine::nodes::io::dmx_input::DmxInputProcessNode;
use crate::engine::nodes::io::input_controller::InputControllerProcessNode;
use crate::engine::nodes::io::midi_input::MidiInputProcessNode;
use crate::engine::nodes::io::midi_output::MidiOutputProcessNode;
use crate::engine::nodes::io::mqtt_input::MqttInputProcessNode;
use crate::engine::nodes::io::mqtt_output::MqttOutputProcessNode;
use crate::engine::nodes::io::push1::Push1ProcessNode;
use crate::engine::nodes::io::launchpad::LaunchpadProcessNode;
use crate::engine::nodes::io::x1::X1ProcessNode;
use crate::engine::nodes::io::internal_clock::InternalClockProcessNode;
use crate::engine::nodes::ui::button::ButtonProcessNode;
use crate::engine::nodes::ui::button_group::ButtonGroupProcessNode;
use crate::engine::nodes::ui::fader::FaderProcessNode;
use crate::engine::nodes::ui::fader_group::FaderGroupProcessNode;
use crate::engine::nodes::ui::peak_meter::PeakMeterProcessNode;
use crate::engine::nodes::ui::color_mixer::ColorMixerProcessNode;
use crate::engine::nodes::ui::xy_pad::XyPadProcessNode;
use crate::engine::nodes::ui::angle_dial::AngleDialProcessNode;
use crate::engine::nodes::math::bipolar::BipolarProcessNode;
use crate::engine::nodes::math::scale_offset::ScaleOffsetProcessNode;
use crate::engine::nodes::math::change_detect::ChangeDetectProcessNode;
use crate::engine::nodes::math::schmitt::SchmittTriggerProcessNode;
use crate::engine::nodes::math::toggle_bank::ToggleBankProcessNode;
use crate::engine::nodes::math::gain::GainProcessNode;
use crate::engine::nodes::math::phase_accumulator::PhaseAccumulatorProcessNode;
use crate::engine::nodes::math::port_hub::PortHubProcessNode;
use crate::engine::nodes::math::bus::{BusPickProcessNode, BusReshapeProcessNode};
use crate::engine::nodes::math::trigger_bank::TriggerBankProcessNode;
use crate::engine::nodes::math::flipflop::{FlipFlopProcessNode, JkFlipFlopProcessNode};
use crate::engine::nodes::math::color_modifier::ColorModifierProcessNode;
use crate::engine::nodes::math::color_components::{ColorToComponentsProcessNode, ComponentsToColorProcessNode};
use crate::engine::nodes::math::color_reshape::{ColorReshapeProcessNode, ReshapeKind};
use crate::engine::nodes::math::compare::{CompareOp, CompareProcessNode};
use crate::engine::nodes::math::constant::ConstantProcessNode;
use crate::engine::nodes::math::counter::CounterProcessNode;
use crate::engine::nodes::math::gradient_source::GradientSourceProcessNode;
use crate::engine::nodes::math::lookup::LookupProcessNode;
use crate::engine::nodes::math::logic_gate::{LogicOp, LogicGateProcessNode};
use crate::engine::nodes::math::math_op::{MathOp, MathProcessNode};
use crate::engine::nodes::math::multiplex::{DemultiplexerProcessNode, MultiplexerProcessNode};
use crate::engine::nodes::math::palette_select::PaletteSelectProcessNode;
use crate::engine::nodes::math::palette_to_gradient::PaletteToGradientProcessNode;
use crate::engine::nodes::meta::subgraph::SubgraphProcessNode;
use crate::engine::nodes::math::scaler::ScalerProcessNode;
use crate::engine::nodes::math::position_ops::{PositionMergeProcessNode, PositionSplitProcessNode};
use crate::engine::effects::bar::Bar;
use crate::engine::effects::fill::Fill;
use crate::engine::effects::node::EffectNode;
use crate::engine::effects::chase::Chase;
use crate::engine::effects::comet::Comet;
use crate::engine::effects::flash::Flash;
use crate::engine::effects::ripple::Ripple;
use crate::engine::effects::spark::SparkBurst;
use crate::engine::effects::stack::EffectStackProcessNode;
use crate::engine::effects::wave::Wave;
use crate::engine::nodes::transport::clock_divider::ClockDividerProcessNode;
use crate::engine::nodes::transport::clock_gen::ClockGenProcessNode;
use crate::engine::nodes::transport::delay::TriggerDelayProcessNode;
use crate::engine::nodes::transport::envelope::EnvelopeProcessNode;
use crate::engine::nodes::transport::hold::TriggerHoldProcessNode;
use crate::engine::nodes::transport::latch::LatchProcessNode;
use crate::engine::nodes::display::meter::{MeterKind, MeterProcessNode};
use crate::engine::nodes::math::formula::FormulaProcessNode;
use crate::engine::nodes::math::random::RandomProcessNode;
use crate::engine::nodes::transport::sample_hold::SampleHoldProcessNode;
use crate::engine::nodes::transport::smoothing::SmoothingProcessNode;
use crate::engine::nodes::transport::time_to_phase::TimeToPhaseProcessNode;
use crate::engine::nodes::transport::transition::TransitionProcessNode;
use crate::engine::nodes::transport::lfo::LfoProcessNode;
use crate::engine::nodes::transport::phase_scaler::PhaseScalerProcessNode;
use crate::engine::nodes::transport::step_sequencer::StepSequencerProcessNode;
use crate::widgets::nodes::display::color_display::ColorDisplayWidget;
use crate::widgets::nodes::display::scope::ScopeWidget;
use crate::widgets::nodes::display::led_display::LedDisplayWidget;
use crate::widgets::nodes::display::value_display::ValueDisplayWidget;
use crate::widgets::nodes::io::audio_input::AudioInputWidget;
use crate::widgets::nodes::io::clock::ClockWidget;
use crate::widgets::nodes::io::dmx_input::DmxInputWidget;
use crate::widgets::nodes::io::input_controller::InputControllerWidget;
use crate::widgets::nodes::io::midi_input::MidiInputWidget;
use crate::widgets::nodes::io::midi_output::MidiOutputWidget;
use crate::widgets::nodes::io::mqtt_input::MqttInputWidget;
use crate::widgets::nodes::io::mqtt_output::MqttOutputWidget;
use crate::widgets::nodes::io::push1::Push1Widget;
use crate::widgets::nodes::io::launchpad::LaunchpadWidget;
use crate::widgets::nodes::io::x1::X1Widget;
use crate::widgets::nodes::io::internal_clock::InternalClockWidget;
use crate::widgets::nodes::ui::button::ButtonWidget;
use crate::widgets::nodes::ui::button_group::ButtonGroupWidget;
use crate::widgets::nodes::ui::fader::FaderWidget;
use crate::widgets::nodes::ui::fader_group::FaderGroupWidget;
use crate::widgets::nodes::ui::peak_meter::PeakMeterWidget;
use crate::widgets::nodes::ui::color_mixer::ColorMixerWidget;
use crate::widgets::nodes::ui::xy_pad::XyPadWidget;
use crate::widgets::nodes::ui::angle_dial::AngleDialWidget;
use crate::widgets::nodes::math::bipolar::BipolarWidget;
use crate::widgets::nodes::math::scale_offset::ScaleOffsetWidget;
use crate::widgets::nodes::math::change_detect::ChangeDetectWidget;
use crate::widgets::nodes::math::schmitt::SchmittTriggerWidget;
use crate::widgets::nodes::math::toggle_bank::ToggleBankWidget;
use crate::widgets::nodes::math::gain::GainWidget;
use crate::widgets::nodes::math::phase_accumulator::PhaseAccumulatorWidget;
use crate::widgets::nodes::math::port_hub::PortHubWidget;
use crate::widgets::nodes::math::bus::BusWidget;
use crate::widgets::nodes::math::trigger_bank::TriggerBankWidget;
use crate::widgets::nodes::math::flipflop::{FlipFlopKind, FlipFlopWidget};
use crate::widgets::nodes::math::color_modifier::ColorModifierWidget;
use crate::widgets::nodes::math::color_components::{ColorToComponentsWidget, ComponentsToColorWidget};
use crate::widgets::nodes::math::color_reshape::ColorReshapeWidget;
use crate::widgets::nodes::math::compare::CompareWidget;
use crate::widgets::nodes::math::constant::ConstantWidget;
use crate::widgets::nodes::math::counter::CounterWidget;
use crate::widgets::nodes::math::gradient_source::GradientSourceWidget;
use crate::widgets::nodes::math::lookup::LookupWidget;
use crate::widgets::nodes::math::logic_gate::LogicGateWidget;
use crate::widgets::nodes::math::math_op::MathWidget;
use crate::widgets::nodes::math::multiplex::{DemultiplexerWidget, MultiplexerWidget};
use crate::widgets::nodes::math::palette_select::PaletteSelectWidget;
use crate::widgets::nodes::math::palette_to_gradient::PaletteToGradientWidget;
use crate::widgets::nodes::meta::subgraph::SubgraphWidget;
use crate::widgets::nodes::math::scaler::ScalerWidget;
use crate::widgets::nodes::math::position_ops::{PositionMergeWidget, PositionSplitWidget};
use crate::widgets::nodes::output::effect_stack::EffectStackWidget;
use crate::widgets::nodes::output::output_node::OutputWidget;
use crate::engine::effects::output::OutputProcessNode;
use crate::widgets::nodes::transport::clock_divider::ClockDividerWidget;
use crate::widgets::nodes::transport::clock_gen::ClockGenWidget;
use crate::widgets::nodes::transport::delay::TriggerDelayWidget;
use crate::widgets::nodes::transport::envelope::EnvelopeWidget;
use crate::widgets::nodes::transport::hold::TriggerHoldWidget;
use crate::widgets::nodes::transport::latch::LatchWidget;
use crate::widgets::nodes::display::meter::MeterWidget;
use crate::widgets::nodes::math::formula::FormulaWidget;
use crate::widgets::nodes::math::random::RandomWidget;
use crate::widgets::nodes::transport::sample_hold::SampleHoldWidget;
use crate::widgets::nodes::transport::smoothing::SmoothingWidget;
use crate::widgets::nodes::transport::time_to_phase::TimeToPhaseWidget;
use crate::widgets::nodes::transport::transition::TransitionWidget;
use crate::widgets::nodes::transport::lfo::LfoWidget;
use crate::widgets::nodes::transport::phase_scaler::PhaseScalerWidget;
use crate::widgets::nodes::transport::step_sequencer::StepSequencerWidget;

/// What the constructors of a node's two halves may need from the app: the
/// hubs and registries the nodes share. Every field is a handle, so cloning
/// the context is cheap.
#[derive(Clone)]
pub(crate) struct NodeContext {
    pub snapshot: Arc<parking_lot::Mutex<crate::beat_clock::LinkSnapshot>>,
    pub input_controllers: crate::input_controller::SharedControllers,
    pub audio_inputs: crate::audio::manager::SharedAudioInputs,
    pub dmx_inputs: crate::dmx_input::DmxInputHub,
    pub mqtt: crate::mqtt::MqttHub,
    pub midi_hub: crate::midi_io::MidiHub,
    pub midi_learned: widgets::nodes::io::midi_common::SharedLearned,
    pub gradient_library: widgets::nodes::math::gradient_source::SharedGradientLibrary,
    pub palette_ctx: widgets::nodes::math::palette_select::SharedPaletteContext,
    pub group_ctx: widgets::group_context::SharedGroupContext,
    pub stack_names: widgets::nodes::output::effect::SharedStackNames,
    pub portals: engine::nodes::meta::portal::SharedPortalRegistry,
    pub effect_hub: engine::effects::EffectHub,
    /// What guests stream in, for Remote Layer.
    pub layers: Arc<crate::net::layer::hub::LayerHub>,
    pub object_store: crate::dmx_io::SharedObjectStore,
    /// Beat subscriptions an engine constructor asked for. The beat clock is
    /// not a handle that can be cloned, so the app registers them afterwards.
    wanted_beats: Rc<RefCell<Vec<(BeatPattern, Arc<parking_lot::Mutex<dyn BeatListener>>)>>>,
}

impl NodeContext {
    pub fn subscribe_beat(&self, pattern: BeatPattern, listener: Arc<parking_lot::Mutex<dyn BeatListener>>) {
        self.wanted_beats.borrow_mut().push((pattern, listener));
    }

    fn take_wanted_beats(&self) -> Vec<(BeatPattern, Arc<parking_lot::Mutex<dyn BeatListener>>)> {
        std::mem::take(&mut *self.wanted_beats.borrow_mut())
    }
}

/// One node type: where it sits in the menus, how many channels its shared
/// state is sized for, and how to make its two halves. A node cannot be
/// registered on one side only, and both halves are found by the same name.
pub(crate) struct NodeDescriptor {
    pub category: &'static str,
    pub name: &'static str,
    /// Channels of the shared state (inputs, outputs): the worst case the
    /// node can grow to, not what it starts with.
    pub channels: (usize, usize),
    pub widget: Box<dyn Fn(NodeId, SharedState, &NodeContext) -> Box<dyn NodeWidget>>,
    pub engine: Box<dyn Fn(NodeId, &NodeContext) -> Box<dyn ProcessNode>>,
}

fn node(
    category: &'static str,
    name: &'static str,
    channels: (usize, usize),
    widget: impl Fn(NodeId, SharedState, &NodeContext) -> Box<dyn NodeWidget> + 'static,
    engine: impl Fn(NodeId, &NodeContext) -> Box<dyn ProcessNode> + 'static,
) -> NodeDescriptor {
    NodeDescriptor { category, name, channels, widget: Box::new(widget), engine: Box::new(engine) }
}

/// The groups of the Add Nodes panel, the canvas menus and quick add (which
/// addresses a node as `<group lowercased>/<name>`), in panel order.
pub(crate) const CATEGORIES: [&str; 14] = [
    "Input", "Output", "Clock", "Signal", "Trigger", "Math", "Compare", "Logic",
    "Color", "Position", "Route", "Portal", "Display", "Effect",
];

/// Every node type, grouped in the order of `CATEGORIES`.
/// What each node type declares as running state, collected once.
/// A node that arrives with promoted params or mappings (paste, move into or
/// out of a subgraph) has a fresh engine half that has not been told about
/// them yet.
pub(crate) fn resend_lists(s: &mut crate::engine::types::NodeSharedState) {
    if !s.promoted.is_empty() {
        s.pending_promoted = Some(s.promoted.clone());
    }
    if !s.mappings.is_empty() {
        s.push_mappings();
    }
}

pub(crate) fn running_state_keys(ctx: &NodeContext) -> std::collections::HashMap<String, &'static [&'static str]> {
    node_table()
        .iter()
        .filter_map(|d| {
            let keys = (d.engine)(NodeId(0), ctx).running_state_keys();
            (!keys.is_empty()).then(|| (d.name.to_string(), keys))
        })
        .collect()
}

/// The node types that cannot be run at the full `MAX_LANES` and what they
/// can: the one place the UI learns `ProcessNode::max_lanes` from.
pub(crate) fn lane_limits(ctx: &NodeContext) -> std::collections::HashMap<String, usize> {
    node_table()
        .iter()
        .filter_map(|d| {
            let lanes = (d.engine)(NodeId(0), ctx).max_lanes();
            (lanes < MAX_LANES).then(|| (d.name.to_string(), lanes))
        })
        .collect()
}

pub(crate) fn node_table() -> Vec<NodeDescriptor> {
    let mut table = Vec::new();
    table.push(node(
        "Clock", "Link Clock", (0, 5),
        |id, s, _| Box::new(ClockWidget::new(id, s)),
        |id, ctx| {
            let node = ClockProcessNode::new(id, Arc::clone(&ctx.snapshot));
            ctx.subscribe_beat(BeatPattern::every(1), node.beat_state.clone());
            Box::new(node)
        },
    ));
    // 4 inputs (play/stop, bpm, set bpm, reset) and 3 outputs.
    table.push(node(
        "Clock", "Internal Clock", (4, 3),
        |id, s, _| Box::new(InternalClockWidget::new(id, s)),
        |id, _| Box::new(InternalClockProcessNode::new(id)),
    ));
    // Generous channel budget on both sides — the engine resizes its
    // active port list as the bound controller's layout changes. 192
    // covers generic MIDI and BCF2000 with headroom; Push 1 uses its
    // own dedicated node.
    table.push(node(
        "Input", "Input Controller", (192, 192),
        |id, s, ctx| Box::new(InputControllerWidget::new(id, s, ctx.input_controllers.clone())),
        |id, ctx| Box::new(InputControllerProcessNode::new(id, ctx.input_controllers.clone())),
    ));
    // The status port and up to 64 entries of at most three channels.
    table.push(node(
        "Input", "DMX Input", (0, 200),
        |id, s, ctx| Box::new(DmxInputWidget::new(id, s, ctx.dmx_inputs.clone())),
        |id, ctx| Box::new(DmxInputProcessNode::new(id, ctx.dmx_inputs.clone())),
    ));
    // The status port and up to 32 controls.
    table.push(node(
        "Input", "MIDI Input", (0, 33),
        |id, s, ctx| Box::new(MidiInputWidget::new(id, s, ctx.midi_hub.clone(), ctx.midi_learned.clone())),
        |id, ctx| Box::new(MidiInputProcessNode::new(id, ctx.midi_hub.clone())),
    ));
    table.push(node(
        "Output", "MIDI Output", (32, 1),
        |id, s, ctx| Box::new(MidiOutputWidget::new(id, s, ctx.midi_hub.clone(), ctx.midi_learned.clone())),
        |id, ctx| Box::new(MidiOutputProcessNode::new(id, ctx.midi_hub.clone())),
    ));
    // The status port and up to 32 topics.
    table.push(node(
        "Input", "MQTT Input", (0, 33),
        |id, s, ctx| Box::new(MqttInputWidget::new(id, s, ctx.mqtt.clone())),
        |id, ctx| Box::new(MqttInputProcessNode::new(id, ctx.mqtt.clone())),
    ));
    table.push(node(
        "Output", "MQTT Output", (32, 1),
        |id, s, ctx| Box::new(MqttOutputWidget::new(id, s, ctx.mqtt.clone())),
        |id, ctx| Box::new(MqttOutputProcessNode::new(id, ctx.mqtt.clone())),
    ));
    // 26 outputs (incl. "connected"), 21 inputs (see push1.rs). 32/32 gives headroom.
    table.push(node(
        "Input", "Push 1", (32, 32),
        |id, s, ctx| Box::new(Push1Widget::new(id, s, ctx.input_controllers.clone())),
        |id, ctx| Box::new(Push1ProcessNode::new(id, ctx.input_controllers.clone())),
    ));
    // 34 button outputs + 4 encoder outputs + 8 pot outputs + "any change" +
    // "connected" = 48 outputs. 34 LED feedback inputs. 56/56 leaves headroom.
    table.push(node(
        "Input", "X1", (56, 56),
        |id, s, ctx| Box::new(X1Widget::new(id, s, ctx.input_controllers.clone())),
        |id, ctx| Box::new(X1ProcessNode::new(id, ctx.input_controllers.clone())),
    ));
    // 146 output channels = "connected" + the 64 lane pad bus + 64 pads + 8 side
    // + 8 top + "any change".
    // 80 LED feedback inputs, each `Color` (3 channels) = 240
    // channels. 256 gives a bit of headroom.
    table.push(node(
        "Input", "Launchpad S", (240 + 64 * 3, 146 + 64),
        |id, s, ctx| Box::new(LaunchpadWidget::new(id, s, ctx.input_controllers.clone())),
        |id, ctx| Box::new(LaunchpadProcessNode::new(id, ctx.input_controllers.clone())),
    ));
    table.push(node(
        "Input", "Audio Input", (0, 32),
        |id, s, ctx| Box::new(AudioInputWidget::new(id, s, ctx.audio_inputs.clone())),
        |id, ctx| Box::new(AudioInputProcessNode::new(id, ctx.audio_inputs.clone())),
    ));
    // 1 optional input (Logic), 1 output.
    table.push(node(
        "Input", "Button", (1, 1),
        |id, s, _| Box::new(ButtonWidget::new(id, s)),
        |id, _| Box::new(ButtonProcessNode::new(id)),
    ));
    // 1 optional input (when "Enable input" is checked), 1 output.
    table.push(node(
        "Input", "Fader", (1, 1),
        |id, s, _| Box::new(FaderWidget::new(id, s)),
        |id, _| Box::new(FaderProcessNode::new(id)),
    ));
    table.push(node(
        "Input", "Button Group", (256, 320),
        |id, s, _| Box::new(ButtonGroupWidget::new(id, s)),
        |id, _| Box::new(ButtonGroupProcessNode::new(id)),
    ));
    table.push(node(
        "Input", "Fader Group", (256, 320),
        |id, s, _| Box::new(FaderGroupWidget::new(id, s)),
        |id, _| Box::new(FaderGroupProcessNode::new(id)),
    ));
    // No inputs; one Position output (x, y in 0..1).
    table.push(node(
        "Input", "XY Pad", (0, 2),
        |id, s, _| Box::new(XyPadWidget::new(id, s)),
        |id, _| Box::new(XyPadProcessNode::new(id)),
    ));
    // No inputs; the angle in degrees and as a phase.
    table.push(node(
        "Input", "Angle Dial", (0, 2),
        |id, s, _| Box::new(AngleDialWidget::new(id, s)),
        |id, _| Box::new(AngleDialProcessNode::new(id)),
    ));
    table.push(node(
        "Input", "Color Picker", (0, 43),
        |id, s, _| Box::new(ColorMixerWidget::new(id, s)),
        |id, _| Box::new(ColorMixerProcessNode::new(id)),
    ));
    table.push(node(
        "Display", "Peak Level Meter", (2, 0),
        |id, s, _| Box::new(PeakMeterWidget::new(id, s)),
        |id, _| Box::new(PeakMeterProcessNode::new(id)),
    ));
    table.push(node(
        "Clock", "Phase Scaler", (4, 16),
        |id, s, _| Box::new(PhaseScalerWidget::new(id, s)),
        |id, _| Box::new(PhaseScalerProcessNode::new(id)),
    ));
    table.push(node(
        "Signal", "LFO", (1, 2),
        |id, s, _| Box::new(LfoWidget::new(id, s)),
        |id, _| Box::new(LfoProcessNode::new(id)),
    ));
    table.push(node(
        "Signal", "Step Sequencer", (2 + 64, 3 + 64 * 3),
        |id, s, _| Box::new(StepSequencerWidget::new(id, s)),
        |id, _| Box::new(StepSequencerProcessNode::new(id)),
    ));
    table.push(node(
        "Signal", "Envelope", (2, 2),
        |id, s, _| Box::new(EnvelopeWidget::new(id, s)),
        |id, _| Box::new(EnvelopeProcessNode::new(id)),
    ));
    table.push(node(
        "Trigger", "Trigger Delay", (2, 1),
        |id, s, _| Box::new(TriggerDelayWidget::new(id, s)),
        |id, _| Box::new(TriggerDelayProcessNode::new(id)),
    ));
    table.push(node(
        "Trigger", "Trigger Hold", (2, 1),
        |id, s, _| Box::new(TriggerHoldWidget::new(id, s)),
        |id, _| Box::new(TriggerHoldProcessNode::new(id)),
    ));
    table.push(node(
        "Math", "Formula", (1, 1),
        |id, s, ctx| Box::new(FormulaWidget::new(id, s, ctx.audio_inputs.clone())),
        |id, ctx| Box::new(FormulaProcessNode::with_audio(id, ctx.audio_inputs.clone())),
    ));
    table.push(node(
        "Signal", "Random", (1, 1),
        |id, s, _| Box::new(RandomWidget::new(id, s)),
        |id, _| Box::new(RandomProcessNode::new(id)),
    ));
    table.push(node(
        "Signal", "Sample & Hold", (41, 40),
        |id, s, _| Box::new(SampleHoldWidget::new(id, s)),
        |id, _| Box::new(SampleHoldProcessNode::new(id)),
    ));
    table.push(node(
        "Signal", "Smoothing", (40, 40),
        |id, s, _| Box::new(SmoothingWidget::new(id, s)),
        |id, _| Box::new(SmoothingProcessNode::new(id)),
    ));
    table.push(node(
        "Trigger", "Tick Delay", (40, 40),
        |id, s, _| Box::new(LatchWidget::new(id, s)),
        |id, _| Box::new(LatchProcessNode::new(id)),
    ));
    table.push(node(
        "Clock", "Clock Divider", (1, 16),
        |id, s, _| Box::new(ClockDividerWidget::new(id, s)),
        |id, _| Box::new(ClockDividerProcessNode::new(id)),
    ));
    table.push(node(
        "Clock", "Clock Gen", (1, 1),
        |id, s, _| Box::new(ClockGenWidget::new(id, s)),
        |id, _| Box::new(ClockGenProcessNode::new(id)),
    ));
    table.push(node(
        "Clock", "Time to Phase", (1, 2),
        |id, s, _| Box::new(TimeToPhaseWidget::new(id, s)),
        |id, _| Box::new(TimeToPhaseProcessNode::new(id)),
    ));
    // trigger(1) + phase(1) + palette(12) = 14 input channels, 12 output channels max
    table.push(node(
        "Signal", "Transition", (42, 40),
        |id, s, _| Box::new(TransitionWidget::new(id, s)),
        |id, _| Box::new(TransitionProcessNode::new(id)),
    ));
    table.push(node(
        "Math", "Add", (16, 1),
        |id, s, _| Box::new(MathWidget::new(id, MathOp::Add, s)),
        |id, _| Box::new(MathProcessNode::new(id, MathOp::Add)),
    ));
    table.push(node(
        "Math", "Sub", (16, 1),
        |id, s, _| Box::new(MathWidget::new(id, MathOp::Sub, s)),
        |id, _| Box::new(MathProcessNode::new(id, MathOp::Sub)),
    ));
    table.push(node(
        "Math", "Mul", (16, 1),
        |id, s, _| Box::new(MathWidget::new(id, MathOp::Mul, s)),
        |id, _| Box::new(MathProcessNode::new(id, MathOp::Mul)),
    ));
    table.push(node(
        "Math", "Div", (16, 1),
        |id, s, _| Box::new(MathWidget::new(id, MathOp::Div, s)),
        |id, _| Box::new(MathProcessNode::new(id, MathOp::Div)),
    ));
    table.push(node(
        "Color", "Components to Color", (4, 4),
        |id, s, _| Box::new(ComponentsToColorWidget::new(id, s)),
        |id, _| Box::new(ComponentsToColorProcessNode::new(id)),
    ));
    table.push(node(
        "Color", "Color to Components", (4, 4),
        |id, s, _| Box::new(ColorToComponentsWidget::new(id, s)),
        |id, _| Box::new(ColorToComponentsProcessNode::new(id)),
    ));
    for kind in ReshapeKind::ALL {
        table.push(node(
            "Color", kind.type_name(), (48, 48),
            // Room for a full gradient (40 channels) on either side.
            move |id, s, _| Box::new(ColorReshapeWidget::new(id, s, kind)),
            move |id, _| Box::new(ColorReshapeProcessNode::new(id, kind)),
        ));
    }
    // Outputs: 1 (rows) + worst case 8 columns × Gradient (40 ch) = 321.
    table.push(node(
        "Route", "Lookup Table", (1, 321),
        |id, s, ctx| Box::new(LookupWidget::new(id, s, ctx.gradient_library.clone())),
        |id, _| Box::new(LookupProcessNode::new(id)),
    ));
    table.push(node(
        "Signal", "Const Value", (0, 1),
        |id, s, _| Box::new(ConstantWidget::new(id, PortType::Untyped, s)),
        |id, _| Box::new(ConstantProcessNode::new(id, PortType::Untyped, 0.0)),
    ));
    table.push(node(
        "Signal", "Const Logic", (0, 1),
        |id, s, _| Box::new(ConstantWidget::new(id, PortType::Logic, s)),
        |id, _| Box::new(ConstantProcessNode::new(id, PortType::Logic, 0.0)),
    ));
    table.push(node(
        "Signal", "Const Phase", (0, 1),
        |id, s, _| Box::new(ConstantWidget::new(id, PortType::Phase, s)),
        |id, _| Box::new(ConstantProcessNode::new(id, PortType::Phase, 0.0)),
    ));
    // Inputs: trigger, reset, max (3 channels). Outputs: count, wrap (2).
    table.push(node(
        "Trigger", "Counter", (3, 2),
        |id, s, _| Box::new(CounterWidget::new(id, s)),
        |id, _| Box::new(CounterProcessNode::new(id)),
    ));
    table.push(node(
        "Trigger", "Change Detect", (2, 2),
        |id, s, _| Box::new(ChangeDetectWidget::new(id, s)),
        |id, _| Box::new(ChangeDetectProcessNode::new(id)),
    ));
    table.push(node(
        "Trigger", "Schmitt Trigger", (1, 1),
        |id, s, _| Box::new(SchmittTriggerWidget::new(id, s)),
        |id, _| Box::new(SchmittTriggerProcessNode::new(id)),
    ));
    // Up to 16 channels, each Logic in and out.
    table.push(node(
        "Trigger", "Toggle Bank", (16, 32),
        |id, s, _| Box::new(ToggleBankWidget::new(id, s)),
        |id, _| Box::new(ToggleBankProcessNode::new(id)),
    ));
    // Up to 16 channels, each Untyped in and Logic out.
    table.push(node(
        "Trigger", "Trigger Bank", (16, 32),
        |id, s, _| Box::new(TriggerBankWidget::new(id, s)),
        |id, _| Box::new(TriggerBankProcessNode::new(id)),
    ));
    table.push(node(
        "Math", "Gain", (1, 1),
        |id, s, _| Box::new(GainWidget::new(id, s)),
        |id, _| Box::new(GainProcessNode::new(id)),
    ));
    table.push(node(
        "Clock", "Phase Accumulator", (2, 1),
        |id, s, _| Box::new(PhaseAccumulatorWidget::new(id, s)),
        |id, _| Box::new(PhaseAccumulatorProcessNode::new(id)),
    ));
    // Max channels = MUX_MAX_SLOTS (16) × max channels per type
    // (Gradient = 40) = 640. Round up to 1024 for headroom.
    table.push(node(
        "Route", "Port Hub", (1024, 1024),
        |id, s, _| Box::new(PortHubWidget::new(id, s)),
        |id, _| Box::new(PortHubProcessNode::new(id)),
    ));
    // A bus of up to MAX_LANES lanes of the widest type (Gradient, 40 channels).
    table.push(node(
        "Route", "Bus Merge", (MAX_LANES * 40, MAX_LANES * 40),
        |id, s, _| Box::new(BusWidget::merge(id, s)),
        |id, _| Box::new(BusReshapeProcessNode::merge(id)),
    ));
    table.push(node(
        "Route", "Bus Split", (MAX_LANES * 40, MAX_LANES * 40),
        |id, s, _| Box::new(BusWidget::split(id, s)),
        |id, _| Box::new(BusReshapeProcessNode::split(id)),
    ));
    table.push(node(
        "Route", "Bus Pick", (MAX_LANES * 40, 40),
        |id, s, _| Box::new(BusWidget::pick(id, s)),
        |id, _| Box::new(BusPickProcessNode::new(id)),
    ));
    table.push(node(
        "Compare", ">=", (2, 1),
        |id, s, _| Box::new(CompareWidget::new(id, CompareOp::Gte, s)),
        |id, _| Box::new(CompareProcessNode::new(id, CompareOp::Gte)),
    ));
    table.push(node(
        "Compare", "<=", (2, 1),
        |id, s, _| Box::new(CompareWidget::new(id, CompareOp::Lte, s)),
        |id, _| Box::new(CompareProcessNode::new(id, CompareOp::Lte)),
    ));
    table.push(node(
        "Compare", "==", (2, 1),
        |id, s, _| Box::new(CompareWidget::new(id, CompareOp::Eq, s)),
        |id, _| Box::new(CompareProcessNode::new(id, CompareOp::Eq)),
    ));
    table.push(node(
        "Compare", "!=", (2, 1),
        |id, s, _| Box::new(CompareWidget::new(id, CompareOp::Neq, s)),
        |id, _| Box::new(CompareProcessNode::new(id, CompareOp::Neq)),
    ));
    table.push(node(
        "Logic", "AND", (16, 1),
        |id, s, _| Box::new(LogicGateWidget::new(id, LogicOp::And, s)),
        |id, _| Box::new(LogicGateProcessNode::new(id, LogicOp::And)),
    ));
    table.push(node(
        "Logic", "OR", (16, 1),
        |id, s, _| Box::new(LogicGateWidget::new(id, LogicOp::Or, s)),
        |id, _| Box::new(LogicGateProcessNode::new(id, LogicOp::Or)),
    ));
    table.push(node(
        "Logic", "XOR", (16, 1),
        |id, s, _| Box::new(LogicGateWidget::new(id, LogicOp::Xor, s)),
        |id, _| Box::new(LogicGateProcessNode::new(id, LogicOp::Xor)),
    ));
    table.push(node(
        "Logic", "NOT", (1, 1),
        |id, s, _| Box::new(LogicGateWidget::new(id, LogicOp::Not, s)),
        |id, _| Box::new(LogicGateProcessNode::new(id, LogicOp::Not)),
    ));
    table.push(node(
        "Logic", "SR Flip-Flop", (2, 2),
        |id, s, _| Box::new(FlipFlopWidget::new(id, s, FlipFlopKind::Sr)),
        |id, _| Box::new(FlipFlopProcessNode::new(id)),
    ));
    table.push(node(
        "Logic", "JK Flip-Flop", (3, 2),
        |id, s, _| Box::new(FlipFlopWidget::new(id, s, FlipFlopKind::Jk)),
        |id, _| Box::new(JkFlipFlopProcessNode::new(id)),
    ));
    table.push(node(
        "Position", "Pan Tilt to Position", (2, 2),
        |id, s, _| Box::new(PositionMergeWidget::new(id, s)),
        |id, _| Box::new(PositionMergeProcessNode::new(id)),
    ));
    table.push(node(
        "Position", "Position to Pan Tilt", (2, 2),
        |id, s, _| Box::new(PositionSplitWidget::new(id, s)),
        |id, _| Box::new(PositionSplitProcessNode::new(id)),
    ));
    table.push(node(
        "Display", "Scope", (8, 0),
        |id, s, _| Box::new(ScopeWidget::new(id, s)),
        |id, _| Box::new(ScopeProcessNode::new(id)),
    ));
    // Sized for the largest mode (Gradient = 40 channels).
    table.push(node(
        "Display", "Color Display", (40, 0),
        |id, s, _| Box::new(ColorDisplayWidget::new(id, s)),
        |id, _| Box::new(ColorDisplayProcessNode::new(id)),
    ));
    table.push(node(
        "Display", "Value Display", (1, 0),
        |id, s, _| Box::new(ValueDisplayWidget::new(id, s)),
        |id, _| Box::new(ValueDisplayProcessNode::new(id)),
    ));
    for kind in MeterKind::ALL {
        table.push(node(
            "Display", kind.type_name(), (1, 0),
            move |id, s, _| Box::new(MeterWidget::new(id, s, kind)),
            move |id, _| Box::new(MeterProcessNode::new(id, kind)),
        ));
    }
    table.push(node(
        "Display", "LED Display", (1, 0),
        |id, s, _| Box::new(LedDisplayWidget::new(id, s)),
        |id, _| Box::new(LedDisplayProcessNode::new(id)),
    ));
    // Inputs: in, min, max (3). Output: out (1).
    table.push(node(
        "Math", "Range to Unit", (3, 1),
        |id, s, _| Box::new(ScalerWidget::new(id, s)),
        |id, _| Box::new(ScalerProcessNode::new(id)),
    ));
    // Inputs: in, scale, offset (3). Output: out (1).
    table.push(node(
        "Math", "Scale Offset", (3, 1),
        |id, s, _| Box::new(ScaleOffsetWidget::new(id, s)),
        |id, _| Box::new(ScaleOffsetProcessNode::new(id)),
    ));
    // Inputs: in, range, center (3). Output: out (1).
    table.push(node(
        "Math", "Bipolar", (3, 1),
        |id, s, _| Box::new(BipolarWidget::new(id, s)),
        |id, _| Box::new(BipolarProcessNode::new(id)),
    ));
    // 1 select + MUX_MAX_SLOTS * 40 inputs, 40 outputs.
    table.push(node(
        "Route", "Multiplexer", (1 + engine::nodes::math::multiplex::MUX_MAX_SLOTS * 40, 40),
        |id, s, _| Box::new(MultiplexerWidget::new(id, s)),
        |id, _| Box::new(MultiplexerProcessNode::new(id)),
    ));
    // 1 select + 40 in, MUX_MAX_SLOTS * 40 outputs.
    table.push(node(
        "Route", "Demultiplexer", (1 + 40, engine::nodes::math::multiplex::MUX_MAX_SLOTS * 40),
        |id, s, _| Box::new(DemultiplexerWidget::new(id, s)),
        |id, _| Box::new(DemultiplexerProcessNode::new(id)),
    ));
    // 2 inputs, Palette output = 12 channels
    table.push(node(
        "Color", "Palette Select", (2, 12),
        |id, s, ctx| Box::new(PaletteSelectWidget::new(id, s, ctx.palette_ctx.clone())),
        |id, _| Box::new(PaletteSelectProcessNode::new(id)),
    ));
    // No inputs, Gradient output = 40 channels (8 stops × 5 floats).
    table.push(node(
        "Color", "Gradient Source", (0, 40),
        |id, s, ctx| Box::new(GradientSourceWidget::new(id, s, ctx.gradient_library.clone())),
        |id, _| Box::new(GradientSourceProcessNode::new(id)),
    ));
    // Sized for the largest mode (Gradient = 40 ch main + 1 amount), same out.
    table.push(node(
        "Color", "Color Modifier", (40 + 1, 40),
        |id, s, _| Box::new(ColorModifierWidget::new(id, s)),
        |id, _| Box::new(ColorModifierProcessNode::new(id)),
    ));
    // Inputs: 12-ch palette + 4 position channels = 16. Output: 40-ch Gradient.
    table.push(node(
        "Color", "Palette to Gradient", (16, 40),
        |id, s, _| Box::new(PaletteToGradientWidget::new(id, s)),
        |id, _| Box::new(PaletteToGradientProcessNode::new(id)),
    ));
    // Start with generous shared state; will resize as ports are added.
    table.push(node(
        "Route", "Subgraph", (MAX_LANES * 40, MAX_LANES * 40),
        |id, s, _| Box::new(SubgraphWidget::new(id, s)),
        |id, _| Box::new(SubgraphProcessNode::new(id)),
    ));
    table.push(node(
        "Portal", "Portal Send", (MAX_LANES * 40, 0),
        |id, s, _| Box::new(widgets::nodes::meta::portal::PortalSendWidget::new(id, s)),
        |id, ctx| Box::new(engine::nodes::meta::portal::PortalSendProcessNode::new(id, ctx.portals.clone())),
    ));
    table.push(node(
        "Portal", "Portal Receive", (0, MAX_LANES * 40),
        |id, s, ctx| Box::new(widgets::nodes::meta::portal::PortalReceiveWidget::new(id, s, ctx.portals.clone())),
        |id, ctx| Box::new(engine::nodes::meta::portal::PortalReceiveProcessNode::new(id, ctx.portals.clone())),
    ));
    table.push(node(
        "Effect", "Effect Stack", (3, 0),
        |id, s, ctx| Box::new(EffectStackWidget::new(id, s, ctx.stack_names.clone())),
        |id, ctx| Box::new(EffectStackProcessNode::new(id, ctx.effect_hub.clone())),
    ));
    table.push(node(
        "Output", "Output", (1, 0),
        |id, s, ctx| Box::new(OutputWidget::new(id, s, ctx.group_ctx.clone(), ctx.stack_names.clone())),
        |id, ctx| Box::new(OutputProcessNode::new(id, ctx.effect_hub.clone(), ctx.object_store.clone())),
    ));
    table.push(node(
        "Effect", widgets::nodes::output::effect::FILL.type_name, (48, 0),
        // Room for a trigger or phase plus the 40 gradient channels.
        |id, s, ctx| Box::new(widgets::nodes::output::effect::EffectWidget::new(id, s, widgets::nodes::output::effect::FILL, ctx.stack_names.clone())),
        |id, ctx| Box::new(EffectNode::new(id, Fill::default(), ctx.effect_hub.clone())),
    ));
    table.push(node(
        "Effect", widgets::nodes::output::effect::BAR_LOOP.type_name, (48, 0),
        |id, s, ctx| Box::new(widgets::nodes::output::effect::EffectWidget::new(id, s, widgets::nodes::output::effect::BAR_LOOP, ctx.stack_names.clone())),
        |id, ctx| Box::new(EffectNode::new(id, Bar::default(), ctx.effect_hub.clone())),
    ));
    table.push(node(
        "Effect", widgets::nodes::output::effect::WAVE_LOOP.type_name, (48, 0),
        |id, s, ctx| Box::new(widgets::nodes::output::effect::EffectWidget::new(id, s, widgets::nodes::output::effect::WAVE_LOOP, ctx.stack_names.clone())),
        |id, ctx| Box::new(EffectNode::new(id, Wave::default(), ctx.effect_hub.clone())),
    ));
    table.push(node(
        "Effect", widgets::nodes::output::effect::RIPPLE_BURST.type_name, (48, 0),
        |id, s, ctx| Box::new(widgets::nodes::output::effect::EffectWidget::new(id, s, widgets::nodes::output::effect::RIPPLE_BURST, ctx.stack_names.clone())),
        |id, ctx| Box::new(EffectNode::new(id, Ripple::default(), ctx.effect_hub.clone())),
    ));
    table.push(node(
        "Effect", widgets::nodes::output::effect::SPARK_BURST.type_name, (48, 0),
        |id, s, ctx| Box::new(widgets::nodes::output::effect::EffectWidget::new(id, s, widgets::nodes::output::effect::SPARK_BURST, ctx.stack_names.clone())),
        |id, ctx| Box::new(EffectNode::new(id, SparkBurst::default(), ctx.effect_hub.clone())),
    ));
    table.push(node(
        "Effect", widgets::nodes::output::effect::COMET_BURST.type_name, (48, 0),
        |id, s, ctx| Box::new(widgets::nodes::output::effect::EffectWidget::new(id, s, widgets::nodes::output::effect::COMET_BURST, ctx.stack_names.clone())),
        |id, ctx| Box::new(EffectNode::new(id, Comet::default(), ctx.effect_hub.clone())),
    ));
    table.push(node(
        "Effect", widgets::nodes::output::effect::FLASH_BURST.type_name, (48, 0),
        |id, s, ctx| Box::new(widgets::nodes::output::effect::EffectWidget::new(id, s, widgets::nodes::output::effect::FLASH_BURST, ctx.stack_names.clone())),
        |id, ctx| Box::new(EffectNode::new(id, Flash::default(), ctx.effect_hub.clone())),
    ));
    table.push(node(
        "Effect", widgets::nodes::output::effect::CHASE_LOOP.type_name, (48, 0),
        |id, s, ctx| Box::new(widgets::nodes::output::effect::EffectWidget::new(id, s, widgets::nodes::output::effect::CHASE_LOOP, ctx.stack_names.clone())),
        |id, ctx| Box::new(EffectNode::new(id, Chase::default(), ctx.effect_hub.clone())),
    ));
    table.push(node(
        "Effect", widgets::nodes::output::effect::REMOTE_LAYER.type_name, (1, 0),
        |id, s, ctx| Box::new(
            widgets::nodes::output::effect::EffectWidget::new(id, s, widgets::nodes::output::effect::REMOTE_LAYER, ctx.stack_names.clone())
                .with_layers(ctx.layers.clone()),
        ),
        |id, ctx| Box::new(EffectNode::new(id, engine::effects::remote::RemoteLayer::new(ctx.layers.clone()), ctx.effect_hub.clone())),
    ));
    // The panel starts a heading whenever the category changes, so the entries
    // of one group must be next to each other.
    table.sort_by_key(|d| CATEGORIES.iter().position(|c| *c == d.category).unwrap_or(CATEGORIES.len()));
    table
}

/// Every node type with its category, in the order of the Add Nodes panel:
/// what the help index lists.
pub(crate) fn help_index_nodes() -> Vec<(String, String)> {
    node_table().iter().map(|d| (d.category.to_string(), d.name.to_string())).collect()
}

/// A new node of `type_name` as the help sees it, for the page of a node the
/// user did not select: its ports and settings as a node added by hand has
/// them. The engine half is only asked for its settings, and its beat
/// subscriptions are dropped with it.
pub(crate) fn help_facts(ctx: &NodeContext, type_name: &str) -> Option<crate::help::page::NodeFacts> {
    let desc = node_table().into_iter().find(|d| d.name == type_name)?;
    let ctx = NodeContext { wanted_beats: Rc::new(RefCell::new(Vec::new())), ..ctx.clone() };
    let widget = (desc.widget)(NodeId(0), new_shared_state(desc.channels.0, desc.channels.1), &ctx);
    widget.apply_default_promoted();
    let params = (desc.engine)(NodeId(0), &ctx).params();
    Some(crate::help::facts::facts_of(widget.as_ref(), desc.category, &params, true))
}

impl LightBeatApp {
    pub(crate) fn node_context(&self) -> NodeContext {
        NodeContext {
            snapshot: Arc::clone(&self.snapshot),
            input_controllers: self.input_controllers.shared.clone(),
            audio_inputs: self.audio_inputs.shared.clone(),
            dmx_inputs: self.dmx_inputs.clone(),
            mqtt: self.mqtt.clone(),
            midi_hub: self.midi_hub.clone(),
            midi_learned: self.midi_learned.clone(),
            gradient_library: self.gradient_library.clone(),
            palette_ctx: self.palette_ctx.clone(),
            group_ctx: self.group_ctx.clone(),
            stack_names: self.stack_names.clone(),
            portals: self.portals.clone(),
            effect_hub: self.effect_hub.clone(),
            layers: self.net.layers().clone(),
            object_store: self.object_store.clone(),
            wanted_beats: Rc::new(RefCell::new(Vec::new())),
        }
    }

    pub(crate) fn register_node_factories(&mut self) {
        // The graph is rebuilt on load and undo; the effects' stack picker
        // reads names through this link, so it has to be remade each time.
        self.graph.set_stack_names(self.stack_names.clone());
        let ctx = self.node_context();
        if self.running_state.is_empty() {
            self.running_state = running_state_keys(&ctx);
        }
        self.graph.set_running_state(self.running_state.clone());
        if self.lane_limits.is_empty() {
            self.lane_limits = lane_limits(&ctx);
        }
        self.graph.set_lane_limits(self.lane_limits.clone());
        // The copies of a laned node are made by the same constructors as the
        // node. A beat subscription (only the Link Clock asks for one, and it
        // is never laned) would go nowhere.
        let table = Rc::new(node_table());
        let make_ctx = ctx.clone();
        self.graph.set_engine_factory(Rc::new(move |type_name, id| {
            let desc = table.iter().find(|d| d.name == type_name)?;
            Some((desc.engine)(id, &make_ctx))
        }));
        for desc in node_table() {
            let (inputs, outputs) = desc.channels;
            let ctx = ctx.clone();
            self.graph.register_node(desc.category, desc.name, move |id| {
                (desc.widget)(id, new_shared_state(inputs, outputs), &ctx)
            });
        }
    }

    pub(crate) fn wire_new_nodes(&mut self) {
        // Handle nodes created by context menu / paste / duplicate.
        let new_nodes = self.graph.drain_new_nodes();
        if new_nodes.is_empty() {
            return;
        }
        let ctx = self.node_context();
        let table = node_table();
        for new_node in new_nodes {
            let node = self.graph.node_mut_at_path(new_node.index, &new_node.subgraph_path);
            let type_name = node.type_name();
            let id = node.node_id();
            let shared = Arc::clone(node.shared_state());
            let subgraph_path = new_node.subgraph_path;

            // Create corresponding engine node.
            let engine_node: Option<Box<dyn ProcessNode>> =
                match table.iter().find(|d| d.name == type_name) {
                    Some(desc) => Some((desc.engine)(id, &ctx)),
                    None => {
                        eprintln!("Unknown node type for engine: {}", type_name);
                        None
                    }
                };
            for (pattern, listener) in ctx.take_wanted_beats() {
                self._subs.push(self.beat_clock.subscribe(pattern, listener));
            }


            if let Some(engine_node) = engine_node {
                resend_lists(&mut shared.lock());
                if subgraph_path.is_empty() {
                    // Root level — send directly.
                    self.engine.send(EngineCommand::AddNode {
                        node: engine_node,
                        shared,
                    });
                } else {
                    // Inside a subgraph — wrap in SubgraphInnerCommand.
                    self.engine.send(EngineCommand::SubgraphInnerCommand {
                        subgraph_path,
                        command: Box::new(SubgraphInnerCmd::AddNode {
                            node: engine_node,
                            shared,
                        }),
                    });
                }
            }
        }
    }
}

/// Handles to hubs and registries that nothing listens on, for tests of the
/// app and of the graph that need the real node table.
#[cfg(test)]
pub(crate) fn test_context() -> NodeContext {
    NodeContext {
        snapshot: Arc::new(parking_lot::Mutex::new(crate::beat_clock::LinkSnapshot::default())),
        input_controllers: crate::input_controller::InputControllerManager::new().shared,
        audio_inputs: crate::audio::manager::AudioInputManager::new().shared,
        dmx_inputs: crate::dmx_input::DmxInputHub::idle(),
        mqtt: crate::mqtt::MqttHub::idle(),
        midi_hub: crate::midi_io::MidiHub::idle(),
        midi_learned: widgets::nodes::io::midi_common::new_shared_learned(),
        gradient_library: widgets::nodes::math::gradient_source::new_shared_gradient_library(),
        palette_ctx: widgets::nodes::math::palette_select::new_shared_palette_context(),
        group_ctx: widgets::group_context::new_shared_group_context(),
        stack_names: widgets::nodes::output::effect::new_shared_stack_names(),
        portals: Arc::new(parking_lot::Mutex::new(engine::nodes::meta::portal::PortalRegistry::default())),
        effect_hub: engine::effects::EffectHub::new(),
        layers: Arc::new(crate::net::layer::hub::LayerHub::default()),
        object_store: crate::dmx_io::new_shared_object_store(),
        wanted_beats: Rc::new(RefCell::new(Vec::new())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::types::PromotedKind;
    use crate::engine::types::total_channels;

    fn context() -> NodeContext {
        test_context()
    }

    /// Every top-level key a node type saves in `data` and that is NOT running
    /// state: setup, which follows the definition in a linked subgraph. A
    /// control's value (Fader, Button, the groups, Color Picker) is the user's
    /// setting and counts as setup unless the control is on the front panel.
    /// Running state is declared by the node (`running_state_keys`); a type that
    /// saves a key found in neither list fails `every_saved_key_is_classified`.
    const SETUP_KEYS: &[(&str, &[&str])] = &[
        ("Input Controller", &["controller_id"]),
        ("DMX Input", &["input", "outputs"]),
        ("MIDI Input", &["entries", "port"]),
        ("MIDI Output", &["entries", "port"]),
        ("MQTT Input", &["connection", "entries"]),
        ("MQTT Output", &["connection", "entries"]),
        ("Push 1", &["controller_id"]),
        ("X1", &["controller_id"]),
        ("Launchpad S", &["controller_id"]),
        ("Audio Input", &["input_id", "params"]),
        ("Button", &["label", "override_state", "state"]),
        ("Fader", &["mouse_value", "name", "override_value"]),
        ("Button Group", &["cols", "inputs_enabled", "mode", "name", "override_enabled", "override_states", "reset_mode", "rows", "states"]),
        ("Fader Group", &["bipolar", "cols", "inputs_enabled", "mouse_override", "mouse_values", "name", "outputs_enabled", "override_values", "rows"]),
        ("XY Pad", &["name"]),
        ("Angle Dial", &["name"]),
        ("Color Picker", &["line", "mode", "name", "values"]),
        ("Phase Scaler", &["extra"]),
        ("Clock Divider", &["extra"]),
        ("Step Sequencer", &["lights", "mode", "values"]),
        ("Toggle Bank", &["n"]),
        ("Trigger Bank", &["n"]),
        ("Formula", &["formula"]),
        ("Add", &["input_count"]),
        ("Sub", &["input_count"]),
        ("Mul", &["input_count"]),
        ("Div", &["input_count"]),
        ("AND", &["input_count"]),
        ("OR", &["input_count"]),
        ("XOR", &["input_count"]),
        ("NOT", &["input_count"]),
        ("Palette Select", &["group_ids", "groups"]),
        ("Gradient Source", &["stops"]),
        ("Lookup Table", &["columns", "data", "row_count"]),
        ("Subgraph", &["inputs", "locked", "macro_description", "macro_path", "name", "outputs"]),
        ("Portal Send", &["name", "ports"]),
        ("Portal Receive", &["bound_name", "ports"]),
        ("Peak Level Meter", &["name", "orientation"]),
        ("Value Display", &["name"]),
        ("Level Meter", &["name", "unit"]),
        ("Gauge", &["name", "unit"]),
        ("LED Display", &["name"]),
        ("Effect Stack", &["folded", "layers", "list_height", "mode", "name", "parent", "scene_input", "surface_list_height"]),
        ("Output", &["fixture_ids", "group_ids", "group_names", "mode", "name", "priority", "senders", "target", "targets"]),
        ("Fill", &["stack", "name"]),
        ("Bar", &["stack", "name"]),
        ("Wave Loop", &["stack", "name"]),
        ("Ripple Burst", &["stack", "name"]),
        ("Spark Burst", &["stack", "name"]),
        ("Comet Burst", &["stack", "name"]),
        ("Flash Burst", &["stack", "name"]),
        ("Chase Loop", &["stack", "name"]),
        ("Remote Layer", &["stack", "name", "guest", "layer"]),
    ];

    #[test]
    fn every_saved_key_is_classified_as_setup_or_declared_running_state() {
        let ctx = context();
        let setup: std::collections::HashMap<&str, &[&str]> = SETUP_KEYS.iter().copied().collect();
        assert_eq!(setup.len(), SETUP_KEYS.len(), "a type is listed twice");
        for desc in &node_table() {
            let engine = (desc.engine)(NodeId(1), &ctx);
            let running = engine.running_state_keys();
            let saved: Vec<String> = engine
                .save_data()
                .and_then(|d| d.as_object().map(|o| o.keys().cloned().collect()))
                .unwrap_or_default();
            let listed = setup.get(desc.name).copied().unwrap_or(&[]);
            for key in &saved {
                let r = running.contains(&key.as_str());
                let s = listed.contains(&key.as_str());
                assert!(r || s, "{} saves \"{key}\": declare it in running_state_keys or list it as setup in SETUP_KEYS", desc.name);
                assert!(!(r && s), "{}: \"{key}\" is both running state and setup", desc.name);
            }
            for key in running.iter().chain(listed.iter()) {
                assert!(saved.iter().any(|k| k == key), "{} lists \"{key}\" but does not save it", desc.name);
            }
        }
        let names: std::collections::HashSet<&str> = node_table().iter().map(|d| d.name).collect();
        for (name, _) in SETUP_KEYS {
            assert!(names.contains(name), "SETUP_KEYS lists {name}, which is not a node type");
        }
    }

    #[test]
    fn the_collected_running_state_has_the_nodes_that_declare_it() {
        let map = running_state_keys(&context());
        assert_eq!(map.get("Counter").copied(), Some(&["count"][..]));
        assert_eq!(map.get("Toggle Bank").copied(), Some(&["states"][..]));
        assert!(!map.contains_key("Fader"), "a fader's value is a setting");
    }

    /// What a mapping can drive besides settings: the controls. A new control
    /// node says so here, with the names its mappings are saved under.
    const HAND_CONTROLS: &[(&str, &[&str])] = &[
        ("Fader", &["value"]),
        ("Button", &["press"]),
        ("Fader Group", &["fader 1", "fader 2", "fader 3", "fader 4"]),
        ("Button Group", &["button 1", "button 2", "button 3", "button 4"]),
        ("XY Pad", &["x", "y"]),
        ("Angle Dial", &["angle"]),
        ("Color Picker", &["hue", "saturation", "value"]),
    ];

    #[test]
    fn the_nodes_with_hand_controls_are_the_controls_and_name_them_stably() {
        let ctx = context();
        for desc in &node_table() {
            let engine = (desc.engine)(NodeId(1), &ctx);
            let names: Vec<String> = engine.hand_controls().into_iter().map(|h| h.name).collect();
            let expected = HAND_CONTROLS.iter().find(|(n, _)| *n == desc.name).map_or(&[][..], |(_, names)| names);
            assert_eq!(names, expected, "{}", desc.name);
        }
    }

    #[test]
    fn every_entry_makes_both_halves_under_its_own_name() {
        let ctx = context();
        let table = node_table();
        assert!(table.len() > 80);
        let mut names = std::collections::HashSet::new();
        for desc in &table {
            assert!(names.insert(desc.name), "two entries are called {}", desc.name);
            let widget = (desc.widget)(NodeId(1), new_shared_state(desc.channels.0, desc.channels.1), &ctx);
            let engine = (desc.engine)(NodeId(1), &ctx);
            assert_eq!(widget.type_name(), desc.name, "the widget of {} reports another name", desc.name);
            assert_eq!(engine.node_id(), NodeId(1), "{}", desc.name);
        }
    }

    #[test]
    fn default_promoted_names_are_promotable_params_of_the_kind_they_say() {
        let ctx = context();
        let mut with_defaults = Vec::new();
        for desc in node_table() {
            let widget = (desc.widget)(NodeId(1), new_shared_state(desc.channels.0, desc.channels.1), &ctx);
            let engine = (desc.engine)(NodeId(1), &ctx);
            let params = engine.params();
            for (name, kind) in widget.default_promoted() {
                let param = params.iter().find(|p| p.name() == *name)
                    .unwrap_or_else(|| panic!("{} has no setting {name}", desc.name));
                assert_eq!(PromotedKind::of(param), *kind, "{} {name}", desc.name);
                assert!(!engine.non_promotable_params().contains(name), "{} {name}", desc.name);
            }
            if !widget.default_promoted().is_empty() {
                with_defaults.push(desc.name);
            }
        }
        with_defaults.sort();
        assert_eq!(
            with_defaults,
            ["Bipolar", "Bus Pick", "Counter", "Palette to Gradient", "Phase Scaler", "Range to Unit", "Scale Offset", "Trigger Hold"],
        );
    }

    #[test]
    fn a_new_node_of_each_formerly_hand_wired_type_has_its_setting_ports() {
        let ctx = context();
        let expect: [(&str, &[&str]); 7] = [
            ("Range to Unit", &["in", "In Min", "In Max"]),
            ("Scale Offset", &["in", "Scale", "Offset"]),
            ("Bipolar", &["in", "Range", "Center"]),
            ("Counter", &["trigger", "reset", "Max"]),
            ("Phase Scaler", &["phase", "reset", "Exponent", "Offset"]),
            ("Palette to Gradient", &["palette", "Pos 1", "Pos 2", "Pos 3", "Pos 4"]),
            ("Trigger Hold", &["trigger", "Duration"]),
        ];
        for (type_name, ports) in expect {
            let desc = node_table().into_iter().find(|d| d.name == type_name).unwrap();
            let widget = (desc.widget)(NodeId(1), new_shared_state(desc.channels.0, desc.channels.1), &ctx);
            assert_eq!(widget.shared_state().lock().promoted.len(), 0, "{type_name}: the constructor adds nothing");
            widget.apply_default_promoted();
            let got: Vec<String> = widget.ui_inputs_full().into_iter().map(|p| p.def.name).collect();
            assert_eq!(got, ports, "{type_name}");
            let engine = (desc.engine)(NodeId(1), &ctx);
            assert_eq!(engine.inputs().len() + widget.shared_state().lock().promoted.len(), ports.len(), "{type_name}");
        }
    }

    #[test]
    fn a_type_setting_reshapes_the_node_so_it_cannot_be_an_input() {
        let ctx = context();
        for desc in node_table() {
            let engine = (desc.engine)(NodeId(1), &ctx);
            for p in engine.params() {
                if p.name() == "Type" {
                    assert!(engine.non_promotable_params().contains(&"Type"), "{}", desc.name);
                }
            }
        }
    }

    #[test]
    fn every_node_is_in_a_known_category_that_is_also_its_quick_add_group() {
        for desc in node_table() {
            assert!(CATEGORIES.contains(&desc.category), "{} is in {}", desc.name, desc.category);
            let path = widgets::nodes::paths::node_path(desc.category, desc.name);
            assert_eq!(path.split('/').next(), Some(desc.category.to_lowercase().as_str()), "{}", desc.name);
        }
    }

    /// Loads a one-node project saved under `old` into a graph holding every
    /// registered widget and returns the type name of what came out.
    fn loaded_as(old: &str) -> Option<String> {
        let ctx = context();
        let mut g = widgets::nodes::NodeGraph::new();
        for desc in node_table() {
            let (inputs, outputs) = desc.channels;
            let ctx = ctx.clone();
            g.register_node(desc.category, desc.name, move |id| (desc.widget)(id, new_shared_state(inputs, outputs), &ctx));
        }
        let (project, _): (crate::project::ProjectFile, _) = crate::migrate::project::SCHEMA
            .parse(&format!(
                r#"{{"nodes": [{{"type_name": "{old}", "id": 1, "pos": [0.0, 0.0], "params": []}}], "connections": []}}"#
            ))
            .unwrap();
        let loaded = crate::project::load_graph(&mut g, &project);
        loaded.first().map(|i| g.node_mut(*i).type_name().to_string())
    }

    #[test]
    fn position_merge_loads_as_pan_tilt_to_position() {
        assert_eq!(loaded_as("Position Merge").as_deref(), Some("Pan Tilt to Position"));
    }

    #[test]
    fn position_split_loads_as_position_to_pan_tilt() {
        assert_eq!(loaded_as("Position Split").as_deref(), Some("Position to Pan Tilt"));
    }

    #[test]
    fn latch_loads_as_tick_delay() {
        assert_eq!(loaded_as("Latch").as_deref(), Some("Tick Delay"));
    }

    #[test]
    fn flip_flop_loads_as_sr_flip_flop() {
        assert_eq!(loaded_as("Flip-Flop").as_deref(), Some("SR Flip-Flop"));
    }

    #[test]
    fn clock_loads_as_link_clock() {
        assert_eq!(loaded_as("Clock").as_deref(), Some("Link Clock"));
    }

    #[test]
    fn scaler_loads_as_range_to_unit() {
        assert_eq!(loaded_as("Scaler").as_deref(), Some("Range to Unit"));
    }

    #[test]
    fn bar_loop_loads_as_bar() {
        assert_eq!(loaded_as("Bar Loop").as_deref(), Some("Bar"));
    }

    #[test]
    fn adsr_loads_as_envelope() {
        assert_eq!(loaded_as("ADSR").as_deref(), Some("Envelope"));
    }

    /// The two halves state their ports separately for the nodes that have not
    /// been moved onto one shared function; a wire is saved by index, so a
    /// difference in order or type breaks projects and one in name misleads.
    #[test]
    fn the_widget_and_the_engine_node_have_the_same_ports() {
        let ctx = context();
        let describe = |ports: Vec<(String, PortType, usize, (bool, bool))>| ports.iter().map(|(n, t, l, a)| format!("{n}:{t:?}x{l}{}{}", if a.0 { " apart" } else { "" }, if a.1 { " leads" } else { "" })).collect::<Vec<_>>().join(", ");
        let mut bad = Vec::new();
        for desc in node_table() {
            let widget = (desc.widget)(NodeId(1), new_shared_state(desc.channels.0, desc.channels.1), &ctx);
            let engine = (desc.engine)(NodeId(1), &ctx);
            let w_in: Vec<_> = widget.ui_inputs().iter().filter(|p| p.marker.is_none()).map(|p| (p.def.name.clone(), p.def.port_type, p.def.lanes, (p.def.apart, p.def.leads))).collect();
            let w_out: Vec<_> = widget.ui_outputs().iter().filter(|p| p.marker.is_none()).map(|p| (p.def.name.clone(), p.def.port_type, p.def.lanes, (p.def.apart, p.def.leads))).collect();
            let e_in: Vec<_> = engine.inputs().iter().map(|p| (p.name.clone(), p.port_type, p.lanes, (p.apart, p.leads))).collect();
            let e_out: Vec<_> = engine.outputs().iter().map(|p| (p.name.clone(), p.port_type, p.lanes, (p.apart, p.leads))).collect();
            // A Portal Send's ports are its widget's own config, which the engine
            // takes on the first tick.
            if w_in != e_in && desc.name != "Portal Send" {
                bad.push(format!("{} inputs: widget [{}] engine [{}]", desc.name, describe(w_in), describe(e_in)));
            }
            // These two name their outputs after the ratio they were set to.
            let relabelled = matches!(desc.name, "Clock Divider" | "Phase Scaler");
            let types = |v: &[(String, PortType, usize, (bool, bool))]| v.iter().map(|(_, t, l, a)| (*t, *l, *a)).collect::<Vec<_>>();
            if w_out != e_out && !(relabelled && types(&w_out) == types(&e_out)) {
                bad.push(format!("{} outputs: widget [{}] engine [{}]", desc.name, describe(w_out), describe(e_out)));
            }
        }
        assert!(bad.is_empty(), "ports differ:\n{}", bad.join("\n"));
    }

    #[test]
    fn the_nodes_that_cannot_be_run_as_lanes_are_the_ones_listed_here() {
        let mut limited: Vec<String> = lane_limits(&context()).into_keys().collect();
        limited.sort();
        let mut expected = vec![
            // Hardware and setup-bound inputs.
            "Link Clock", "Internal Clock", "Input Controller", "DMX Input", "MIDI Input", "MIDI Output",
            "MQTT Input", "MQTT Output",
            "Push 1", "X1", "Launchpad S", "Audio Input",
            // Controls with a face of their own, and the banks that have a bus output.
            "Button", "Fader", "Button Group", "Fader Group", "XY Pad", "Angle Dial", "Color Picker", "Peak Level Meter",
            "Trigger Bank", "Toggle Bank", "Step Sequencer",
            // Structure.
            "Subgraph", "Portal Send", "Portal Receive", "Effect Stack", "Output",
            // The bus tools themselves.
            "Bus Merge", "Bus Split", "Bus Pick",
        ];
        expected.extend(["Fill", "Bar", "Wave Loop", "Ripple Burst", "Spark Burst", "Comet Burst", "Flash Burst", "Chase Loop", "Remote Layer"]);
        expected.sort();
        assert_eq!(limited, expected);
    }

    #[test]
    fn the_nodes_that_can_be_put_on_the_desk_or_a_panel_are_the_ones_listed_here() {
        let ctx = context();
        let mut shown: Vec<&str> = node_table()
            .iter()
            .filter(|d| (d.widget)(NodeId(1), new_shared_state(d.channels.0, d.channels.1), &ctx).shows_on_surfaces())
            .map(|d| d.name)
            .collect();
        shown.sort_unstable();
        let mut expected = vec![
            // Controls played or set by hand in the node's body.
            "Button", "Button Group", "Fader", "Fader Group", "XY Pad", "Angle Dial", "Color Picker", "Gain",
            "Const Value", "Const Logic", "Const Phase", "Step Sequencer", "Envelope",
            "Gradient Source", "Palette to Gradient", "Phase Scaler", "Trigger Delay", "Clock Divider",
            // Displays that exist to be looked at.
            "Value Display", "LED Display", "Color Display", "Scope", "Level Meter", "Gauge",
            "Peak Level Meter", "Effect Stack",
            // "Subgraph" is not here: it is one only while it has a front panel.
        ];
        expected.sort_unstable();
        assert_eq!(shown, expected);
    }

    #[test]
    fn a_node_with_a_bus_port_of_its_own_is_never_run_as_lanes() {
        let ctx = context();
        for desc in node_table() {
            let engine = (desc.engine)(NodeId(1), &ctx);
            let has_bus = engine.inputs().iter().chain(engine.outputs()).any(|p| p.lanes > 1);
            assert!(!has_bus || engine.max_lanes() == 1, "{}", desc.name);
        }
    }

    #[test]
    fn the_shared_state_is_large_enough_for_the_fresh_engine_node() {
        let ctx = context();
        for desc in node_table() {
            let engine = (desc.engine)(NodeId(1), &ctx);
            let (need_in, need_out) = (total_channels(engine.inputs()), total_channels(engine.outputs()));
            assert!(desc.channels.0 >= need_in, "{}: {} input channels for {}", desc.name, desc.channels.0, need_in);
            assert!(desc.channels.1 >= need_out, "{}: {} output channels for {}", desc.name, desc.channels.1, need_out);
        }
    }

    /// Draws a widget's content into `content` the way the canvas does (scaled
    /// style, a child ui limited to the rect) and returns what it used.
    fn draw_in(widget: &mut dyn widgets::nodes::node::NodeWidget, content: egui::Rect, zoom: f32) -> egui::Rect {
        use widgets::nodes::node::zoomed_style;
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, content.max.to_vec2() + egui::vec2(200.0, 200.0));
        let mut used = content;
        for _ in 0..3 {
            let _ = ctx.run(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ctx| {
                egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
                    let mut child = ui.new_child(
                        egui::UiBuilder::new().max_rect(content).layout(egui::Layout::top_down(egui::Align::LEFT)),
                    );
                    child.set_style(zoomed_style(ui.style(), zoom));
                    widget.show_content(&mut child, zoom);
                    used = child.min_rect();
                });
            });
        }
        used
    }

    /// The canvas case: the node at its own size, content in `content_rect`.
    fn drawn_extent(widget: &mut dyn widgets::nodes::node::NodeWidget, size: Option<egui::Vec2>, zoom: f32) -> (egui::Rect, egui::Rect) {
        use widgets::nodes::node::{content_rect, node_size};
        let rect = egui::Rect::from_min_size(egui::pos2(40.0, 40.0), node_size(&*widget, size) * zoom);
        let content = content_rect(rect, &widget.layout(), zoom);
        (content, draw_in(widget, content, zoom))
    }

    fn overflow(content: egui::Rect, used: egui::Rect) -> f32 {
        let over_x = (used.max.x - content.max.x).max(content.min.x - used.min.x);
        let over_y = (used.max.y - content.max.y).max(content.min.y - used.min.y);
        over_x.max(over_y)
    }

    #[test]
    fn every_widgets_content_stays_inside_its_node_at_every_zoom() {
        let ctx = context();
        let mut bad = Vec::new();
        for desc in node_table() {
            for zoom in [0.25_f32, 0.3, 0.5, 0.55, 1.0, 2.0, 3.0] {
                let mut widget = (desc.widget)(NodeId(1), new_shared_state(desc.channels.0, desc.channels.1), &ctx);
                let (content, used) = drawn_extent(widget.as_mut(), None, zoom);
                if overflow(content, used) > 1.5 {
                    bad.push(format!("{} at zoom {zoom}: content {:?}, used {:?}", desc.name, content.size(), used.size()));
                }
            }
        }
        assert!(bad.is_empty(), "content outside its node:\n{}", bad.join("\n"));
    }

    #[test]
    fn a_clock_divider_with_extra_outputs_still_holds_its_rows() {
        let ctx = context();
        let desc = node_table().into_iter().find(|d| d.name == "Clock Divider").unwrap();
        for zoom in [0.5_f32, 1.0, 2.0] {
            let mut widget = (desc.widget)(NodeId(1), new_shared_state(desc.channels.0, desc.channels.1), &ctx);
            widget.restore_from_save(Some(&serde_json::json!({ "extra": [4, 8, 16] })), &[]);
            let (content, used) = drawn_extent(widget.as_mut(), None, zoom);
            assert!(used.max.y - content.max.y <= 1.5, "zoom {zoom}: content {:?}, used {:?}", content.size(), used.size());
        }
    }

    /// The Desk and the front panels draw at zoom 1 in a cell of `surface_size`:
    /// the content must fit there.
    #[test]
    fn a_surface_cell_of_the_default_size_holds_its_content() {
        use widgets::nodes::panel::cell_content_rect;
        let ctx = context();
        let mut bad = Vec::new();
        for desc in node_table() {
            let mut widget = (desc.widget)(NodeId(1), new_shared_state(desc.channels.0, desc.channels.1), &ctx);
            if !widget.shows_on_surfaces() {
                continue;
            }
            widget.set_surface(true);
            let layout = widget.layout();
            let cell = egui::Rect::from_min_size(egui::pos2(40.0, 40.0), widget.surface_size());
            let content = cell_content_rect(cell, &layout, 1.0);
            let used = draw_in(widget.as_mut(), content, 1.0);
            if overflow(content, used) > 1.5 {
                bad.push(format!("{}: cell {:?}, content {:?}, used {:?}", desc.name, cell.size(), content.size(), used.size()));
            }
        }
        assert!(bad.is_empty(), "content outside its cell:\n{}", bad.join("\n"));
    }

    /// The Effect Stack with a picture and layers, at every zoom, on the canvas
    /// and in a Desk cell, with the splitter anywhere from no list to a list
    /// bigger than the node: its content never leaves its rect.
    #[test]
    fn an_effect_stack_stays_inside_its_rect_with_any_split_at_every_zoom() {
        use crate::engine::effects::stack::{PreviewStrip, StackDisplay};
        use widgets::nodes::node::StackMember;
        let ctx = context();
        let desc = node_table().into_iter().find(|d| d.name == "Effect Stack").unwrap();
        let mut bad = Vec::new();
        for on_surface in [false, true] {
            for split in [None, Some(0.0), Some(10.0), Some(60.0), Some(500.0)] {
                for zoom in [0.25_f32, 0.3, 0.5, 0.55, 1.0, 2.0, 3.0] {
                    let shared = new_shared_state(desc.channels.0, desc.channels.1);
                    let strip = |row| PreviewStrip { row, start: 0.0, end: 1.0, colors: vec![[200, 80, 20]; 16] };
                    shared.lock().display = Some(Box::new(StackDisplay {
                        pixels: 32, preview: vec![strip(0), strip(1), strip(2)], rows: 3,
                        levels: Vec::new(), scenes: Some((Vec::new(), 1)), scene_wired: false, muted: true,
                    }));
                    let mut widget = (desc.widget)(NodeId(1), shared, &ctx);
                    let members = (1..=3u64)
                        .map(|n| StackMember { node_id: NodeId(n), label: format!("fx {n}"), kind: "Burst", type_name: "Ripple Burst" })
                        .collect();
                    let key = if on_surface { "surface_list_height" } else { "list_height" };
                    // Scenes: the rows then carry their play button as well.
                    widget.restore_from_save(Some(&serde_json::json!({ "name": "S", "mode": "scenes", key: split })), &[]);
                    widget.set_stack_members(members);
                    let (content, used) = if on_surface {
                        widgets::nodes::node::NodeWidget::set_surface(widget.as_mut(), true);
                        let layout = widget.layout();
                        let cell = egui::Rect::from_min_size(egui::pos2(40.0, 40.0), widget.surface_size() * zoom);
                        let content = widgets::nodes::panel::cell_content_rect(cell, &layout, zoom);
                        (content, draw_in(widget.as_mut(), content, zoom))
                    } else {
                        drawn_extent(widget.as_mut(), None, zoom)
                    };
                    if overflow(content, used) > 1.5 {
                        bad.push(format!("surface {on_surface}, split {split:?}, zoom {zoom}: content {:?}, used {:?}", content.size(), used.size()));
                    }
                }
            }
        }
        assert!(bad.is_empty(), "content outside its rect:\n{}", bad.join("\n"));
    }

    /// A group whose cells are mapped paints an LED in the corner of each, over
    /// the cell and inside it: the content still fits its node, and the hit
    /// areas lie in the content at every zoom (nothing below the level of detail
    /// where the LEDs are dropped).
    #[test]
    fn a_mapped_group_paints_its_cell_leds_inside_the_cells_at_every_zoom() {
        use crate::engine::mappings::model::TargetKind;
        use crate::engine::mappings::{Mapping, Source, Target};
        use widgets::nodes::node::{Detail, content_rect, node_size, zoomed_style};
        let ctx = context();
        for (name, cell_name) in [("Fader Group", "fader"), ("Button Group", "button")] {
            let desc = node_table().into_iter().find(|d| d.name == name).unwrap();
            for zoom in [0.25_f32, 0.3, 0.5, 0.55, 1.0, 2.0, 3.0] {
                let shared = new_shared_state(desc.channels.0, desc.channels.1);
                for n in [1, 2] {
                    let mut s = shared.lock();
                    let id = Mapping::next_id(&s.mappings);
                    let target = Target::Hand { name: format!("{cell_name} {n}") };
                    s.mappings.push(Mapping::new(id, Source::Key { key: "Q".into(), shift: false }, target, TargetKind::Level));
                }
                let mut widget = (desc.widget)(NodeId(1), shared, &ctx);
                let rect = egui::Rect::from_min_size(egui::pos2(40.0, 40.0), node_size(&*widget, None) * zoom);
                let content = content_rect(rect, &widget.layout(), zoom);
                let egui_ctx = egui::Context::default();
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, content.max.to_vec2() + egui::vec2(200.0, 200.0));
                let mut used = content;
                for _ in 0..3 {
                    let _ = egui_ctx.run(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |c| {
                        widgets::mapping_led::begin_frame(c);
                        egui::CentralPanel::default().frame(egui::Frame::NONE).show(c, |ui| {
                            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(content).layout(egui::Layout::top_down(egui::Align::LEFT)));
                            child.set_style(zoomed_style(ui.style(), zoom));
                            widget.show_content(&mut child, zoom);
                            used = child.min_rect();
                        });
                    });
                }
                assert!(overflow(content, used) <= 1.5, "{name} at zoom {zoom}: the LEDs changed the layout");
                let hits = widgets::mapping_led::hit_areas(&egui_ctx);
                if Detail::of(zoom) == Detail::Minimal {
                    assert!(hits.is_empty(), "{name} at zoom {zoom}: no LEDs at minimal detail");
                } else {
                    assert_eq!(hits.len(), 2, "{name} at zoom {zoom}: one LED per mapped cell");
                    for hit in hits {
                        assert!(content.expand(1.0).contains_rect(hit), "{name} at zoom {zoom}: {hit:?} outside {content:?}");
                    }
                }
            }
        }
    }
}
