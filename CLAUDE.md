# LightBeat — Onboarding for a fresh Claude session

A beat-synchronized, node-graph–based lighting control app written in Rust + egui.
Drives DMX over ArtNet/sACN, syncs tempo with Ableton Link.

This document is **dense on purpose** — read it in full before exploring code.

---

## 1. Architecture in one paragraph

There are **two threads**: a UI thread (egui, ~60fps) and an **engine** thread
(~1 kHz). They communicate two ways:
1. A **lock-free ringbuf** (`ringbuf` crate) carries structural commands
   (`EngineCommand`: AddNode, AddConnection, RemoveNode, LoadData, …).
2. Per node, an `Arc<Mutex<NodeSharedState>>` carries values both ways: engine
   writes outputs/inputs/display every tick, UI reads them; UI pushes
   `pending_params` and `pending_config`, engine consumes them.

A node has **two halves**:
- **`ProcessNode`** trait (engine side, in `src/engine/nodes/...`) — pure
  processing. Owns the values. Implements `process()`, `read_output`,
  `write_input`, `save_data`, `load_data`, `update_display`.
- **`NodeWidget`** trait (UI side, in `src/widgets/nodes/...`) — rendering and
  inspector. Holds `Arc<Mutex<NodeSharedState>>`. Implements `show_content`,
  `show_inspector`, `ui_inputs`, `ui_outputs`, `on_ui_connect`,
  `on_ui_output_connect`.

Multi-channel ports (`Color`=3, `Position`=2, `Palette`=12, `Gradient`=40) are handled
by `port_base_index()` and `total_channels()` from `engine::types`.

---

## 2. Directory map

```
src/
├── main.rs                       # main(), the LightBeatApp struct and its
│                                 # constructor, the eframe App impl.
├── app/                          # The rest of LightBeatApp, by concern:
│   ├── registry.rs               # node_table(): one entry per node type with
│   │                             # both constructors; NodeContext.
│   ├── files.rs                  # project/setup load and save, autosave,
│   │                             # file dialogs, unsaved-changes logic.
│   ├── frame.rs                  # update_frame: menu bar, status bar,
│   │                             # inspector panel, canvas, shortcuts, dialogs.
│   ├── panels.rs                 # Add Nodes panel, Setup window (sidebar, pages),
│   │                             # frame inspector. setup_start.rs: Start page.
│   ├── macros.rs                 # macro library actions and dialogs.
│   ├── help.rs                   # The F1 help overlay: state, keys, drawing.
│   ├── undo.rs, preferences.rs, shortcuts.rs
│   ├── mappings.rs               # Keys published to the engine, the Learn session (3g).
│   ├── network.rs                # Answers the net threads, the View, Network window (3h).
│   └── update_ui.rs              # Software update and About windows.
├── engine/
│   ├── mod.rs                    # EngineHandle, ringbuf wiring, thread spawn.
│   ├── graph.rs                  # EngineGraph: the root; owns an InnerGraph
│   │                             # core, adds probe, effect flatten, DMX, the
│   │                             # run loop. time.rs: the tick's dt.
│   ├── param_spec.rs             # FloatParam / IntParam: a numeric param's
│   │                             # name, range and clamp stated once.
│   ├── types.rs                  # NodeId, PortDef, PortType, ParamDef,
│   │                             # ParamValue, ProcessNode trait, EngineCommand,
│   │                             # NodeSharedState, port_base_index,
│   │                             # total_channels.
│   ├── routing.rs                # RoutePlan: cached wire routing (section 3b).
│   ├── promoted.rs               # Params as inputs + snapshot Player (3c).
│   ├── snapshots.rs              # Per-node snapshots (recall, fades).
│   ├── mappings/                 # Keys, controller inputs and DMX channels driving
│   │                             # settings and controls (section 3g).
│   ├── probe.rs                  # Full-rate recording for the hover scope.
│   ├── sync_hint.rs              # "User is interacting" hint for save_data.
│   ├── nodes/                    # ProcessNode implementations by directory.
│   │   │                         # The directories are NOT the categories a
│   │   │                         # user sees (registry.rs `CATEGORIES`, the 14
│   │   │                         # quick-add groups); file names kept old node
│   │   │                         # names (latch.rs = Tick Delay, scaler.rs =
│   │   │                         # Range to Unit, clock.rs = Link Clock).
│   │   ├── io/                   # clock (Link), internal_clock, audio_input,
│   │   │                         # input_controller, midi_input, midi_output,
│   │   │                         # dmx_input, launchpad, push1, x1, status.
│   │   ├── transport/            # lfo, envelope, phase scaler, transition,
│   │   │                         # time_to_phase, smoothing, latch, sample_hold,
│   │   │                         # step sequencer, clock divider/gen, delay, hold.
│   │   ├── math/                 # constants, arithmetic, logic, compare,
│   │   │                         # counters, banks, scalers, multiplex, port hub,
│   │   │                         # color/palette/gradient ops, lookup, schmitt.
│   │   ├── display/              # scope, value/color/LED display, meter.
│   │   ├── meta/                 # subgraph (InnerGraph + bridge nodes),
│   │   │                         # portal (wireless connections).
│   │   └── ui/                   # button(+group), fader(+group), xy_pad,
│   │                             # color_mixer, peak_meter.
│   └── effects/                  # Effects, the Effect Stack and the Output: hub,
│                                 # stack, output, geometry, node (the shared
│                                 # ProcessNode), direction (shared travel
│                                 # directions), fill, bar, wave, ripple, spark,
│                                 # comet, flash, chase, remote.
├── widgets/
│   ├── inspector.rs              # show_inspector(node) — generic params/ports
│   │                             # view, plus the multi-selection variant.
│   ├── snapshots.rs              # Snapshot list at the bottom of the inspector.
│   ├── mappings_section.rs       # The "Mappings" section of a node's inspector.
│   ├── mapping_ui.rs             # Learn requests, menu/popover entries, pulse (3g).
│   ├── mapping_led.rs            # The mapping LED: state, paint, hover, click, popover (3g).
│   ├── mappings_window.rs        # View, Mappings: all mappings in one table.
│   ├── fader.rs                  # The shared fader control (drag, Shift = fine,
│   │                             # double-click = reset).
│   ├── setup_ui.rs               # Shared building blocks of the Setup pages and
│   │                             # node inspectors: add/delete/duplicate/move
│   │                             # buttons, item_header, status_badge,
│   │                             # empty_state, dmx_address. USE THESE.
│   ├── dmx_monitor.rs            # Per-universe channel grid w/ test universes.
│   ├── identify.rs               # Identify (a toggle that lights fixtures) through
│   │                             # the DMX overrides; encode_value lives here.
│   ├── universe_map.rs           # The universe map of the Fixtures page.
│   ├── fixture_list.rs           # Fixture template editor (channels incl. LedStrip).
│   ├── object_list.rs            # Fixture instances: table with row selection
│   │                             # and bulk edits, and the one "Add fixtures" step.
│   │                             # Conflict marks, universe map and Identify.
│   ├── group_list.rs             # Groups: header summary, member list and the
│   │                             # "Add members" panel. group_context.rs shares
│   │                             # the groups with the node widgets.
│   ├── group_space.rs            # The Space picture, the group's main editor
│   │                             # (hit-test, snapping, drag maths are pure).
│   ├── color_palette_list.rs     # Palettes (a palette = 4 colors).
│   ├── color_palette_group_list.rs
│   ├── gradient_preset_list.rs   # Reusable gradient presets.
│   ├── input_controller_list.rs  # Virtual MIDI/X1 controllers + learned inputs.
│   ├── audio_input_list.rs       # Audio inputs + analyzer lists.
│   ├── dmx_input_list.rs         # DMX inputs (Art-Net universes from a desk).
│   ├── mqtt_list.rs              # MQTT connections, topics, Learn topic, Browse.
│   ├── interface_list.rs         # ArtNet/sACN interface config.
│   └── nodes/
│       ├── graph/                # NodeGraph, split by concern: mod.rs (struct,
│       │                         # levels, `show`), interact.rs, connections.rs
│       │                         # (wires, remaps, hidden ports, stale-wire
│       │                         # cleanup), clipboard.rs, menus.rs, quick_add.rs,
│       │                         # frames.rs (+ minimap), links.rs (effect
│       │                         # stacks, portals), subgraph_ops.rs, draw.rs
│       │                         # (drawing + the per-frame PortCache).
│       ├── node.rs               # NodeWidget trait + layout helpers.
│       ├── paths.rs              # Quick-add addresses (group/name) per node.
│       ├── types.rs              # UI port colors, UiPortDef.
│       ├── output/               # effect.rs (all effects by EffectSpec, the
│       │                         # StackRegistry of names), effect_stack.rs and
│       │                         # output_node.rs; engine side is engine/effects/.
│       └── <dir>/<name>.rs       # widget per node, mirrors engine/nodes.
├── color/                        # Reusable color types/utilities — USE THESE for
│   │                             # any new color/blend/palette code.
│   ├── types.rs                  # Rgb, Hsv with lerp/clamp etc.
│   ├── blend.rs                  # BlendMode (Override/Add/Max/Min/Multiply) —
│   │                             # used by Effect Stack compositing.
│   ├── gradient.rs               # Gradient with stops + sample().
│   ├── convert.rs                # color-space conversions, float_to_dmx.
│   └── temperature.rs            # rgb_to_rgbw with Kelvin.
├── objects/
│   ├── channel.rs                # ChannelKind (Dimmer, Color, PanTilt, Raw,
│   │                             # LedStrip{count, format}). PixelFormat is a
│   │                             # Vec<PixelChannel>.
│   ├── fixture.rs                # Fixture template (id, name, channels).
│   ├── object.rs                 # Object: instance with DMX address + iface.
│   ├── fixture_presets.rs        # Built-in templates (RGB, moving head, strip...).
│   ├── patch.rs                  # Pure patching: next free channel, runs over
│   │                             # universes, renumber, bulk output/address,
│   │                             # `conflicts` (overlaps, runs past 512).
│   ├── group.rs                  # Group + StripLayout (logical_start/end, y)
│   │                             # + FixturePlacement.
│   ├── color_palette.rs          # ColorPalette (4 colors), ColorPaletteGroup.
│   ├── gradient_preset.rs        # GradientPreset.
│   ├── universe.rs               # DmxUniverse buffer.
│   └── output.rs                 # OutputConfig (ArtNet/sACN serialization).
├── interfaces/                   # ArtNet/sACN sender impls.
├── audio/                        # Audio input subsystem: AudioBackend trait
│                                 # (cpal, optional JACK, network/ for Dante and
│                                 # AES67 streams), manager, analyzers/
│                                 # (one thread per input, see Hardware / IO),
│                                 # tracker/ (the beat tracking, section 3d).
├── beat_bench/                   # `lightbeat bench`: synthetic tracks + scoring.
├── input_controller/             # Persistent virtual MIDI/X1 controller slots
│                                 # with learned inputs (midir); x1/ is the USB
│                                 # driver. Hardware is looked for on rescan only.
├── midi_io.rs                    # MidiHub for the MIDI Input/Output nodes.
├── dmx_input/                    # DmxInputHub + Art-Net receiver (artnet.rs).
├── mqtt/                         # MqttHub (connections, topics, counters),
│                                 # client.rs (worker per connection), packet.rs
│                                 # (own MQTT 3.1.1 codec), payload.rs (number
│                                 # reading, topic filters). See Hardware / IO.
├── macros/                       # .lbm library of reusable subgraphs.
├── help/                         # Help texts: parser, lookup, page model,
│                                 # coverage tests (section 3f). The texts
│                                 # themselves are in `help/` at the root.
├── theme.rs                      # ALL UI colors (neutrals, SEM_*, TYPE_*).
├── perf.rs                       # Lock-free Gauge counters, NodeProfiler.
├── latency.rs                    # Global clock lead in ms.
├── link_controller.rs            # Link session snapshots/events for the UI.
├── beat_clock.rs                 # Ableton Link wrapper, BeatPattern subscriptions.
├── dmx_io.rs                     # DmxOutputManager (engine side), shared state,
│                                 # per-channel Override mechanism, test_universes.
├── project.rs                    # Save/load NodeGraph (root level + recursive
│                                 # inner_graph for subgraphs). After the engine's
│                                 # load_data, `load_graph` calls each widget's
│                                 # `restore_from_save`. Current format only.
├── migrate/                      # Schema versions and the upgrade steps for
│                                 # older files (project.rs, setup.rs); backup
│                                 # + rewrite on load. See Hardware / IO.
├── setup.rs                      # SetupFile (fixtures, objects, interfaces,
│                                 # groups, palettes, gradient presets, input
│                                 # controllers, audio inputs, DMX inputs) —
│                                 # separate from project. adapt_to_machine.
├── paths.rs                      # data_file: where settings/setup/project live.
├── net/                          # Network foundation, off by default: HTTP server,
│                                 # mDNS, UI bridge, peers, client, and net/web/
│                                 # (the Desk in a browser; page in web/desk.html) and
│                                 # net/layer/ (remote layers between instances)
│                                 # (section 3h).
├── update.rs, version.rs         # Self-update and version stamping.
└── config.rs                     # AppConfig (settings.json).
```

### The window

Menu bar (File, Edit, View, Help; version on the right). Undo/Redo is one pair
that acts on whichever of project and setup changed last (`app/undo.rs`);
Edit also has Preferences (`app/preferences.rs`, the settings in
`settings.json`); Help lists the keyboard shortcuts (`app/shortcuts.rs`). Left: the "Add Nodes" panel with its second tab "Outline" (search, node types by
category, macros; an entry is clicked or dragged onto the canvas). Centre: the canvas.
Right: the inspector (Show/Auto/Hide), with the snapshot panel under it when one
node is selected. Bottom: the status bar (Blackout, Bypass, missing hardware +
Rescan, Latency, update notice, perf gauges, zoom). Floating windows: **Setup**
(View menu; a sidebar of pages under three areas, drawn by
`show_setup_pages` in `app/panels.rs`: Start, then **Devices** (DMX outputs,
Audio inputs, Controllers, DMX inputs, MQTT), **Rig** (Fixture types, Fixtures,
Groups) and **Library** (Palettes with the palette groups, Gradients);
`SETUP_AREAS` holds titles and the one-sentence purpose of each page; all
pages built from `widgets/setup_ui.rs`; the device pages show live feedback,
see "Device status" below) and **DMX Monitor** (View menu). All of this is in `app/frame.rs`
(`update_frame`) and `app/panels.rs`. **Vocabulary**: the UI says *fixture*
for an `Object`, *fixture type* for a `Fixture` and *DMX output* (or just
output) for an interface (`interface_id`, `InterfaceManager`); *Controllers*
for input controllers, *Palettes* and *Gradients* for the library pages. The
code, the files and the node and port names keep the old words, and the
`setup_tab` value in `settings.json` keeps its old names (`Interfaces`,
`Objects`, ...; an unknown one opens Start). The **Start** page
(`app/setup_start.rs`) is a five-step checklist from nothing to light; its
done-logic is pure (`facts_of`, `done`) and the two graph steps come from
`NodeGraph::light_path`. The window opens on Start while the setup has no
output and no fixture. The setup is written to `setup.json` about 2 s after any change (`SETUP_SAVE_DELAY`), on exit, on Ctrl+S and on
import; the project only when saved.

---

## 3. Concepts that are hard to infer from code

### Port types (`engine::types::PortType`)
- `Logic` (yellow), `Phase` (purple), `Untyped` (red), `Any` (gray, accepts
  anything), `Color` (cyan, 3 channels), `Position` (greenish, 2 channels; the XY Pad outputs one and a Position input's port menu offers it),
  `Palette` (warm white, 12 channels = 4×RGB), `Gradient` (turquoise, 40
  channels = 8 stops × (r,g,b,a,position); stops with alpha < 0 are unused).
- Colors for ports come from `theme::TYPE_*`; never put inline `Color32`s in
  widgets, add a constant to `theme.rs` instead.
- `Any` ports render as a **white ring** with no fill. `Any.compatible_with(*)`
  is always true. Use `Any` for "neutral / not yet decided" states.

### Palette
- A **palette is a set of 4 colors** (Primary/Secondary/Third/Fourth).
- The data type is `ColorPalette` (struct, in `objects/color_palette.rs`).
- The signal type is `PortType::Palette` carrying 12 floats (4 × RGB).
- A `ColorPaletteGroup` is a collection of palettes. The PaletteSelect node
  picks one palette from a group by indices.
- Throughout the codebase, "palette" — never "stack". The rename is complete
  including JSON files. There are NO backward-compat aliases anymore.

### Groups & strip layout
- `Group { object_ids: Vec<u32>, strip_layout: Vec<StripLayout> }`.
- `StripLayout { object_id, logical_start: f32, logical_end: f32 }` defines
  where a strip's first/last LED maps onto the group's normalized 0..1 axis.
  `end < start` means the strip is reversed.
- A non-strip fixture with a colour, or with only a dimmer, is one point to
  the effects (`Geometry::is_point`); a dimmer gets the brightest of the
  colour's r, g, b (`hub::write_object`, which picks strip, colour or dimmer
  by what the object has).
- For these fixtures in a group, the **Effect Stack** computes
  implicit positions from `i / (n-1)` based on order in `object_ids`; the
  member list has up/down arrows to reorder.
- The group editor's picture (`group_space.rs`) is the main editor and takes
  its items from `Geometry::target_specs` / `Geometry::heights`, the same
  functions the Effect Stack uses, so it shows what the effects see. A member
  strip without a `strip_layout` entry spans the whole axis at an automatic
  height (`target_specs` adds it); the entry is made on the first edit. Gestures: click selects (its
  numbers appear in a row under the picture), drag the body to move (x and y,
  which makes the height explicit), drag an end to change start or end (past
  the other end reverses the strip), drag a fixture. Drags snap to 0, 0.5, 1
  and to the other items; Shift drags freely. "Spread evenly" places the
  fixtures by member order, "Swap X / Y" exchanges each fixture's x and y (a
  row becomes a column; strips stay), "Reset layout" goes back to automatic. A group's
  header reads e.g. "6 strips, 948 LEDs".

### Gradient
- `PortType::Gradient` carries `GRADIENT_STOP_COUNT` (8) stops. Convert with
  `Gradient::from_channels` / `sample_with_alpha` in `color/gradient.rs`.
- Sources: the Gradient Source node (can load a `GradientPreset` from
  `SetupFile::gradient_presets`; presets are copied, not linked) and Palette
  to Gradient.
- Palettes and gradients are bundles of floats and can be taken apart and
  rebuilt with Palette to Colors, Colors to Palette, Gradient to Colors and
  Colors to Gradient (`math/color_reshape.rs`; the gradient pair exposes 2-8
  stops of color, position and alpha, and unwired positions spread evenly).
  Color to Components / Components to Color deal with a single color (RGB, HSV,
  RGBW, CMY). Node names follow "X to Y" so that they read as data flow.
- Effects take a gradient as their colour input (`Effect` nodes below). The
  former Group Output and Group Output Preview nodes are gone; a Bar with
  Position and Width promoted to inputs does the same, and a stack shows the
  picture.

### Effects, stacks and outputs (`engine/effects/`, `widgets/nodes/output/`)
- An **effect** is a small node (Fill, Bar, Wave Loop, Ripple Burst, Spark Burst, Comet Burst, Flash Burst, Chase Loop, ...) with control
  inputs and no outputs. It picks an **Effect Stack** by name in its inspector,
  renders its own pixel layer about 60 times a second and hands it to the
  `EffectHub`. The stack blends its linked effects' layers in the order of its
  list (top first) and publishes one image. Effects never write to the
  objects, so they cannot fight over them.
- Stacks form a **tree** and only compose. A stack picks where it is sent
  ("Send to", `StackConfig::parent`): another stack, where it appears in the
  list with the same blend, opacity, mute and solo as an effect (its own
  `amount` input scales it too), or an **Output**. It takes its geometry from
  there, one frame per level; sent nowhere (or to a missing name) it publishes
  nothing, marks its children unwanted and says "not sent anywhere". A loop is
  broken by the graph (`break_stack_link`).
- The **Output** node (`engine/effects/output.rs`,
  `widgets/nodes/output/output_node.rs`, category Output) is the only way to
  the fixtures. It shows **one source**, a stack or an effect: the graph hands
  it everything sent to its name (`OutputNodeConfig::senders`) and it shows the
  lowest node id, naming the others as ignored; the pickers offer an output
  only while nothing is sent to it. It owns the layout and publishes it under
  its name. `OutputTarget`: `Groups`, `Fixtures` (picked objects, laid out by
  `Geometry::target_specs` on a temporary group) or `Network` (groups for the
  shape; `flatten` skips it and `net::layer::sender` streams it under the
  output's name). Input `amount`, param `White`. `EffectHub::flatten` lays the
  outputs on each other in ascending `priority`, node id breaking ties, each
  with its `OutputMode` (`Override` weighted by pixel alpha times amounts, so
  transparent parts show what is below; `Htp` = Max; `Add`). It reads the
  source's image directly, so an output adds no frame of latency. Outputs that
  share fixtures say "also written by"; that is legitimate.
- Stacks and outputs share **one namespace** (both are sent to by name): paste
  numbers a taken name and repoints what was copied along, the name field
  refuses a taken one and renames are followed (`link_name_field`,
  `take_stack_rename`).
- A stack has a **mode**. *Layers* blends its children bottom to top. *Scenes*
  shows one child at a time (the first in the list is scene 0): the `scene`
  input picks it (`StackConfig::scene_input`: `Number`, or `Unit` = 0..1 spread
  over however many scenes there are, `scene_asked`); with no wire there the
  scene picked by hand shows: one `Press` hand control per scene ("scene N",
  so mappable, buttons in the web Desk, and the play button of a list row goes
  through `pending_hand` too). The pick is the engine's (`picked`, saved as the
  running-state key `scene`, not part of `StackConfig`). When it changes the stack fades from the old scene to the
  new one by the `fade` phase input (easing: put a Transition node in front of
  it; no `fade` wire means a cut). `fade` is ignored for `FADE_SETTLE_TICKS`
  after a change because the node producing it restarts a tick or two later.
  Children are blended with amount `w_k / (w_1 + ... + w_k)` bottom to top,
  which gives an exact crossfade without a dip (`compose_scenes`).
- **Not rendering what nobody sees**: every stack, each frame, says of each
  child whether it shows it (not when muted, solo-excluded, at zero opacity or
  amount, or in a scene that is not on or being faded to) with
  `HubState::judge`. A child is unwanted (`is_unwanted`) only when no judge
  shows it, since two stacks of one name list the same children. Such effects
  skip `render` (they still count triggers); an unwanted stack
  publishes no image and passes the verdict down. Mute is the one reason set
  by hand, so the stack also records it (`HubState::set_muted`, cleared with
  the verdict) and the muted effect or stack says "muted in <stack>"
  (`EffectDisplay::muted`, `StackDisplay::muted`). A stack whose children have
  not drawn their first image yet publishes nothing (for up to
  `READY_PATIENCE` frames), and a scenes stack keeps showing the last scene
  meanwhile, so a cut never flashes black.
- Stacks and outputs share one namespace. A project from before that was
  checked can hold two of one name: each says so (`set_name_clash`), and
  renaming one leaves what is sent to the name with the other.
- Names: a **Burst** is spawned by a trigger and lives for a while (ripple,
  comet); a **Loop** is a function of a phase (wave, chase). Fill and Bar take
  no phase and carry no suffix. Not "voices".
- To add an effect: implement `EffectKind` (ports, params, `update` for state,
  `render`) in `engine/effects/`, give it an `EffectSpec` in
  `widgets/nodes/output/effect.rs`, add its entry to `node_table()`.
  Parameters are `ParamDef`s, so any of them can be promoted to an input.
  Triggers are edge-counted in `write_input` at the full tick rate (a 1 ms pulse
  is not lost); rendering is gated to `RENDER_HZ`.
- Link by **name**, like portals, so copy/paste and macros keep working. The
  graph (`reconcile_effect_stacks`) hands each stack the effects and stacks
  that point at it every frame, follows renames and publishes the names and
  the tree (`StackRegistry`) for the pickers. The
  stack stores order, blend, opacity, mute and solo per effect; linked nodes
  share an accent colour (`theme::link_color`) and are highlighted together via
  `NodeWidget::link_key`.
- An effect can be given a **name** in its inspector (saved as `name` next to
  `stack` in its data); it is the node's title and what its stack's list
  shows. Without one the type name stands. In the list a layer is selected by
  a click anywhere on its row or on its drag handle and is framed in
  `SEM_PRIMARY`; its blend and opacity are in the stack's inspector.
- Positions: `Geometry::position` gives (x, y), both 0..1 in the group's space
  (y from the top). A strip's `StripLayout::y` and a fixture's
  `FixturePlacement` (x, y) are set by hand in the group editor's "Space"
  picture (the main editor of a group); without them strips fall into rows by their spans (the shelf's
  halves that touch share a row) and fixtures spread along the axis on the
  middle line. `Geometry::rows` ranks the heights for the stack preview.
  Wave Loop, Chase Loop and Comet Burst share `effects/direction.rs`
  (`Travel`: Right, Left, Outward, Inward, Down, Up, and Angle with an `Angle`
  setting in degrees, 0 right and 90 down, scaled so a diagonal runs corner to
  corner; `EffectWidget::hidden_param_indices` hides Angle for the others).
  Ripple Burst has `Origin` and `Origin height`; Fill has a Direction
  (Horizontal, Vertical, Radial). Settings are saved by index, so a new one is
  appended after `amount` and needs no migrate step. Still 2D; 3D is not planned.
- The Effect Stack inspector shows a "Stack tree" (`StackRegistry::tree`, the
  outputs as its tops) with this stack marked, since the sending is by name and
  not visible as wires.
- **The stack node is its picture plus a list, with a splitter.** The body is cut
  by hand (`split_layout` in `effect_stack.rs`): picture, a thin handle, list.
  The user pulls the handle; the height of the *list* is what is stored
  (`StackConfig::list_height` on the canvas, `surface_list_height` in a Desk
  item or front-panel cell, unzoomed px, `None` = default), so the picture takes
  all the rest and grows when the node does, its rows sharing the height 3:1
  with their gaps. Defaults: canvas = list at its natural height, surface = no
  list (the picture is the point; a grip at the bottom edge shows the handle).
  Two values because one would make the views fight. A list given less than one
  row is not drawn; double-click on the handle resets. The widget knows it is on
  a surface through `NodeWidget::set_surface`, called by `draw_cell` around
  `show_content`. Both keys are plain config with a serde default, so old files
  need no `src/migrate/` step (only changed port or param order, names and
  types do).

### Subgraph (`engine/nodes/meta/subgraph.rs`)
- Acts like a "module" with its own inner graph and configurable input/output
  ports. Double-click (or "Open" button) to navigate in. Double-click empty
  canvas inside to navigate out.
- Inside, two **bridge pseudo-nodes** appear: `GraphInputWidget` / `GraphOutputWidget`
  (NodeIds `u64::MAX-1` and `u64::MAX`). Connections to/from them are saved
  along with all inner connections.
- `EngineCommand::SubgraphInnerCommand { subgraph_path, command }` routes
  inner mutations to the right subgraph, to any depth
  (`SubgraphProcessNode::apply_inner_cmd_at_path` recurses along the path;
  `MAX_SUBGRAPH_NEST_DEPTH` = 32 is only a guard).
- The subgraph's node shows the Value and LED Displays inside it
  (`inner_value_displays`), so they can be read without opening it.
- "Move selection into subgraph" right-click action analyzes cut wires,
  deduplicates by source port, creates a new Subgraph + bridge connections,
  preserves params via `pending_params`/`pending_config`.

### Mode auto-detection pattern
- Nodes that work across multiple types (Color to Components, Components to
  Color, Color Display, Color Modifier, Transition, Scope, Multiplexer,
  Demultiplexer, Port Hub, Sample & Hold, Tick Delay, Smoothing) used to have a
  "mode" dropdown forcing the user to pick. The setting that picks the signal
  type is called **"Type"** (Auto / Number / Logic / Phase / Color ...; a plain
  number is "Number" to the user, `PortType::Untyped` in code); "Mode" is for
  other choices. Hold/delay/smooth nodes share `transport/signal_type.rs`.
- The convention: default `Mode = Neutral`, ports are `Any` (white ring),
  process is no-op. On the **first wire** attached to either side, the widget
  infers the mode and pushes it to the engine via `pending_params`.
- Wired up by the trait callbacks `on_ui_connect(input_port, source_type)`
  and `on_ui_output_connect(output_port, dest_type)`. Both are called by
  `graph.rs::add_connection`.
- Inspector still has the dropdown so the user can manually force/reset to
  Auto. When they switch modes, the new `cleanup_stale_connections` (which
  also checks **type compatibility**, not just port-index range) drops any
  wires whose types no longer match — so a manual Auto reset disconnects
  everything cleanly.
- See Color to Components / Components to Color as the canonical example. Scope was the original
  inspiration but only auto-detects on the input side.

### LED layouts: colour channels and LED strips
- One description for both: `PixelFormat { channels: Vec<PixelChannel>, white: WhiteMode }`.
  `ChannelKind::LedStrip { count, format }` uses it for every pixel and
  `ColorMode::Leds(PixelFormat)` for a single-colour fixture (`Cmy` and `Hs`
  are the other colour modes). A layout is any sequence of 1-8 of `Red`,
  `Green`, `Blue`, `White { temperature_k }` (repeats and gaps allowed: a lamp
  with only W W is legal; a missing letter is simply not written). Presets:
  `PixelFormat::rgb()`, `grb()`, `rgbw(t)`, `grbw(t)`, `grbww(t1, t2)`,
  `rgbww(warm, cold)`. `PixelFormat::encode` turns one colour into the bytes of
  one pixel for both kinds; `from_letters` is the parser behind the editor's
  "GRBWW" text field (a W keeps the temperature of the W at its place).
- `WhiteMode` says what the Ws do. `Blend`: the whites take over the part of
  the colour they make and R, G, B are reduced by it (`rgb_to_rgbw` for one
  white). `Add`: R, G, B unchanged, white on top. `Separate`: R, G, B unchanged
  and every W gets the fixture's own white level. `Brightness`: R, G, B
  unchanged and every W gets the largest of r, g, b (for a lamp that is one
  white only, layout "W": the preset "W (one white only)" sets it; the same
  rule a dimmer-only fixture follows). Several whites go through
  `color::temperature::split_whites`: equal temperatures share a level and are
  subtracted once, different ones greedily (the one that takes most first).
- The separate level is the **White** param of the Output (param 0, a normal
  param: promote, snapshot, pin to the Desk), written by `EffectHub::flatten`
  into `Channel::white_level`, which is `#[serde(skip)]` live state; of two
  outputs on one object the one on top wins. Objects keep it through
  `Object::sync_with_fixture`.
- Fixture editor (`widgets/fixture_list.rs`, `show_layout`): letters field,
  Preset menu, one Kelvin drag per W, and a "White" mode dropdown when the
  layout has a W.
- The setup file got schema version 2 for this (`migrate/setup.rs`): old "Rgb" and
  "Rgbw" colour channels became `Leds` layouts with `Blend`, and every strip
  format got `"white": "Add"`. The new field has no serde default; the step is
  what makes old files valid.

### Device status in the Setup pages
- Each device row proves that the hardware works. Building blocks in
  `setup_ui.rs`: `level_meter` (+ `meter_levels`, a `MeterState` kept in egui
  memory: bar falls back, peak held 1 s, dB scale over 60 dB), `activity_light`
  (`light_intensity`: full at the event, gone after 0.5 s), `counter_rate`
  (`RateTracker`, windows of 0.5 s), shown in `ItemHeader::live`
  (`Live::Meter` / `Live::Activity`).
- Sources: **Interfaces**: `dmx_io::InterfaceStats` per interface (atomics: send
  passes, universes of the last pass, failing flag; the error text is stored only
  when it changes), written by `DmxOutputManager::tick` once per interface and
  pass, published in `DmxSharedState::interface_stats`; `interface_errors` holds
  interfaces that could not be built (set by `sync_interfaces` on the UI
  thread). The Output column words it (`output_state`: Sending / Idle with a
  reason / Error). **Audio inputs**: the analyzer worker thread stores the
  largest sample of each chunk with `fetch_max` in `AnalyzerWorker::peak`
  (`AudioInputRuntime::peak`), the UI `swap`s it to 0 each frame
  (`take_peak`); present with no analyzer too. **Input controllers**:
  `ControllerRuntime::last_event`, stamped by `log_event` for every message of
  MIDI and X1 sessions. **DMX inputs**: `Universe::last_rx` and `rate`.
- `show_setup_tabs` asks for a repaint every 50 ms while one of these four tabs
  is shown (the app otherwise idles at `idle_repaint_hz`).

### DMX monitor
- Has a separate **interface** dropdown and **universe** number picker.
  Selecting any (interface, universe) registers it as a `test_universe` in
  shared state, so the engine ensures it exists on that interface — this lets
  you Ctrl+drag overrides on a wire without first setting up fixtures/objects.
- Two views (toggle at the top). **Channels** is the grid of one universe.
  **Fixtures** lists every object with a cell per DMX byte it sends (named R,
  G, B, W1, Pan, ...; same override gestures), and for colours the colour asked
  for next to what the bytes add up to (`PixelFormat::decode`, whites in the
  tint of their temperature), which is how a wrong white is found. A strip is
  a two-row picture (asked for / sent) and the bytes of the pixel clicked.
  It reads the bytes from the shared DMX state, so overrides show, and the
  asked-for values from the object store.
  Besides single bytes it controls whole values: a colour picker per colour
  channel and per strip (every pixel), a slider for a dimmer, Pan/Tilt drags
  (coarse and fine bytes together). They set byte overrides through
  `identify::encode_value`, which runs `Channel::write_dmx` (the live encoder: white
  modes, the Separate white level, 16 bit), so a wrong white is found by asking
  for a known colour. A channel with an overridden byte shows its name in the
  override colour and a Release button; each object has one for all its bytes.
  "Clear overrides" (Channels view) clears the shown universe, "Clear all
  universes" (both views) every one. Overrides outlive the window, so the
  status bar says "N DMX channels overridden" with a Release button while any
  byte is overridden by hand (`Identify::manual_overrides`, which leaves out
  identify's own bytes; `release_manual_overrides`).
- The Channels grid has an "Objects" checkbox (`overlay_marks`): a frame in
  the object's colour around its channels and, along the bottom of every group
  of channels that make one value, that value: the colour sent (per pixel on
  a strip), a dimmer's grey, a marker for pan and for tilt (coarse + fine
  together). The header names the hovered channel (object / channel / byte).

### Fixtures page: conflicts, universe map, Identify
- `patch::conflicts` lists, per object, the objects on the same interface +
  net/subnet/universe whose channels intersect (interface 0 objects among
  themselves) and the channels past 512 that are cut off. The table shows such
  an object's Ch cell in `SEM_DANGER` with the reason on hover, and one line
  above the table counts them.
- The **universe map** (`widgets/universe_map.rs`, collapsible, between the
  table and Add fixtures) has one bar per used (interface, universe), each a
  single rect painted by hand. A block is an object in the colour the DMX
  monitor's overlay uses (`theme::link_color(name)`); overlaps are filled in
  `SEM_DANGER`. A click selects (the table's selection; Ctrl toggles, Shift
  ranges), a drag changes the start channel (whole channels, snaps to a
  neighbour's end or start within a few pixels, a selected group in the same
  universe moves together, never past 1..=512). The pending Add shows as ghost
  blocks (`AddForm::preview`, set while the form is drawn, so it is a frame
  late; a repaint is requested when it changes). Geometry is pure functions at
  the top of the file, tested.
- **Identify** (`widgets/identify.rs`, `setup_ui::identify_toggle`): a toggle.
  One click turns it on and it stays on, a click on the same button turns it
  off, a click on another switches to that. What is lit is a `Target` (Fixture,
  Selection = the ticked ids sorted, Group, Member{group, object}); a button is
  lit when `Identify::is_on(&target)`. `Identify::update(shared, objects,
  groups)` runs every frame from `update_frame`, also with the Setup window
  closed: it resolves the target (`resolve`; a group follows its members),
  keeps the fixtures that are sent somewhere (`ids()`, also what rows, the
  universe map and the Space picture mark) and overrides their bytes to full
  (colours white through `Channel::write_dmx` with the white level at 1.0,
  dimmers 1.0, every strip pixel white; pan/tilt and raw untouched) in
  `DmxSharedState::universes[..].overrides` on the UI thread; the engine's DMX
  tick merges them as it does any override. It remembers per byte what
  override was there before and restores that, so a monitor override survives;
  bytes no longer wanted (an address moved, a member removed) go back at once.
  `stop()` only clears the target; the next `update` hands the bytes back.
  It ends on Stop (the banner at the top of every Setup page, the lit
  "Identify" button of the status bar, Esc while the Setup window is on top and
  nothing else wants Esc), when what it names is deleted or none of it is sent
  any more, on `apply_setup` (import, undo of the setup), on loading a project
  and at exit. It does not end when the Setup window is closed or another page
  is shown. An object with no interface is not identified (a group counts only
  the rest); Blackout and Bypass still win, and the banner says so.

### Portals (`engine/nodes/meta/portal.rs`)
- Wireless connections matched by name, two nodes: **Portal Send** (inputs; one
  per name; the ports are defined on it) and **Portal Receive** (the same ports
  as outputs; any number per name). Adding either from a menu, quick add or the
  panel asks for the name first (`PortalPrompt` in `graph.rs`): a Send needs an
  unused name, a Receive picks an existing Send, because a portal without a
  name does nothing. A second Send with a taken name is refused by the registry
  (`PortalEntry::owner`) and flagged on the node. Duplicating a Send numbers
  its name; a Receive keeps its binding.

### Macros (`macros/`)
- A `.lbm` file is a subgraph's inner `ProjectFile` plus metadata, stored in
  `~/.local/share/lightbeat/macros/<group>/.../<name>.lbm`. Instantiating one
  creates a locked Subgraph with remapped `NodeId`s.

### Hardware / IO
- **Audio Input** nodes read analyzer outputs produced on separate threads by
  `audio::manager`; configuration lives in `SetupFile::audio_inputs`.
  Analyzers (`audio/analyzers/`): Beat clock, Peak level, Envelope, Spectrum
  (8 octave bands), Drums (kick/snare/hat triggers), Brightness, Build-up and
  drop, Signal present, Loudness (LUFS), Key. Audio reaches them as mono.
  A trigger output is declared in `AnalyzerKind::trigger_outputs` and driven by
  the analyzer's `trigger_counts` (monotonic counters, edge-detected in the
  engine node), never by its output value. Output order is a saved-wire
  contract. New analyzers use `handle_for` for params and `RollingFft` for
  spectra; the synthetic tracks in `beat_bench` (`generated`) serve as test
  audio. Known limits: Drums' kick also fires on sustained notes in the 30-120 Hz
  band; Key needs several seconds of tonal material.
- **Network audio** (`audio/network/`, backend `AudioBackendKind::Network`,
  unix only): Dante *multicast* flows and AES67 RTP (L16/L24) as an audio
  input, for analysis only: no PTP, no playout buffer, all channels mixed to
  mono. No Dante unicast (needs the control protocol). The device name is a
  stream name (`Dante: <device> / flow <id> (N ch)`, `AES67: <session>`;
  `discovery::match_name` tolerates a changed channel count) or a typed
  address (`address.rs`, `dante://`, `aes67://`). `discovery` is one thread,
  started by the first listing and never stopped (SAP on 9875, and our own
  mDNS in `mdns.rs`, not `mdns-sd`: a socket on 5353 that reads the PTR and
  TXT records of every response passing by and asks its own questions out of
  every interface). Dante flows are found as a receiver finds them (learned
  from Inferno's behaviour): browse `_netaudio-bund` and `_netaudio-chan`,
  ask for the TXT of every name heard, and for the flow a channel names with
  `b.<flow id>=<position>` ask `<flow id>@<device>._netaudio-bund._udp.local`
  directly. The flow's TXT has everything (`a.0`, `p.0`, `nchan`, `enc` or
  `en`, numbers also as `0x..`; `rate` falls back to a channel's, then 48000),
  so SRV and A records are never needed. Records are asked for again after
  60 s and dropped after 200 s without an answer. Only inputs on this backend
  make the manager list it. `stream.rs` is one thread per open input (10 ms read timeout,
  chunks of ~5 ms or the buffer size, group re-joined every 60 s on every
  interface, identical datagrams dropped since two NICs deliver twice); it
  feeds `dispatch_samples` like the other backends and dropping the
  `InputStream` joins it. A multicast socket binds the group address, because
  all Dante flows share port 4321. `AudioInputManager::poll_network` (every
  frame) sets Connected / Waiting from the packets and opens or reopens streams
  as announcements come and change. The Dante code is written from wire facts
  only (netaudio, public domain; the bundle TXT keys from reading Inferno,
  GPL-3: **never copy code from it**, the licence is incompatible). Discovery
  and the packet layout were checked once against one real Dante device;
  nothing has run against AES67 hardware.
- **Input Controller** nodes read a persistent virtual controller
  (`SetupFile::input_controllers`). Missing hardware just emits 0s until a
  rescan finds it (see below; there is no timer). Binding modes (`InputBindingMode`: Value / Button /
  TriggerOnPress / TriggerOnRelease) are set per input on the Controllers
  page and applied in the engine node. A CC or a velocity note does not say
  whether a button or a fader sends it, so the mode decides:
  `LearnedInput::is_button()` (a binary source, or any mode but Value) makes
  the output Logic, the LED input `Any` and the input binary to the mappings.
  The built-in layouts mark their buttons (all of the Launchpad S; setup
  schema 3 did it for existing files). The inputs table has a selection
  column (`setup_ui::RowSelection`, kept in egui memory: header = all or none,
  Shift+click = range): Mode, FB and Delete on a ticked row act on every
  ticked row (`targets`), Mode only on those the mode fits. Use it for bulk
  edits in other tables whose rows live in a hub.
- **MIDI Input / MIDI Output** nodes are the self-contained alternative to a
  setup-level MIDI controller: the device and the list of controls are the
  node's own and saved with the project (`MidiInputConfig`, `MidiOutputConfig`
  as the node's `save_data`). `midi_io::MidiHub` has a worker thread that
  opens the devices nodes ask for, keeps the latest state and counters of each
  control (so a press is never missed between ticks) and sends queued bytes;
  devices are looked up on start, on a device change and on Rescan, never on a
  timer. An input entry is learned by pressing Learn and moving a control
  (`learn_from`) and has a mode (value, relative encoder, gate, velocity,
  trigger on press/release). An output entry is a message (CC, note, pitch
  bend) you set by hand or copy from a MIDI Input entry; only wired inputs are
  sent, only on change. Removing an entry from the middle moves the wires after
  it via `NodeWidget::take_removed_port` and `NodeGraph::remap_removed_ports`.
- **DMX Input** (Art-Net from another lighting desk, e.g. Chamsys): a *DMX
  input* in the setup (`SetupFile::dmx_inputs`, page "DMX inputs") lists the
  universes (15-bit port addresses, shown as net.sub.universe) a desk sends us.
  `dmx_input::DmxInputHub` (worker in `dmx_input/artnet.rs`) listens on UDP 6454
  (SO_REUSEPORT, so other Art-Net software can share the port; only open while an
  enabled input has a universe), keeps the latest frame of each universe, and
  announces LightBeat as an Art-Net node: it answers ArtPoll and announces on
  setup changes with ArtPollReply packets that list the universes as *output*
  ports (to Art-Net a receiver is an output), 4 per reply, one bind index each.
  The DMX Input node has a list of typed **outputs** (inspector "Add output":
  Value, Color, Position, Gate, Trigger, Selector), each made of **sources**: a
  channel (any universe of the input) plus an optional fine channel for 16 bit,
  invert and an input range. Colour is RGB or HSV (+ optional dimmer). Gate has
  hysteresis (high above X, low below Y), Trigger pulses on the rising crossing,
  Selector outputs the number of the range the value falls in. Learn picks the
  lowest channel that moved on the desk. Values hold when the desk goes quiet;
  `connected` is high while a universe has had a packet in the last 5 s.
  sACN input would be another `DmxInputKind` feeding the same hub.
- **MQTT** (switches and sensors from a broker such as Mosquitto; ESPHome and
  Home Assistant speak it): a *connection* in the setup (`SetupFile::mqtt`,
  `mqtt::MqttConnection { id, name, enabled, host, port, username, password,
  client_id, learn_filter, topics }`, page "MQTT") with *topics* (`MqttTopic {
  id, name, topic, value: { path }, binary, min, max }`). The password is kept
  in clear text in `setup.json` and so in an exported setup (`setup::export_to`
  writes the whole `SetupFile`); the page says so. No TLS. Like the DMX input
  hub, `mqtt::MqttHub` is the source of truth for the list (`set_connections`,
  `export`), `current_setup` reads it back. `set_connections` starts one worker
  thread per enabled connection with a host (`client::run`) and ends it (the
  slot's generation changes) when host, port, login, client id or the enabled
  switch changes; topics and names are read live. No async runtime: `packet.rs`
  is our own MQTT 3.1.1 codec (CONNECT, SUBSCRIBE, UNSUBSCRIBE, PUBLISH at QoS 0,
  PINGREQ, DISCONNECT; `Reader` collects split reads and skips a packet over
  `MAX_PACKET`), the worker reconnects after 2 s doubling to 30 s (a timer is
  right for a network, unlike USB), pings at half the 30 s keep-alive. A payload
  becomes a number in `payload::read_payload` (plain number, or words ON/OFF/
  open/closed/... as 1 and 0, or JSON at a key path); `to_unit` puts it between
  min and max; a topic whose payloads are words is `binary`. Per topic the hub
  keeps the value, raw text, a `changes` counter and `presses` / `releases`
  (crossings of one half), so a tap shorter than a tick is never lost. **A
  PUBLISH with the RETAIN flag is state, not an event** (the broker sets it only
  on what it hands over at subscribe time): it sets the value but moves no
  counter and makes no `Event`. The learn filter (`#` by default) is only
  subscribed while somebody asks (`MqttHub::watch`, lingers 2 s, asked every
  frame by the page's Browse and Learn topic and by a mapping Learn); what it
  hears is in `seen()` and, when new, in the event log (`events_since`).
  `adopt` turns such an event into a topic of its connection (name from the last
  levels, kind from the words, range from `guess_range`), after
  `LEARN_SETTLE` = 300 ms from the broker's SUBACK (`filter_ready`). Publishing:
  `publish` queues for the worker, dropped while the connection is down.
  Nodes: **MQTT Input** (`io/mqtt_input.rs`: connection, entries `{ id, name,
  topic id, mode Value / Gate / TriggerPress / TriggerRelease }`, triggers from
  the counters) and **MQTT Output** (`io/mqtt_output.rs`: entries `{ topic,
  format Unit / Scaled / OnOff, min, max, retain }`, only wired inputs, only on a
  changed payload, at most 20 messages a second per entry, `step(now)` is the
  testable core, all sent again when `session` changes). Both have the leading
  `connected` and `max_lanes() == 1`. The integration test is a fake broker on
  an ephemeral port in `mqtt/client.rs`; nothing here has run against a real
  Mosquitto.
- **Finding Art-Net nodes**: the setup's DMX outputs page lists the nodes on
  the network under "Found on the network", each with "Add interface" (an
  Art-Net interface sending straight to that address). The hub's socket does
  it, since ArtPollReply goes to port 6454 of the asker: while the tab is on
  screen it calls `DmxInputHub::discover()` every frame, the worker then
  broadcasts an ArtPoll every 2.5 s and keeps the replies for 10 s
  (`found_nodes`). Replies are read by offset (`parse_poll_reply`) because
  devices send them in several lengths. Nothing is polled when the tab is not
  shown.
- Every hardware node (Input Controller, Audio Input, MIDI Input, MIDI Output,
  DMX Input, MQTT Input, MQTT Output, Launchpad S, Push 1, X1) has a leading **`connected`** Logic
  output (port 0): high while the device has a live session. Build layouts
  with `io::status::with_status_port`; find the controller with
  `io::status::bind_controller`, and the widgets of Launchpad, Push 1 and X1
  share `widgets/nodes/io/controller_binding.rs`. The Link Clock has none (it
  has `bpm` and `peers`).
- **A push button is a Logic output** on every controller node: the Launchpad
  S's pads, side and top buttons and its `pads` bus (it does not sense
  velocity; any value above 0 is down), the X1's buttons, the Push 1's
  buttons, a learned binary input of the Input Controller. Only a pad that
  senses how hard it is hit keeps a number next to it (Push 1 `pad vel`). The
  X1's LED inputs are `Any`, so a state or a level lights them. The Toggle
  Bank's triggers are `Any` too (an edge is a rise past one half) and its
  "Output type" (Logic / Number) types `bus` and the outs.
- **An endless encoder that wraps is a Phase port**: the X1's four encoders
  (X1 node, and a learned X1 encoder on the Input Controller node:
  `InputSource::wraps`, `port_type_for`), which is what the Phase Accumulator's
  `in` takes. MIDI relative encoders (Push 1 `enc val`, a BCF, the MIDI Input
  node's "Relative encoder") are added up and stop at 0 and 1, so they are
  numbers.
- **Format changes go through `src/migrate/`.** Every kind of file has a
  `Schema` (`migrate/project.rs`, `migrate/setup.rs`): a version number and
  an ordered list of steps, each rewriting the JSON of one version into the
  next. Files are upgraded as plain JSON when they are read, before they are
  parsed, so `load_graph`, the nodes and the widgets only know the current
  format: never add loading code for an older one anywhere else. A project
  level needs a step when an existing node type changes its port order (wires
  are saved by index), its param order, its type name, or the name of a
  setting (promoted inputs and snapshots go by name), or when a node type is
  replaced by another. Append a `Step` (the version is the step count, so
  `PROJECT_VERSION` follows by itself), write it against the JSON as it was,
  with literal names and lists and no calls into today's node code, and add a
  test next to it. Steps stay for good. Each level of a project (inner
  subgraphs, a macro's graph) carries its own version and is upgraded on its
  own. Only upwards: a file from a newer build is refused with a message.
- An older project or `setup.json` is converted on disk when it is opened:
  the original is first copied to `<name>.v<old version>.json` next to it
  (never overwriting a different backup), then the file is rewritten, and a
  "Files" notice says so (`Schema::load_file`, `report_migration`). Without
  the backup the file is left alone. Macros, imported setups and the autosave
  are upgraded in memory only (`Schema::parse`). `settings.json` has no
  schema; its fields default.
- Missing hardware is looked for on setup load, on edits and on the
  status-bar **Rescan** button, never on a timer (USB/ALSA enumeration is
  slow and prints to stderr every time). Missing controllers/inputs show as
  `Waiting` and are listed in the status bar.
- Launchpad, Push 1 and X1 have dedicated nodes (`io/`); X1 code is in
  `input_controller/x1/`. The X1 is USB (libusb), not MIDI: on Linux it needs the udev rule in
  `contrib/70-lightbeat-x1.rules`, and a failed open prints the reason once.

### Platforms, files and releases
- Files (`settings.json`, `setup.json`, the default `project.json`, the
  crash-recovery autosave) are found through `paths::data_file`: the working
  directory when it already has one of them (running from a checkout),
  otherwise `~/.config/lightbeat` (Linux) or `~/Library/Application Support/
  LightBeat` (macOS); `LIGHTBEAT_HOME` overrides. Never open them with a bare
  relative path. The macro library is still `~/.local/share/lightbeat/macros`
  on both systems.
- The JACK backend is optional: libjack is loaded on first use and the
  binding panics when it is missing, so `JackBackend::installed()` guards
  every call (a Mac has no JACK). The X1 uses libusb bulk transfers through
  `rusb`; releases are built with `--features vendored-usb` so libusb is
  linked in. `set_auto_detach_kernel_driver` is a no-op on macOS.
- CI (`.github/workflows/`): `ci.yml` tests on Linux and macOS; `beta.yml`
  builds both, packages them (`contrib/package-linux.sh`,
  `contrib/package-macos.sh`) and publishes the rolling `beta` pre-release on
  every push to main, or a release for a `v*` tag. macOS builds are ad hoc
  signed, not notarized, and Apple Silicon only. Nothing here has run on a
  real macOS machine unless a CI run says so: check the run before relying on it.

### Moving a setup between computers
- File, Export Setup / Import Setup write and read a plain `SetupFile`.
  Import runs `setup::adapt_to_machine` against `Machine::probe()` (audio
  devices per backend, MIDI ports, local IPs) and lists what did not match in a
  window. Audio inputs fall back to `(system default input)` (cpal's default
  device, the same name everywhere); MIDI ports are found again through
  `midi::device_key` (ALSA "BCF2000:BCF2000 MIDI 1 28:0" vs CoreMIDI
  "BCF2000 Port 1"); a DMX input's announce network that is not here is
  cleared. Import replaces the setup; Edit, Undo brings the old one back.
- Audio on macOS is cpal's CoreAudio host (labelled by `AudioBackendKind::label`);
  JACK is only offered where libjack exists (`AudioBackendKind::available`).
  The bundle's Info.plist carries the microphone usage text, which macOS needs
  before it lets an app record at all.
- `/proc` is only used by the perf log and reads as zero on a Mac.

### Self-update (`update.rs`, `version.rs`)
- CI builds with `LIGHTBEAT_RELEASE=<version>` (compiled in, see `build.rs`,
  which also stamps the commit) and publishes `SHA256SUMS` with the packages. A
  build from a checkout has no release stamp, so it never checks or installs.
- Help menu: About (version), Check for Updates, automatic checks and the
  channel (Beta = the rolling `beta` pre-release, another commit with a higher
  build count (`LIGHTBEAT_BUILD`, CI's run number, shared by tagged and rolling
  builds and read from the release title "Beta (build N, sha)"; rolling builds
  are versioned `0.3.0-build.N`, tags `0.3.0-beta.N`); Stable =
  latest `v*` release, compared by version). The menu bar shows the version.
  Automatic checks are the only network use of their own accord, at start and
  every 6 h, and can be switched off (`AppConfig::check_for_updates`).
- Install: download the platform package, verify SHA-256, unpack (`tar` /
  `ditto` + `codesign --verify`), rename the old binary (Linux) or the whole
  `.app` (macOS) to `*.old` and the new one in; `Target::of_running_app` is
  cached at start because the running file gets renamed. "Restart now" starts a
  waiter that relaunches after this process exits. `*.old` and the staging
  folder are removed at the next start.

### Subgraph save/load
- `SavedNode` has an optional `inner_graph: Option<ProjectFile>` for recursive
  serialization. `load_graph` navigates into a subgraph, recursively loads its
  inner content, and navigates back. `send_load_data_recursive` walks the same
  path to dispatch `LoadData` commands as `SubgraphInnerCommand` for inner
  nodes.

---

## 3b. Engine tick and performance

- Tick order (`InnerGraph::tick_with`, then the root's part): take pending params/config (one lock per node) ->
  rebuild the routing plan if dirty -> `process()` all nodes -> run the plan
  (propagate connections) -> mirror state to UI **every 16th tick**
  (`UI_SYNC_EVERY_N_TICKS`) -> DMX manager tick (runs on the send cadence).
- **Routing is cached** (`engine/routing.rs`, `RoutePlan`): connection
  endpoints, port offsets and the connected-input bitmap are resolved once and
  reused. The plan is rebuilt when marked dirty (any engine command, any
  applied pending param/config/promoted list) or when a node's input/output
  *count* or the subgraph bridge's channel total no longer matches. A node
  that changes its ports on its own inside `process()` is only caught if the
  port count changes; if you add one that changes types at constant count and
  channel width, mark the plan dirty some other way. Resolving every wire
  every tick was ~165 of ~215 us/tick on the reference project.
- `save_data` is rebuilt every 16th tick only while the user is interacting
  (`engine::sync_hint::set_interacting`, driven by the undo window in
  `app/frame.rs`) and every ~128 ticks otherwise. It is only read by save, copy,
  move-between-levels, macros and undo snapshots, so don't read it for live
  display; use `update_display`.
- **One graph core.** `EngineGraph` owns an `InnerGraph` (the same type every
  subgraph runs, here with empty bridges). The tick steps (take pending, plan,
  process, propagate, UI mirror: `InnerGraph::tick_with`), the plan rebuild,
  the UI sync and the structural commands exist once, in
  `engine/nodes/meta/subgraph.rs`. The root (`engine/graph.rs`) adds only the
  hover probe, effect flattening and the DMX tick. (They used to be two copies;
  the inner one once lagged behind and was 98.6% of the profile.)
- **Time step.** The loop runs against absolute 1 ms deadlines and hands nodes
  the measured length of the tick through `engine::time::dt()` (clamped to
  0.1-10 ms, 0.001 in tests). A node that integrates time reads it and never
  assumes 1 ms (Envelope, Time to Phase, snapshot fades, Trigger Hold and
  Smoothing do; the last two take milliseconds).
- A panic inside a tick is caught, logged once and stops the engine;
  `EngineHandle::is_running()` and `dropped_commands()` report it.
- Because UI state is only fresh every 16 ticks, never rely on `shared.*`
  being current within a tick; engine logic must use the node's own fields.
- Undo snapshots run only within 2 s of real user input, at most 10 Hz.
- Inputs are written every tick via `write_input`, so a node never misses a
  value; pulses/edges must be latched inside the node if `process()` could
  be skipped.
- Status bar shows engine tick, UI frame, graph canvas share, fps and undo
  snapshot cost (click to reset peaks). `LIGHTBEAT_PROFILE_NODES=1` prints a
  per-node-type `process()` table every 2000 ticks, with a second table for
  nodes inside subgraphs (a subgraph's own time already includes them).
- `LIGHTBEAT_PERF_LOG=1` prints the status-bar gauges once a second to
  stderr, plus eframe's total CPU per frame, the real fps and the CPU share of
  the UI thread and the process (read from /proc). Use it instead of reading
  the UI. `perf::PhaseClock` adds per-phase rows to the node profile.
- **UI cost** is dominated by egui tessellating and painting the node canvas
  (~3.5 ms of ~4.5 ms per frame on the reference project), not by our
  `update()` (~1.2 ms). Levers: `AppConfig::idle_repaint_hz` (default 30; full
  rate for 2 s after any input), `AppConfig::msaa_samples` (>0 turns egui's
  feathering off and lets the GPU smooth edges; ~a third less UI CPU), fewer
  shapes (wires are one `Shape::line` each and culled when off screen).
  `request_repaint_after` subtracts egui's predicted frame time, so add it
  back or the request collapses to the next vsync.
- When measuring the UI thread, make sure the window is actually being drawn:
  an occluded Wayland window gets no frame callbacks and reads ~0% CPU.
  Compare old and new builds alternately; CPU % also moves with frequency
  scaling.
- Measure with `--release` (debug is ~4.5x slower). Autoload uses
  `config.recent_projects.first()` from `settings.json` in the **working
  directory**, not `project.json`; check it before trusting a measurement.

---

## 3c. Promoted params (params as inputs)

- Any param can be exposed as an input port from the inspector (checkbox
  `in` next to the control). The node knows nothing about it: the graph adds
  the ports after the node's own inputs and turns each incoming value into a
  `set_param` (`engine/promoted.rs`, run from `InnerGraph::tick_with`). Float/Int take the raw value clamped to the param's
  range, Bool switches at 0.5, Choice spreads a 0..1 signal over its options (a
  Phase port; a choice between two is `PromotedKind::Switch`, a Logic port).
- The list lives in `NodeSharedState::promoted` (UI-owned, saved as
  `SavedNode.promoted`); changes reach the engine via `pending_promoted`.
  `NodeWidget::ui_inputs_full()` is `ui_inputs()` plus those ports; the graph
  must call it, never `ui_inputs()`, when dealing with ports.
- Toggling remaps wires on the later promoted ports
  (`remap_promoted_connections`). Connect/disconnect hooks are not called for
  promoted ports, since nodes only know their own inputs.
- A node opts params out with `ProcessNode::non_promotable_params()`: ones
  that reshape its ports or buffers (modes, types, slot counts) and ones
  already served by a native input port. New nodes with such params must list
  them. Promotion is the ONE mechanism for "a wire overrides this setting":
  no node hand-builds such ports. A node that should come with some settings
  already exposed names them in `NodeWidget::default_promoted()` (Range to
  Unit, Scale Offset, Bipolar, Counter, Phase Scaler, Palette to Gradient,
  Trigger Hold); that list is applied when a node is added by hand, never on
  load or paste. Float params in `ProcessNode::unclamped_input_params()` pass
  the wire's value through unclamped (the slider range is for the hand).
  `hidden_param_indices` only hides settings that do not apply in a mode.

---

## 3d. Beat tracking (`audio/tracker/`, `beat_bench/`)

- `BeatTracker` turns audio into tempo, a free-running beat clock and a bar
  position. Stages: `frontend` (4-band + clap/snare onset strength, 2048-pt FFT,
  hop 256), `tempo` (autocorrelation scored per candidate tempo, followed by a
  forward filter, so it moves smoothly like a record's pitch), `phase` (a
  clock nudged by a histogram of onsets over the last ~6 beats), `bar` (which
  of 16 sixteenth steps is the bar start, from kick/bass/clap/hat templates, the
  strongest kick, and `novelty`: where the spectrum changes). The clock runs
  through breakdowns; the bar choice is sticky once clearly ahead.
- The `BeatClock` analyzer exposes it: ports `beat` (trigger), `beat phase`,
  `bar phase`, `16th phase`, `step` (0..15), `bpm`, `confidence`. Params
  `min_bpm`/`max_bpm` (a range under one octave is what decides 87 vs 174
  BPM), `bar_shift` (sixteenths, to fix the bar start by ear) and `lead_ms`.
- Outputs update once per audio chunk (~10-20 ms), like every analyzer.
- **Test bench**: `lightbeat bench generate [dir] [name]` writes synthetic
  dance music with an exact beat/bar grid (`beat_bench_data/`, gitignored);
  `lightbeat bench score [dir] [name]` scores the tracker with no window. `BENCH_BAR_DEBUG=1` prints diagnostics. Run it
  after any change to `audio/tracker/` and read the per-scenario table; the
  `cargo test` cases only guard the basics. Synthetic audio is easier than
  records, so real clips should be added as `name.wav` + `name.json`.
- **Latency**: `latency.rs` holds one global lead in ms (status bar "Latency",
  saved in `settings.json`, not the setup) that the audio Beat Clock, the Link
  Clock node and the Internal Clock all run ahead by, as a time and not a phase
  so it stays right when the tempo changes. The Audio Input node also has a
  per-input nudge (the beat clock's `lead_ms`); the two add up.
- Known limits (see the scores): the bar start of a pure kick+hat loop is
  undecidable until something else happens; half-time, heavy swing and
  syncopated patterns lock a sub-beat off; drum and bass needs a 150-190 BPM
  range.

---

## 3e. Big graphs: navigation, front panels, instances, buses, the Desk

Built from `findings_by_fabel/ui_ux_lookout_and_ideas.md` (all five steps of
its section 7). None of it changed how a node is written, except the two
declarations named below.

- **Wires** (`widgets/nodes/graph/wires.rs`): wires of selected nodes stay
  bright and the rest dims; hovering a wire lights its run up- and downstream.
  Two or more wires between the same two nodes are drawn as one cable with a
  count and open up under the pointer or when either node is selected (View,
  "Collapse parallel wires", `AppConfig::collapse_parallel_wires`). Hit-testing
  never depends on how a wire is drawn.
- **Find and jumps** (`graph/find.rs`, `graph/links.rs`): `Ctrl+F` searches
  nodes and frames on every level; `go_to` / `go_to_node` navigate to a node
  on any level and are the one way to do that. Double-click a Portal Receive
  for its Send; inspectors of portals, effects and stacks list their
  counterparts (`NodeWidget::set_link_peers` / `take_jump`, `LinkJump`).
  `go_to` is built on `open_level` (opens a level, stops at a locked macro).
- **Back / forward** (`graph/history.rs`): `History` is a list of `Place`s
  (subgraph-id path, pan, zoom), 50 at most, not saved. `maintain()` calls
  `observe_place` every frame: panning and zooming only update the entry being
  stood on, arriving on another level (a double-click, a breadcrumb) pushes one.
  Jumps (`go_to`, `go_to_level`, bookmarks) push explicitly through
  `record_jump`; entries whose level is gone are skipped (`level_for_path`).
  `Alt+Left` / `Alt+Right` and the mouse's extra buttons over the canvas; View
  menu. A new graph (undo, opening a project) starts a new history. Anything
  that moves between levels must go through `open_level` / `go_to` so that it
  lands here.
- **Bookmarks** (`widgets/nodes/bookmarks.rs`, `graph/bookmarks.rs`,
  `app/bookmarks.rs`): nine slots, each a level (ids of the Subgraph nodes
  from the root, so renames and moves do not lose it), pan, zoom and an
  optional name (default: the level's title, "Root"). `Ctrl+1..9` goes (through
  the history), `Ctrl+Shift+1..9` stores (`shortcuts::bookmark_key` also reads
  the physical key, since Shift renames digit keys on some layouts); View,
  Bookmarks has the list with Rename and Clear. Saved in
  `ProjectFile::bookmarks` (root only, a list of `{slot, path, pan, zoom, name}`,
  omitted when empty, so no upgrade step was needed), and so part of undo and
  the unsaved-changes check like the Desk. A bookmark whose level was deleted
  shows "(level gone)" and is not followed.
- **Outline** (`graph/outline.rs`, tab "Outline" of the left panel, the tab is
  remembered in `AppConfig::left_tab`): the levels as a tree (Root, then each
  Subgraph by title, nested; instances are levels of their own), each with its
  frames, its named nodes under a collapsed "Nodes" entry and a dim count of
  the nodes without a name (those are not listed). A click goes through
  `go_to` / `go_to_level`; the open level is highlighted; the filter uses
  Find's `search_score`. The tree is cached and rebuilt only when
  `outline_signature` (ids, titles, frame titles, levels) changes, and only
  while the tab is shown.
- **Front panels** (`graph/panel.rs`, `widgets/nodes/panel.rs`): a node inside
  a subgraph flagged "Show on parent" (`NodeSharedState::panel`, saved as
  `SavedNode.panel`: whole node and/or single params) is drawn, live, on the
  Subgraph node's body by `panel::draw_cell`. The graph mediates: it takes the
  inner level's widgets out with `mem::take` while drawing and puts them back.
  Panels nest. A panel replaces the automatic list of inner displays. Only a
  node whose body is a control or a display is offered as a whole
  (`NodeWidget::shows_on_surfaces`, default false; a registry test lists the
  true ones; a Subgraph is one while it has a panel). A whole-node flag on
  another node (an old project) is ignored when drawing and laying out, and
  stays in the data. Single settings can be pinned for any node.
- **Linked subgraphs** (`src/linked.rs` for the rules on saved forms,
  `graph/instances.rs`, `app/linked.rs`): Subgraph nodes with the same
  `definition` id are instances. Each keeps its full inner graph, its own UI
  level and its own engine `InnerGraph`; nodes correspond through a
  definition-local id (`SavedNode.def_node`). Only the instance the user is
  editing can be the source of a sync, which runs in the undo snapshot step so
  an edit and its sync are one undo step. Per instance: the Subgraph node's
  own place and wires, the values of what is on its front panel or on the Desk (a node on the Desk is played from there and belongs to its instance like a panel node), its Desk
  placements, and **running state**: a node whose `save_data` holds what it is
  doing right now declares those keys in `ProcessNode::running_state_keys()`.
  A registry test fails for a saved `data` key that is neither declared there
  nor listed as setup, so decide when you add one. `Ctrl+D` makes an instance,
  `Ctrl+Shift+D` a unique copy; "Make unique"; Edit, "Link identical
  subgraphs". A placed macro is an instance too (`macro_hash`), with "Update
  from library". Known limit: a wiring or node-count edit inside one instance
  rebuilds the engine nodes of the other instances (values are carried only
  for the keys in `running_state_keys()`), so their other runtime state
  (an LFO phase, a delay buffer) restarts.
- **Buses** (`engine/lanes.rs`, `engine/routing.rs`, `graph/bus.rs`): a wire
  can carry up to `MAX_LANES` (64) lanes. Not a port type. Two ways a port is
  wide: a *native bus port* (`PortDef.lanes`; the node handles lanes x channels
  floats: Bus Merge / Split / Pick, the `pads` bus of the Launchpad S, the bus
  output of Fader Group, Button Group, Trigger Bank, Toggle Bank), and a
  *laned node*: the engine holds N copies of the `ProcessNode` and routes lane
  k to copy k, with settings, config and hooks fanned out to all. Widths are
  inferred from the wires by one pure function (`lanes::infer`), never saved;
  the UI tells the engine with `SetLanes`. A single wire into a laned node
  broadcasts; two wide inputs must match. A node that must not be run as
  lanes says so with `ProcessNode::max_lanes()` (hardware, controls, banks,
  Subgraph, portals, effects and stacks, the bus tools; a registry test lists
  them). The UI mirror shows one lane (`view_lane`, the inspector's Lane
  stepper). A bus also crosses a **Subgraph port or a Portal** unchanged: the
  ports of a Subgraph, its Graph Input / Graph Output bridges and the Portal
  Send / Receive take their width from a wire on their driving side (the wire
  into a Subgraph input, the wire into the Graph Output inside, the wire into
  the Send; `NodeWidget::bus_end`, `BusEnd`) and hand it to the other end.
  That makes the widths a graph-wide derivation, not a per-level one:
  `derive_buses` (`graph/bus.rs`) runs `lanes::infer` on every level again and
  again, each time with what the others handed over, from 1 everywhere, until
  nothing moves (a loop through a portal with no real source stays 1). It runs
  whenever any level's wires or ports change, also for levels nobody has open.
  Engine halves get the widths as unsaved config (`input_lanes`/`output_lanes`
  on the Subgraph, `lanes` on a Send; a Receive follows its Send through the
  registry and `ProcessNode::reshapes_itself` makes the routing plan watch it),
  so the bridge totals and portal buffers are lanes x channels. Instances of a
  linked subgraph each have their own widths. Tests that tick a real engine
  behind a real graph: `graph/bus_through_tests.rs`. Not built: laned
  Subgraphs, displays of all lanes.
- **Desk** (`widgets/nodes/desk.rs`, `graph/desk_view.rs`, `app/view.rs`):
  `Tab` switches between Patch (the canvas) and Desk: nodes from any level
  flagged "Show on Desk" (`NodeSharedState::desk`, `SavedNode.desk`), drawn as
  front-panel cells without wires on pages (`ProjectFile.desk`, root only),
  moved and resized on a grid; Lock, full screen (`F11`), snapshot rows.
  Placement is never copied (duplicate, paste, macros) and is per instance.
  The whole node is offered only when `shows_on_surfaces()` (see Front
  panels); the snapshot row is offered for every node.
  A new item (and a panel cell of a node never resized on the canvas) gets
  `NodeWidget::surface_size()`: the content's own size (`min_width`,
  `min_content_height`, no ports), never the canvas size; a saved size is
  kept, and the item's right-click "Fit to content" goes back to it
  (`fit_desk_item`). The content fills the cell it is given.
  **Selection** (unlocked Desk only; UI state in `DeskUi`, never saved or
  undone): a click on a title strip or an item's frame (an item-wide click
  widget registered before the content, so a control inside wins) selects, Ctrl
  or Shift toggles, a click on empty space clears; a drag on empty space is the
  rubber band (a background widget registered before the items, touching
  selects, Ctrl/Shift adds). Dragging a selected title moves the whole
  selection by one snapped offset, clamped as a group at the top left
  (`geometry::moved_group`), written in one frame so it is one undo step.
  Esc (after Map mode, a waiting learn and an LED popover), Ctrl+A, Delete
  (= "Remove from Desk" for all) and the arrows are in `desk_keys`;
  `NodeGraph::desk_keys_blocked` is set by the app while the help sheet is
  open. The selection is pruned to the page's items every frame, cleared by
  the lock, and mirrored into the canvas selection (`selected_nodes`, active
  level only) so the inspector shows the node. The pure rules (`touched`,
  `click_select`, `press_select`, `lasso_selection`, `moved_group`) are in
  `widgets/nodes/desk.rs`.
  A single setting of any node can be an item too: the second pin next to
  `in` in the inspector (`DeskItem::params`, drawn with
  `inspector::param_control` under a strip "<node>: <setting>"); like the
  others it is per instance, its value too (`linked.rs`, `keep_pinned`).
  Everything the graph does each frame besides drawing and interaction is in
  `NodeGraph::maintain()`, which both views run: put per-frame upkeep there,
  not in `show`.
- All of this was built without anyone running the GUI; when something in
  these areas misbehaves, suspect the code before the report.

---

## 3f. Help (F1)

- **What it is**: F1 with one node selected opens a large overlay (`app/help.rs`):
  the real widget of the node, live and usable, in the middle (drawn by
  `NodeGraph::show_help_node`, `graph/help_node.rs`: the canvas chrome through
  `draw_node_chrome`, the content through `show_content` at a zoom up to 2, a
  Subgraph's front panel as on the canvas), each input explained to its left
  and each output to its right with a leader line to its port dot, then
  Settings, How and See also. Without a selection F1 and Help, Help show the
  topic index. F1 or Esc closes. While it is open the canvas is not drawn (like
  the Desk, so no widget draws twice per frame; `NodeGraph::help_backdrop` does
  the per-frame upkeep) and `handle_shortcuts` returns early, so nothing behind
  it reacts to a key. The "?" in the inspector and the node menu entry leave a
  note with `help::request`.
- **The texts are plain files** in `help/` (repository root), embedded by
  `src/help/files.rs` (the one list of files; a new file must be added there):
  `common.txt`, `topics.txt` and `nodes-<category lowercase>.txt`, one per
  `CATEGORIES` entry. Format (`src/help/parse.rs`, errors name file and line):

  ```
  # Node: LFO                  the type name exactly as in node_table()
  Lead: one or two sentences.

  ## Why                       paragraphs (a blank line starts a new one)
  ## How                       `- ` bullets only, one practical hint each
  ## Inputs / Outputs / Settings   `- name: text` (name ends at the first ": ")
  ## See                       `- ` topic ids or node type names

  # Topic: bus | Buses         kebab-case id, title
  Lead.
  ## Any heading              paragraphs and `- ` bullets, any number of sections
  ## See

  # Ports   /   # Settings     in common.txt: `- name: text` for names that
                               mean the same everywhere (in, out, trigger, ...)
  ```

  A bullet continues on the next lines until a blank line. Inline markup is
  only `*emphasis*` and `` `code` ``; `\*` and `` \` `` are the plain
  characters, and a marker with no partner is an error.
- **Lookup order** for a port (`Library::port_text`) or setting
  (`setting_text`): the node's own entry, its own pattern for numbered names
  (`in 3` -> `in N`), the common entry, the common pattern. A port that exists
  because a setting was promoted gets "The setting X as an input: <setting
  text>" (`page::port_text`); Snapshot select/fade ports use the common
  entries named `Snapshot select` / `Snapshot fade`. Settings are looked up by
  the name the inspector shows (`param_display`). A node without an entry still
  gets a page: its `description()`, its ports and settings with whatever common
  texts resolve (`page::node_page`).
- **Coverage tests** (`src/help/coverage.rs`): the files parse, every `## See`
  target is a topic or a node type, no entry is for a missing node type, and
  every node in `HELP_COMPLETE_CATEGORIES` / `HELP_COMPLETE_NODES` has an
  entry with a lead, Why and How, and a text for every default port and every
  `params()` setting (hidden ones too). The to-do list for everything else:
  `cargo test help_is_complete -- --ignored --nocapture` prints every gap as
  `node | what | name`; `LIGHTBEAT_HELP_CATEGORY=math` restricts it to one
  category. When a category is finished, add it to `HELP_COMPLETE_CATEGORIES`.
- **A new node needs its help entry** in its category's file (see the
  checklist); write it from the engine code, not from memory: intention and
  use, plain short sentences, second person.

---

## 3g. Mappings

- **What it is**: "Learn mapping". The user picks a target on a node, presses
  a key, moves a control of a controller, moves a channel on a DMX desk or flips
  an MQTT topic, and
  from then on that source drives that target. Code: `engine/mappings/`
  (`model` the saved data, `sources` the keyboard and the per-tick snapshot,
  `runtime` the evaluation, `learn` the detector, `labels` the words and the
  list of targets); the app side is `app/mappings.rs` (publishing keys, the
  learn session) and `widgets/mappings_section.rs` (the inspector section).
- **Model**: a `Mapping` is `{ id, source, target, min, max, takeover, binary }`,
  owned by one node: `NodeSharedState::mappings` (UI-owned, like `promoted`),
  handed to the engine as `pending_mappings`, saved as `SavedNode.mappings`
  (omitted when empty, so no upgrade step). Edit through `add_mapping`,
  `remove_mapping`, `edit_mapping` (they push the list).
  - `Source`: `Key { key, shift }` (egui's `Key::name()`), `Controller
    { controller_id, input_id }` (a learned input of a setup controller; the
    Launchpad, Push 1 and X1 are controllers too), `Dmx { input_id, universe,
    channel }` (1 to 512), `Mqtt { connection_id, topic_id }` (a topic of a
    setup MQTT connection; binary when the topic is, read with the hub's
    press and release counters like a key). Keys and controller buttons are
    *binary*, faders and DMX *continuous*.
  - `Target`: `Setting { name }` (a `params()` entry, never one of
    `non_promotable_params()`) or `Hand { name }`: what the mouse does on a
    control, from `ProcessNode::hand_controls` / `hand_value` /
    `set_hand_control`, "exactly what the mouse would do" (the Fader's value
    obeys Input enabled and Mouse override, a Button click obeys its mode).
    Fader "value", Button "press", Fader Group "fader N", Button Group "button
    N", XY Pad "x" / "y", Color Picker "hue" / "saturation" / "value". A new
    control node adds its names to `HAND_CONTROLS` in the registry test.
  - `min` / `max` are 0..1 of the target's range (`max < min` inverts).
    `Takeover::Pickup` (continuous source on a value target) waits until the
    source crosses the target's value, and starts over when something else
    moved the target. `BinaryMode` (binary source on a value target): `Hold`
    (max while down, min up), `Toggle` (flip from where the target is now),
    `Step` (next option of a Choice, else Toggle). On a `Press` hand control
    the source is passed through; a continuous source on a Bool or a Press is on
    above one half (with 0.05 hysteresis). `TargetKind::applicable` says which
    options make sense for a target and a source.
  - Values land on a setting through `promoted::Spec` (`value_at` / `to_unit`:
    Float and Int over the range, Bool at one half, Choice spread), the same
    conversion promoted inputs use.
- **Where it runs**: on the engine thread, in `InnerGraph::tick_with` right
  after `take_pending` and before `process`, at any subgraph depth
  (`NodeMappings::step`). A mapping acts **on change of its source** only, so
  the inspector, a promoted wire, a snapshot recall and a mapping can all touch
  one setting and the last one wins. The first value a source shows (load,
  controller plugged in, desk starting) is only remembered. A press and a
  release inside one tick (a tap shorter than 1 ms, kept by the keyboard's
  press and release counters) are delivered a tick apart. A missing source or
  target does nothing and the mapping is kept.
- **Sources are global**: `sources::SourceHub { keyboard, controllers, dmx, mqtt }`
  is installed on the engine thread (`EngineGraph::new`; tests call
  `sources::install`), like `engine::time`. The root graph calls `begin_tick`;
  the first mapping to need a kind of source takes one snapshot of it (one lock
  for all controllers, one per DMX universe, one for all MQTT topics, none for
  the keys unless one changed), the others read it. With no mapping a tick pays one flag check, and
  a node with none an `Option::take` inside the lock `take_pending` already
  holds. `KeyboardState` is fed by the UI each frame (`app::mappings::publish_keys`):
  `press(key, shift)`, `release`, `release_all` (focus lost, text field
  typing). Keys with Ctrl, Alt or Command are shortcuts and not mappings.
- **Not copied, per instance**: like Desk placement, mappings are not carried
  by duplicate, paste, macros (`project::strip_placements`) or a node new to a
  linked instance, and each instance of a linked subgraph keeps its own
  (`linked.rs`: `merge_node`, `mask_node`). A node that arrives in a new level
  (paste, move to subgraph) has its list resent (`registry::resend_lists`).
- **For the UI**: the engine publishes, every 16th tick,
  `NodeSharedState::mapping_live` (per mapping the last source value, whether
  source and target exist) and `hand_controls`. `labels::targets_of(&shared)`
  lists what a node offers; `labels::source_label` / `target_label_in` give
  the words ("Key Q", "BCF2000: Fader 3", "Desk 0.0.1 ch 14", "(missing)
  ..."), from a `SetupNames::capture(&hub)` taken once per frame.
- **Learn** (`learn::Learn`): `start`, then `poll(keys, &mut controllers, &dmx, &mqtt)`
  each frame until it returns a `Learned { source, setup_changed }`; dropping it
  cancels. Keys: the first press. Controllers: read from the activity log
  every controller keeps (`ControllerRuntime::event_seq` counts events), not
  from `learning` / `learn_buffer`, because a controller in learning mode routes
  nothing and would silence its other mappings; a known input counts when a
  button is pressed or a fader travelled 10%, an unknown control is added to
  its controller as a learned input (`InputControllerManager::add_input`,
  `setup_changed`). DMX: the lowest channel that changed since the start,
  after 250 ms settling. MQTT: `start` asks the hub to watch every learn
  filter; events of the hub's log after the start count (a known switch when it
  goes on, a known level when it travelled 10%), and an unknown topic under the
  filter is added to its connection (`MqttHub::adopt`, `setup_changed`) once the
  filter has settled; retained messages are never events.

- **The UI half** (`widgets/mapping_ui.rs`, `widgets/mappings_section.rs`,
  `widgets/mappings_window.rs`, `widgets/nodes/graph/mapping_index.rs`,
  `app/mappings.rs`):
  - *Requests out of the graph*: the canvas, the Desk and the inspector do not
    know the app, so a menu entry leaves a `LearnRequest` (node state, title,
    target, optionally the id of a mapping to re-learn) in egui's memory
    (`mapping_ui::request_learn`, like `help::request`) and
    `update_mappings` takes it at the start of the next frame. The reverse
    way: the app publishes `Learning { node, target }` every frame
    (`publish_learning`) for the drawing code, and the setup names (hub put in
    memory once by `install_sources`; `mapping_ui::names(ctx)` captures them at
    most once per pass). A menu uses `mapping_ui::learn_entries(ui, node,
    title, Scope)`: `plan` decides the entries (a node with exactly one hand
    control: a direct "Learn mapping"; several, as in the groups, hands first
    then settings in an inline collapsing list, never a pop-up, because the
    canvas's own menus close on a click outside them; `Scope::Setting` for a
    setting's row or a pinned Desk item); existing mappings are listed with a
    Remove. Places: the node menu of the canvas (one node selected), the Desk
    item menu (not while locked), a setting's name in the inspector. A front
    panel cell has no menu of its own; its LED has the popover.
  - *While learning* (`app/mappings.rs`): a banner (`show_mapping_banner`, an
    `Area` at the top of the canvas, so the first click on Cancel does not
    reach the canvas), the node pulses in `theme::MAPPING` (`mapping_ui::
    paint_pulse`, called through `panel::learning_pulse` on the canvas, in
    every `draw_cell` and in a Desk setting cell), Esc or Cancel stops, a new
    request replaces the session, and a session whose node has left the graph
    (open, new, undo) is dropped. While it waits every plain key event is
    taken out of the frame's input (so no shortcut also fires); Ctrl, Alt and
    Command combinations stay shortcuts and are named in the banner as
    rejected, F1 and Tab likewise. On success the banner shows "Mapped ..."
    for 2.5 s, says what else the source drives and, for a key that is one of
    the app's plain shortcuts (`shortcuts::plain_shortcut`), which one it took
    over; the node is selected when it is on the open level.
  - *Mapped keys beat shortcuts*: `NodeGraph::mapping_index()` keeps every
    mapping of every level (`MappingRow`) and the set of keys that are
    sources, cached against a fingerprint (`engine::mappings::revision()`,
    bumped by `push_mappings` and by project load, plus node ids and titles of
    all levels, which is a walk without locks). `update_mappings` removes the
    key events whose (key, Shift) is in the set from egui's input before
    anything reads it (`hold_back_keys`), so the shortcuts in `frame.rs`, the
    graph and egui's own widgets need no check of their own. A new plain-key
    shortcut should be added to `PLAIN_KEYS` in `app/shortcuts.rs` so the
    learn can name it. Nothing is held back while a text field has the
    keyboard (the mappings do not see keys then either).
  - *Window* (View, Mappings; `AppConfig::show_mappings`): one `TableBuilder`
    in a plain `egui::Window`, no panels inside it. Rows come from
    `mapping_index` (built only while it is open), filter words must all match
    source, node, type, target or place, sort by source or node, Go is
    `go_to_node` (records history and switches to the Patch), Remove is
    `remove_mapping`.
  - *Section*: "Mappings (n)" in a collapsing header (open when the node has
    some), range in the setting's own units (`mappings_section::Units`), Invert
    swaps the ends, re-learn keeps options; each block starts with its LED.
  - *The LED* (`widgets/mapping_led.rs`): the one indicator of a mapping, a
    7 px dot (scaled with zoom on the canvas, a 14 px hit area) used by every
    place: a node on the canvas (corner left of the enable switch), a Desk item
    (whole or a pinned setting), a front-panel cell, each cell of a Fader Group
    / Button Group (`mapping_led::cell`, called from the widget's
    `show_content`), a setting's row in the inspector, and the first column of
    each row in the Mappings window and each block of the inspector section
    (`inline`). `state(&Situation)` is the pure decision: *learning*
    (pulsing ring) beats *missing* (hollow `SEM_WARNING` ring: the source or
    target of any of its mappings is missing, from `MappingLive`) beats *idle*
    (dim `MAPPING` dot, glowing over `FADE_SECS` = 0.3 s after the source
    acted) beats *mappable* (thin ring, Map mode, no mapping). A `Spot` says what
    it is about with a `mapping_ui::Scope`: `Corner` (settings and the hand
    controls that have no cell of their own; `HandControl::cell` marks the
    group cells), `Setting(name)`, `Hand(name)` (one cell), `One(id)` (one
    mapping, for the lists). A node whose mappings are only on cells shows no
    corner LED. **Activity**: the engine counts what each source did
    (`MappingLive::events`, so a tap between two UI frames still blinks); the
    UI keeps the counter last seen and the time it changed per (node, mapping
    id) in egui memory (`observe`), so every place blinks together. **Rule:**
    an LED is painted over the content with the painter and never changes a
    node's size or layout; the registry zoom tests include a mapped group.
    **Cost**: the app publishes `mapping_led::Global` every frame (LEDs on or
    off, Map mode, the set of nodes with a mapping from `mapping_index().mapped`,
    the node being learned); `Global::wants(node)` is a set lookup, so a node
    with no mapping costs nothing outside Map mode. **Click**: hover lists
    "source -> target" (with "(missing)"), a click opens a popover
    (`show_popover`, one `Area` drawn after everything, closed by a click
    outside or Esc) made by `mapping_ui::popover_entries`, the same code as the
    context menus (learn again, remove, add another). The LED is registered
    after the content's own widgets with `Sense::click_and_drag`, so egui gives
    it the press and the control under it never sees one; the canvas hit-tests
    nodes itself, so the LED rects of the frame are noted (`over_led`) and
    `handle_interactions` ignores a press on one. The Desk draws its LEDs after
    its move/resize handles. On a locked Desk and in its full screen the LED
    only hovers (`set_interactive`). View, "Show mapping LEDs"
    (`AppConfig::show_mapping_tags`, the field kept its name) hides the ones on
    the canvas and the Desk, not in the inspector or lists.
  - *Map mode* (`LightBeatApp::map_mode`, not saved; View menu and a status
    bar button): every mappable control without a mapping shows the ring
    (control nodes on the canvas and Desk, each group cell, each mappable
    setting row in the inspector); a click on a ring starts the learn for its
    target at once (`activate`), or opens the popover when the node has
    several controls. Switching it on opens the Mappings window; Esc leaves it
    when no learn waits and no popover is open; the banner says "Map mode" and
    the mode stays on after a mapping is made. A locked Desk shows the rings and
    the banner says to unlock it.
  - *Disabled subgraphs*: an `InnerGraph` that was not ticked for more than
    one root tick starts its mappings over (`NodeMappings::forget`, using
    `sources::tick_number`), so a key tapped while it was disabled does not
    fire when it is enabled again.

---

## 3h. Network (`net/`, `app/network.rs`)

- **What it is**: an optional service, off by default (`AppConfig::network:
  NetworkConfig`, in settings.json: `enabled`, `name`, `port` 7700, `pin`, the
  install's `instance_id`, `linked_setup`). While enabled: an HTTP server on
  `0.0.0.0:port` and an mDNS announcement of `_lightbeat._tcp.local.`
  (TXT `instance_id`, `version`). While disabled nothing listens or announces.
  First user feature: View, Network lists other instances and loads their setup
  or project. Built so a web Desk and remote layers can sit on it.
- **Modules** (plain threads, no async runtime): `router` (method, path to
  `Route`, pure), `server` (`HttpServer`: an accept thread plus one thread per
  request, at most 16; dropping it stops it; `Shared` holds PIN, `Info`,
  lockout and the bridge), `bridge` (`UiBridge`, `UiRequest`), `lockout` (5
  wrong PINs from one address block it for 30 s, pure), `discovery` (mdns-sd
  daemon: announce, browse; the UI polls the channel), `peers` (`PeerList`:
  merge, expiry, when to refetch info, linked-setup change, all pure),
  `client` (ureq, blocking, only on worker threads), `config`, `ids` (random
  ids and PIN from /dev/urandom, host name, SHA-256, local addresses). `NetService`
  (`net/mod.rs`) is the one owner; `LightBeatApp::net`.
- **Threading**: the project and setup live on the UI thread. A server thread
  calls `UiBridge::ask(UiRequest, timeout)`: it queues the request, calls
  `request_repaint` on the stored `egui::Context` and waits (3 s, then 503). The
  app answers at the start of the next frame in `answer_network_requests`
  (`app/network.rs`). `/api/info` is NOT asked of the UI: the UI publishes
  `Info` (at most once a second, only while sharing) into `Shared`, so it works
  while the window is busy. Only a frame being drawn answers the others, so a
  minimised window gives 503.
- **Routes**: `GET /api/info` (open: app, instance_id, name, version,
  project_schema, setup_schema, project_name, setup_hash), `GET /api/setup`
  and `GET /api/project` (header `X-LightBeat-Pin`; 403 wrong or missing, 429
  while blocked; 404, 405 otherwise). `setup_hash` is the SHA-256 of exactly
  the text `/api/setup` serves (`SetupFile::for_sharing()` serialized), so a
  client hashes what it received and compares with the next info. Do not put a
  map with unstable order in `SetupFile` or the hash would flap.
- **Add a route**: a `Route` variant and a line in `router::route` (with a
  test), an arm in `server::dispatch`; a private one runs `authorize` first.
  **Add a UI request kind**: a `UiRequest` variant, an arm in
  `answer_network_requests`, then `bridge.ask` from the route. A route that
  keeps the connection (WebSocket at `/ws`): `dispatch` owns the
  `tiny_http::Request`, so call `request.upgrade("websocket", response)` there
  (it returns `Box<dyn ReadWrite + Send>`, the raw stream) and move it to the
  session thread; check the PIN (or a token made from it) before upgrading.
- **UI** (`app/network.rs`): `update_network` runs every frame (answer
  requests, publish info, `NetService::sync`, apply finished downloads, draw
  the window). Browsing runs while the window is open or a setup is linked
  (the status bar notice "Setup on X changed" needs the instance seen).
  Peers' PINs are kept in memory per `instance_id` for the session, never on
  disk; a wrong PIN drops the remembered one. Load setup parses with the setup
  `Schema` and goes through `adopt_imported_setup` (the same path as Import
  Setup: `adapt_to_machine`, the notice window, undo); Open project goes
  through `request_action(PendingAction::OpenRemote)` (the unsaved-changes
  prompt) and becomes an untitled project with no baseline (`project_origin_title`
  names the window). The window is plain layouts: no panels inside it.
- **Security rules**: nothing but `/api/info` and the web page (`GET /`, no
  secrets in it) is answered without the PIN or a token made from it; the
  PIN is compared in constant time; no TLS (a trusted LAN is assumed, and the
  window says so); secrets that must not leave go in `for_sharing()`; never
  block the UI thread on a socket; bodies read from peers are capped (login
  body 512 bytes, WebSocket messages 16 KiB). A web visitor can only play:
  controls are the only thing a message can name, so nothing there can move,
  resize, add or remove a Desk item, whatever the local lock says.
- **Web Desk** (`net/web/`, `web/desk.html`, `widgets/nodes/graph/web_desk.rs`):
  the Desk's pages played from a browser at `http://<host>:<port>/`.
  - *Page*: one hand-written file, inline CSS and JS, no build step, no
    external resource, embedded with `include_str!`; `net::web::page()` puts
    the app's colours in as CSS variables (`/*THEME*/`, from `theme.rs`), so
    the page has no colour constants (a test enforces it). Pointer Events with
    capture per control give real multi-touch (egui tracks one pointer, which
    is why this is not WebAssembly). The page knows only the generic kinds of
    `protocol::Kind`: `fader`, `button`, `pad`, `slider`, `toggle`, `select`,
    `swatch`, `snapshots`, `readout`.
  - *Login*: a browser cannot set a header on a WebSocket, so `POST /api/login
    {"pin"}` (same PIN rule and lockout as the header) returns a random token
    (`web/tokens.rs`, in memory, 30 days, 64 at most, cleared when the PIN
    changes or the server stops), kept in `localStorage` and passed as
    `/ws?token=`. The handshake is always completed and a refusal is a `bye`
    message (`token`, `locked`, `busy`), because a browser cannot read why an
    upgrade failed. Every message re-checks the token.
  - *Protocol*: `web/protocol.rs` (the JSON is described in its header). The
    client sends `sync` about 30 times a second and `set` / `press` /
    `release` (with the layout version `l` its ids come from; other versions
    are dropped); the server answers a `sync` with the `layout` when the
    client lacks the current one and a `values` with the readings that
    changed. The session is client-driven because the stream `tiny_http`
    hands over cannot be split or given a timeout: a thread waiting to read
    cannot write. A silent browser leaves its thread waiting until the socket
    breaks and stops being counted after 3 s (`hub::LIVE_FOR`).
  - *Threads*: the UI thread describes the Desk (`NodeGraph::web_desk`: the
    items of `collect_desk`, nodes on any level and instance) into
    `WebDesk::publish` at most every 200 ms and only while the server runs
    and a browser is connected or has asked for the page in the last 10 s
    (`WebDesk::wanted`); the layout version moves only when
    `Layout::signature` changes. A `Published` holds, per control, the node's
    `Arc<Mutex<NodeSharedState>>`, so session threads read and write values
    directly and a fader moves without a frame being drawn.
  - *Writing* goes through the doors the mouse and the mappings use: a hand
    control is queued in `NodeSharedState::pending_hand` (name, value; a level
    replaces one waiting under its name, a press is always kept, in order) and
    `InnerGraph::take_pending` applies it with `set_hand_control`
    (`apply_hand`), so a press and its release in one tick both arrive; a
    setting goes to `pending_params` (by name, converted with `promoted::Spec`),
    a snapshot to `pending_recall`. Held buttons are released when the layout
    changes or the session ends. Reading uses `NodeSharedState::hand_values`
    (written next to `hand_controls` every 16th tick), the displays of the
    button nodes (lit state, `fires` counter) and the mirrored params.
  - *Controls are derived*, in ONE place, `web/controls.rs::derive`: from
    `hand_controls` (Level: fader, Press: button, a group's cells as a grid
    with its columns), from pinned settings (`DeskKind::Param`: Float/Int a
    slider with range, unit and default, Bool a toggle, Choice a select), from
    the snapshot row, and a readout for everything else (the first output, or
    the first input of a display, if it is a number or a colour; else "Shown
    on the Desk only"). Arms by `type_name` improve the list: XY Pad (one
    pad), Color Picker (three sliders and a swatch), Fader (orientation).
    **A new control node needs nothing** if it names its `hand_controls`; for
    a better presentation add an arm in `node_controls` (and a test there),
    and a kind to `protocol::Kind` + a builder in `desk.html` only if no
    generic kind fits.
  - *Another WebSocket route or message kind*: a `Route` variant and line in
    `router::route`, an arm in `server::dispatch` (`websocket` shows the
    upgrade and the thread hand-over); a message is a variant of `ClientMsg` /
    `ServerMsg` and an arm in `session::apply` / `answer_sync`.
- **Remote layers** (`net/layer/`, `engine/effects/remote.rs`): a guest's
  Output with target Network appears on the host as a layer of one of its
  stacks (a Remote Layer node). The host stays the master of the
  lights; tempo is Link's business.
  - *Wire*: `GET /layer?token=T` (`Route::Layer`, `server::layer_socket`; the
    token from `/api/login`, same lockout, same `upgrade` as `/ws`, a refusal
    is a text `{"bye": "token"|"locked"|"busy"|"hello"|"frame"}`). The guest
    sends a text hello `{name, instance_id}` (`session::Hello`), then binary
    messages, defined once in `layer/frame.rs`: kind (1 pixels, 2 keep-alive),
    name length and name (an output's name, 64 bytes at most), pixel count u32
    LE (at most `MAX_PIXELS` = 32768, refused before anything is allocated),
    and for kind 1 count x (r, g, b, alpha) as u16 LE, linear light, 0..65535,
    in the stack geometry's target order. Alpha is the stack's coverage.
  - *Guest*: `sender::LayerSender` (one thread, owned by `NetService::sender`)
    streams to ONE host chosen in the Network window ("Send layers here" per
    peer, PIN from the per-session memory or asked once). It reads
    `network_layers(EffectHub)`: outputs with target Network (which `flatten`
    skips, so the objects stay untouched), in the order they were made, at
    most 8, their amounts folded into the alpha.
    `Streamer` sends pixels when a layer changed and a keep-alive every 250
    ms when not (loop at 16 ms). Reconnects with a 1 s to 15 s backoff; a
    wrong PIN stops it and the app forgets that PIN. The state
    (`SenderState`) is what the window words. The window warns while layers
    go out and the guest has enabled outputs and no Bypass; it changes
    nothing by itself.
  - *Host*: `session::run` (a thread per guest) reads frames into
    `LayerHub` (`NodeContext::layers`, `NetService::layers()`): latest frame
    per (guest, layer name), at most 8 guests (a returning instance id
    replaces its old entry) and 8 layers each. `LayerHub::read(guest, layer,
    now, ..)` gives a `Source` (`NoGuest`, `NoLayer`, `Silent` after 1 s
    without a frame or keep-alive, `Live(count)`) with the pixels under one
    lock. Guests are found by their instance NAME, late-bound like portals.
  - *The node*: `RemoteLayer` is an `EffectKind` (no inputs, one `amount`
    param). `EffectKind` got three defaults for it: `config()` /
    `load_config()` (extra saved keys, `guest` and `layer`) and `status()`
    (a line the node and its inspector show, `EffectDisplay::status`). The
    widget is the shared `EffectWidget` with `with_layers(hub)`. It draws
    only when the pixel count equals the stack geometry's, never resamples,
    and says why when not.

---

## 4. Adding a new node — checklist

1. **Engine file**: `src/engine/nodes/<dir>/<snake_name>.rs` — define struct +
   `impl ProcessNode`. State the ports ONCE as `pub fn ports()` (or
   `ports_for(mode, n)` when settings decide them) and build the node's own
   `inputs`/`outputs` from it. Plain numeric params: a `FloatParam`/`IntParam`
   const (`engine/param_spec.rs`) for both `params()` and `set_param`. Real
   config: one `#[derive(Serialize, Deserialize)] #[serde(default)]` struct
   that the widget parses too; do not save what a param already holds. If it has runtime state to persist, implement
   `save_data()` and `load_data()`. A node that integrates time reads
   `engine::time::dt()`.
2. **Widget file**: `src/widgets/nodes/<dir>/<snake_name>.rs` — define struct +
   `impl NodeWidget`. `node_identity!("Name")` writes the identity methods,
   `ui_inputs`/`ui_outputs` are `UiPortDef::from_defs(&ports().0 / .1)`, and
   `with_display::<T, _>` reads what the engine published. Set
   `description()`. If its ports or looks depend on its
   own state (columns, entries, size, slots, a mode), implement
   `NodeWidget::restore_from_save(data, params)`: load, paste and "Move to
   Subgraph" all call it, so nothing in `project.rs` or the graph needs an edit.
3. Register both modules in their `mod.rs` files.
4. Add ONE entry to `node_table()` in `src/app/registry.rs`:
   `node(category, name, (max_in, max_out), widget_ctor, engine_ctor)`. The
   category is one of `CATEGORIES` and is also the quick-add group. Hubs
   and registries come from the `NodeContext` passed to both constructors. The
   name is also the saved `type_name`. Tests in that file check that both
   halves build, the names agree, the ports of both halves are equal and the
   channel counts are large enough.
5. The channel counts must be at least the engine's `total_channels(inputs)`
   and `total_channels(outputs)`; for dynamic ports pass a generous max.
6. Quick add finds the node as `<category>/<name>`; add a line to
   `widgets/nodes/paths.rs` only for a shorter alias (`math/mul`).
7. **Help**: add a `# Node: <name>` entry to `help/nodes-<category>.txt`
   (lead, Why, How, and a line for each port and setting that `help/common.txt`
   does not already explain) and run `cargo test help_is_complete -- --ignored`
   for your category (section 3f).
8. Names: edge inputs are "trigger" ("gate" for levels, "reset"), a single
   main signal is "in" / "out" and comes before the trigger, numbered ports
   count from 1 with a space ("in 1"), a 0..1 scaler is "amount", an effect's
   colour input is "gradient", times are seconds or ms with a unit.

---

## 5. Build / test

- `cargo build 2>&1 | grep "^error"` — fast iteration check.
- `cargo run` — launches the app. From a checkout, `settings.json`,
  `setup.json` and the default `project.json` are the ones in the working
  directory (`paths::data_file`). With `autoload_on_open` the most recent
  project (`recent_projects` in `settings.json`) is opened, not `project.json`.
- About 640 unit tests across the crate (graph behaviour, project save/load,
  effects, analyzers, the tracker, objects, color); `cargo test` runs them. CI
  runs the tests and `cargo clippy -- -D warnings` (lints that are a matter of
  taste here are switched off once, in `Cargo.toml` `[lints.clippy]`). The crate uses edition 2024, so it needs a
  recent stable toolchain (`rustup update stable`).
- `cargo build` has no warnings of ours (a future-incompat note about `nom 4`
  / `cexpr` comes from `ableton-link`). There is no `#[allow(...)]` in `src`;
  keep it that way. The code is not rustfmt-formatted: do not run `cargo fmt`
  on files you touch, it rewrites them entirely.
- We use **egui-phosphor** for icon glyphs (registered in `main.rs::new`).
  Use `egui_phosphor::regular::ARROW_UP`, `ARROW_DOWN`, `X`, `CARET_RIGHT`,
  `ARROW_SQUARE_OUT`, etc. for any icon-style buttons. The default egui font
  doesn't include arrows/X glyphs.

---

## 6. Conventions / gotchas

- **No emojis in code or files** unless the user asks for them.
- **No inline colors in widgets** — use `theme.rs` constants (`TEXT_DIM`,
  `SEM_*`, ...). The `Color32::from_*` left outside `theme.rs` are computed
  from data (a signal, a gradient sample, an LED, the user's frame colour).
- **Locks are `parking_lot`** (`Mutex`, `Condvar`): `.lock()` with no
  `unwrap`, no poisoning. Keep guards as short-lived as they are.
- **Node shape comes from `NodeWidget::layout()`** (`NodeLayout` in `node.rs`):
  title height, content area, first port, enable switch, frame. Controls that
  are the point of their node (buttons, faders, pads, meters) return
  `NodeLayout::compact()`: a slim header to grab, no switch, no frame, the
  widget fills the node and a lone port sits on its edge at mid-height. Never
  use the layout constants directly in the canvas; go through `node_size`,
  `port_pos_in`, `content_rect` and `title_bar_rect`, so a new layout works
  everywhere (drawing, hit-testing, wires, resizing).
- **Zoom**: `show_content(ui, zoom)` gets a ui whose style is already scaled
  (`node::zoomed_style`: fonts, spacing, interact size, and text truncates
  instead of wrapping); applied once by the graph, the panel cells and the
  Desk. Anything a widget paints itself (sizes, radii, strokes, fonts, gaps)
  is multiplied by `zoom`, and `min_content_height` states what the content
  really needs at zoom 1 (count the rows). Never clamp an `available_*()` with
  a fixed pixel minimum. **Level of detail**: `Detail::of(zoom)`
  (`Minimal` below 0.3, `Reduced` below 0.55, else `Full`): Reduced drops
  captions, read-outs and small controls, Minimal keeps only the picture of
  the state (fill, lit state, level, swatch, trace); a hidden control is not
  drawn and so does not react. Two registry tests draw every widget at
  zooms 0.25 to 3 (both borders included) and in its Desk cell and fail when the content leaves its rect.
- **Comments** describe *why*, not what. Don't narrate steps. Don't add
  comments that just restate the next line.
- **No backward-compat aliases** and no tolerance for old formats in loading
  code. A format change gets an upgrade step in `src/migrate/` instead.
- **Don't introduce new port types lightly** — the user prefers reusing
  `Any` and inferring modes from connections over adding type variants.
- **`color::*` is the canonical color toolkit** — always reuse `Rgb`, `Hsv`,
  `BlendMode`, `Gradient`, `rgb_to_rgbw` instead of writing new color math.
- **Engine never reads `save_data` from shared state** — `pending_config` is
  the channel for UI→engine config. They were once fused and caused subtle
  bugs.
- **Multi-channel inputs**: when adding a node with `Color`/`Palette` ports,
  remember `write_input(channel, v)` is per-float, not per-port. Use
  `port_base_index(ports, port_idx)` to find where a logical port starts.
- **Cross-level engine commands** in subgraphs go through `push_engine_cmd`
  which auto-wraps in `SubgraphInnerCommand` based on the active level.
- **Project save** always uses the *root* level
  (`project::save_graph` calls `graph.root_level()`), so save can happen
  while the user is navigated inside a subgraph.
- **Quick add**: right-click on empty canvas opens a type-to-add search at the
  pointer (`show_quick_add`, ranking in `quick_add_matches`); Enter adds the
  top match there. Nodes are found by a path-like address (`input/midi`,
  `math/mul`, `clock/divider`; a word with a slash is matched part by part, each
  part only has to begin) or by name. The path comes from
  `widgets/nodes/paths.rs`: add a node's line there when its category and name
  alone say too little (an alias), otherwise it lands in `<category>/<name>`
  by itself. The groups are the categories of `node_table()`: input, output,
  clock, signal, trigger, math, compare, logic, color, position, route,
  portal, display, effect. Right-click on a selected node or a port opens the other
  menus instead.
- **Canvas navigation**: a mouse wheel zooms at the pointer, a trackpad
  (wheel events in points) pans and Ctrl+scroll or a pinch zooms; middle drag,
  Shift+drag or Space+drag on empty canvas pan; `F`/Home fits the selection (or
  everything); `M` toggles the minimap (top right of the canvas, click or drag
  to move the view; `show_minimap`, `content_bounds`); `Alt+Left`/`Alt+Right`
  go back/forward through visited places, `Ctrl+1..9` / `Ctrl+Shift+1..9` go to /
  store bookmarks (section 3e).
- **Frames**: only a frame's title (move, with the nodes on it and the frames
  lying wholly inside it, `frames_inside`) and corner
  (resize) take a press. Its body is canvas (`interact.rs`): a drag there is
  the selection rectangle, pan and wire clicks work, and a click without a
  drag selects the frame (`DragState::frame_press`), so a frame that fills
  the view does not block anything.
- **Reset to default**: double-clicking a setting's name or its slider in the
  inspector (also for several selected nodes) puts it back to what the node was
  made with. The engine records that in `NodeSharedState::default_params` when a
  node is added (before any load), so a node needs no default of its own.
  Node-body controls (faders, knobs, step cells) do their own reset.
- **Hover scope**: hovering a root-level port records it at the full tick rate
  through `engine::probe` (the UI mirror only refreshes every 16th tick and lost
  short pulses). Inside subgraphs it falls back to the mirror.
- **Envelope curves**: ADSR/AD/AR segments have a bend (params 5-7, `shape` in
  `engine/nodes/transport/envelope.rs`); the node body draws that same function,
  drags points to set times and bends a line when it is dragged.
- **Snapshots** (`engine/snapshots.rs`, `widgets/snapshots.rs`): every node's
  inspector ends with a snapshot list, a named copy of its settings by param name
  (modes in `non_promotable_params` are left out, plain numbers are kept). The
  list is UI-owned (`NodeSharedState::snapshots`, saved as `SavedNode.snapshots`)
  and pushed to the engine with `pending_snapshots`; a click goes through
  `pending_recall`. The select and fade inputs are promoted entries of kind
  `SnapshotSelect` / `SnapshotFade`, so they reuse the port and wire-remap
  machinery. A `Player` in `PromotedInputs` runs recalls: a timed fade, or, with
  the fade input on, the phase *is* the position (time and phase exclude each
  other). A transition ends when the phase reaches 1 (the new snapshot stands)
  or comes back to 0 after leaving it (the old one stands again); after that the
  phase no longer touches the settings. The panel sits at the bottom of the
  inspector in a resizable `TopBottomPanel` (`app/frame.rs`). Floats and ints
  blend, dropdowns and checkboxes switch at the halfway point. The engine
  publishes the active snapshot and whether a fade runs (`snapshot_active`,
  `snapshot_fading`); the list shows "modified" when the settings differ from
  the active one. Only `params()` are stored, not state a node keeps in its
  config (step sequencer steps, say).
- **Time and phase**: nodes that need a duration take a phase wire and do not
  carry a time of their own where that is avoidable. *Time to Phase*
  (`transport/time_to_phase.rs`) makes the phase: one run per trigger, or
  "Run continuously". *Transition* in "Phase out" mode is a curve shaper (trigger
  arms it, the phase input moves it, the output is the eased phase). Effects'
  lifetimes, Random's rate and the Envelope's stage times stay as times.
- **Formula references** (`audio/references.rs`, `math/formula.rs`): a formula can
  read a setting of an audio-input analyzer, `@master_in.beat_clock.min_bpm`,
  to turn a 0..1 analyzer output back into units. Three slugs (`slug`: lower
  case, each run of other characters than a-z0-9 one `_`, trimmed): the input's
  name, the analyzer (`beat_clock`, `spectrum`, ...; repeats within one input
  get `_2`, `_3`, the first stays bare) and the setting's name. Late-bound by
  name and stored nowhere but in the text: the node (given
  `NodeContext::audio_inputs`) looks the values up every 16 ms, not every tick,
  from the running analyzers' handles. A name that does not resolve (also an
  input without a stream) gives output 0 and a red error naming it; it works
  again when the name is back. The inspector field completes after `@` and `.`
  from the same setup data (`references::complete`).
- **Lookup Table** (`math/lookup.rs`, category Route): rows of typed columns; the
  input is a row number or a 0..1 phase over the table (`Input`), past the ends
  it wraps or holds (`Edge`), and between rows it steps or blends (`Blend`;
  Logic columns never blend).
- **Hide unused ports** (`H`, or the node menu) is a per-node flag in
  `NodeSharedState::hide_unused_ports`, saved as `SavedNode.hide_unused_ports`.
  The graph turns it into `hidden_inputs`/`hidden_outputs` each frame
  (`refresh_hidden_ports`): a port with no wire is hidden unless it has a
  `marker` (the variadic "+"). Hidden ports keep their index, so saved wires
  are unaffected, but nothing may position or hit-test a port itself: use
  `NodeWidget::port_pos` / `is_port_hidden` and `node_size`, never
  `compute_port_offsets` or the raw port list.
- **Port groups**: within a run of one port type a blank slot follows every
  eighth port (`compute_port_offsets`). A port of another kind than its
  neighbours is marked `PortDef::apart()`: it gets a gap to a neighbour of its
  own type and is not counted into the groups (the `bus` output of the banks
  and groups, the Launchpad's `pads`, the `connected` of hardware nodes). A
  widget that builds its ports by hand must carry the flag; the registry's
  port comparison checks it. A node that knows its own groups marks the first
  port of each with `PortDef::leads(true)`: a gap above it and the count of
  eight starts there. The Input Controller does (`group_leads`: names that
  share everything but their last number, or their first word, are a group;
  `connected` and `any change` are its own pair, so `connected` is not apart
  there).
- **Port names inside a node**: a node with many ports and little else
  returns `show_port_labels() == true`; inputs are named to the right of their
  port, outputs to the left. Reserve the room with
  `NodeLayout::with_gutters(left, right)` (see `label_gutter`) so the widget's
  content, which is drawn between them, does not collide with the names. The
  names are drawn at `11 * zoom`, so they shrink with the canvas.
- **Color Picker fade** (`ui/color_mixer.rs`): Ctrl+drag on the plane draws a
  line (`Line` = hue and saturation of start and end, saved as `line`, empty
  for none); the second output `gradient` is the colours under it as 8 stops
  at the colour's brightness (`fade`, `line_stops`), or the one colour without
  a line. The start is the picked colour; a colour changed from elsewhere
  becomes the start. `color` is appended-to, so no migrate step.
- **Step Sequencer and buttons** (`transport/step_sequencer.rs`): the node
  holds the pattern, also when it is played from hardware. `toggle` (a bus of
  `Any`, one lane per step: a rise switches the step between 0 and 1) and
  `lights` (a bus of Color: `light()` mixes Off to On by the step's value and
  lays Playing over the current step per channel; the three colours are the
  config key `lights`, edited in the inspector). Both follow Steps, come last
  and are `apart`, so the node is `max_lanes() == 1`. The Launchpad S has
  `row 1..8` outputs and `LED row 1..8` inputs (8 lanes each, appended) to
  fit them; a pad shows the brighter of its own LED input and its row lane.
- **Operation switch**: Add/Sub/Mul/Div, the four compares, AND/OR/XOR, the
  three Consts and Level Meter / Gauge are separate node types over one engine
  struct each. A setting ("Operation", "Output type", "Style") turns one into its sibling in
  place; the widget follows the mirrored param in `NodeWidget::follow_params`,
  so `type_name()` and the saved name are the sibling's.
- **Triggers flash.** A trigger pulse is a tick long and the mirror is read every
  16th, so a control cannot be lit from the output. Button and Button Group
  count their fires in the engine (`fires` in the display: mouse, a mapped
  press and an input edge alike) and the widget runs a `widgets/flash.rs`
  `Flash` from that counter (lit at once, 180 ms ease-out, repaints only while
  fading); a held press is drawn lit. Use it for any new clickable trigger.
- **Button and Fader settings are params** (mode, orientation, input, mouse
  override, bipolar), so they promote, snapshot and reset like any other.
  The Fader's Orientation has a third look, **Knob** (drag up/right), and
  **Steps** (0 = smooth): with N it stands on N places and outputs the place's
  number from 0 (`fader::step_of`); the hand value stays 0..1, and
  `FaderDisplay::position` is what the widget draws.
- **`cleanup_stale_connections`** runs every frame and now drops
  type-incompatible wires too. This is what makes mode switching "feel right".

---

## 7. Where the user is in their journey

LightBeat is a personal project for live lighting control. The user has a
record-shelf installation with **6 LED strips** (top/middle/bottom × left/right),
each 158 RGB or GRBWW LEDs, where LED 0 is at the centre — hence the
`StripLayout` with reversible logical positions. They drive these via 6 ArtNet
universes. They iteratively grow the app: add nodes when needed, refine UX
when something is awkward. Recent themes: stricter terminology (palette
everywhere), auto-detection over explicit config, Effect Stack as the
composition primitive, engine/UI performance (measured, with numbers in
commit messages).

When in doubt about a design choice, prefer **flexibility presented in an
easy-to-understand way** — the user's stated guiding principle.

`findings_by_fabel/` holds what is left of an audit from 2026-11-13: an outlook
on big graphs (`ui_ux_lookout_and_ideas.md`; its five steps are built, section
3e; the status at its top lists the navigation aids still open), a checklist
of what to try by hand for them, and feature ideas (proposals, not started).
The audit's streamlining and cleanup documents were implemented completely and
removed; they are in the git history. `things.txt` is the user's list of open
items.
