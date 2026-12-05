use crate::LightBeatApp;
use crate::theme;
use crate::widgets;
use crate::app::macros::MacroDragPayload;
use eframe::egui;

/// How often a device tab asks to be redrawn so its live feedback moves.
const LIVE_TAB_REPAINT: std::time::Duration = std::time::Duration::from_millis(50);

/// The page shown in the Setup window. Saved in `settings.json`, which has no
/// schema, so the names below are what older files hold: a page renamed in the
/// UI keeps its saved name, the two palette pages became one, and a name nobody
/// knows falls back to Start instead of failing the whole settings file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize)]
pub(crate) enum SetupTab {
    #[serde(rename = "Interfaces")]
    DmxOutputs,
    #[serde(rename = "FixtureTemplates")]
    FixtureTypes,
    #[serde(rename = "Objects")]
    Fixtures,
    Groups,
    #[serde(rename = "ColorPalettes", alias = "ColorPaletteGroups")]
    Palettes,
    Gradients,
    AudioInputs,
    #[serde(rename = "InputControllers")]
    Controllers,
    DmxInputs,
    Mqtt,
    /// Last, because `other` has to be.
    #[default]
    #[serde(other)]
    Start,
}

/// The tabs of the left panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub(crate) enum LeftTab {
    #[default]
    AddNodes,
    Outline,
}

/// One page of the Setup window: its place in the sidebar, its title and the
/// one sentence under it that says what the page is for.
pub(crate) struct SetupPage {
    pub tab: SetupTab,
    pub title: &'static str,
    pub about: &'static str,
}

/// The sidebar: a caption (none for the first group) and the pages under it.
pub(crate) const SETUP_AREAS: &[(Option<&str>, &[SetupPage])] = &[
    (None, &[SetupPage {
        tab: SetupTab::Start,
        title: "Start",
        about: "Five steps from an empty setup to light on your fixtures.",
    }]),
    (Some("Devices"), &[
        SetupPage {
            tab: SetupTab::DmxOutputs,
            title: "DMX outputs",
            about: "Where the DMX goes: Art-Net or sACN, to a node or a network.",
        },
        SetupPage {
            tab: SetupTab::AudioInputs,
            title: "Audio inputs",
            about: "Sound cards and the analyzers that turn music into signals.",
        },
        SetupPage {
            tab: SetupTab::Controllers,
            title: "Controllers",
            about: "MIDI and USB surfaces with the faders, buttons and knobs you have learned.",
        },
        SetupPage {
            tab: SetupTab::DmxInputs,
            title: "DMX inputs",
            about: "Universes that another lighting desk sends to LightBeat.",
        },
        SetupPage {
            tab: SetupTab::Mqtt,
            title: "MQTT",
            about: "Brokers that carry switches and sensors, and the topics you read from them.",
        },
    ]),
    (Some("Rig"), &[
        SetupPage {
            tab: SetupTab::FixtureTypes,
            title: "Fixture types",
            about: "What a kind of light is: its channels, in the order the DMX mode has them.",
        },
        SetupPage {
            tab: SetupTab::Fixtures,
            title: "Fixtures",
            about: "The lights you have, each with its DMX address and output.",
        },
        SetupPage {
            tab: SetupTab::Groups,
            title: "Groups",
            about: "Fixtures that belong together, placed in space so that effects can move across them.",
        },
    ]),
    (Some("Library"), &[
        SetupPage {
            tab: SetupTab::Palettes,
            title: "Palettes",
            about: "Sets of four colors to pick from, and the groups that hold them.",
        },
        SetupPage {
            tab: SetupTab::Gradients,
            title: "Gradients",
            about: "Saved color ramps that a Gradient Source can start from.",
        },
    ]),
];

fn page_of(tab: SetupTab) -> &'static SetupPage {
    SETUP_AREAS
        .iter()
        .flat_map(|(_, pages)| pages.iter())
        .find(|p| p.tab == tab)
        .unwrap_or(&SETUP_AREAS[0].1[0])
}

/// The sidebar is a fixed width so that the page always has the rest.
const SETUP_SIDEBAR_WIDTH: f32 = 150.0;

/// The pages whose content moves on its own (meters, lights, rates).
fn is_live_page(tab: SetupTab) -> bool {
    matches!(tab, SetupTab::DmxOutputs | SetupTab::AudioInputs | SetupTab::Controllers | SetupTab::DmxInputs | SetupTab::Mqtt)
}

/// Payload carried during a node-registry → canvas drag (Add Nodes panel).
#[derive(Clone)]
pub(crate) struct NodeDragPayload {
    pub(crate) registry_idx: usize,
}

/// Payload carried during a frame → canvas drag (Add Nodes panel).
#[derive(Clone)]
pub(crate) struct FrameDragPayload;

impl LightBeatApp {
    pub(crate) fn show_left_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.left_tab, LeftTab::AddNodes, "Add nodes");
            ui.selectable_value(&mut self.left_tab, LeftTab::Outline, "Outline");
            if self.left_tab == LeftTab::AddNodes
                && ui.small_button(egui_phosphor::regular::ARROWS_CLOCKWISE)
                    .on_hover_text("Refresh macro library")
                    .clicked()
            {
                self.library.rescan();
            }
        });
        ui.separator();
        match self.left_tab {
            LeftTab::AddNodes => self.show_add_nodes_panel(ui),
            LeftTab::Outline => self.graph.show_outline(ui, &mut self.outline_filter),
        }
    }

    fn show_add_nodes_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(egui_phosphor::regular::MAGNIFYING_GLASS);
            ui.add(egui::TextEdit::singleline(&mut self.library_search)
                .hint_text("Search nodes, macros, tags...")
                .desired_width(ui.available_width()));
        });
        ui.separator();

        if let Some(err) = &self.library.last_error {
            ui.colored_label(theme::SEM_DANGER, err);
        }

        let q = self.library_search.trim().to_lowercase();

        // Registered node types: grouped by category when nothing is typed, in
        // quick add's ranking (one flat list) when searching. Hidden
        // categories (prefixed with `_`) are always excluded.
        let searching = !q.is_empty();
        let order: Vec<usize> = if searching {
            self.graph.find_entries(&q)
        } else {
            (0..self.graph.registry_entries().len()).collect()
        };
        let node_entries: Vec<(usize, String, String, &'static str)> = order
            .into_iter()
            .map(|i| (i, &self.graph.registry_entries()[i]))
            .filter(|(_, e)| !e.category.starts_with('_'))
            .map(|(i, e)| (i, e.category.clone(), e.label.clone(), e.description))
            .collect();

        // A click adds at the middle of what the canvas shows; dragging places it.
        let centre = self.graph.screen_to_world(self.graph.canvas_rect().center());

        let macro_entries: Vec<_> = self.library.entries.iter().enumerate()
            .filter(|(_, e)| {
                q.is_empty()
                    || e.name.to_lowercase().contains(&q)
                    || e.group.to_lowercase().contains(&q)
                    || e.tags.iter().any(|t| t.to_lowercase().contains(&q))
                    || "macros".contains(&q)
            })
            .map(|(i, e)| (i, e.clone()))
            .collect();

        // "Frame" is a pseudo-entry so it takes part in search the same way.
        let frame_matches = q.is_empty()
            || "frame".contains(&q)
            || "decorative".contains(&q);

        let mut delete: Option<std::path::PathBuf> = None;

        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            // --- Decorative (Frame) ---
            if frame_matches {
                ui.colored_label(
                    theme::TEXT_DIM,
                    egui::RichText::new("Decorative").strong().size(11.0),
                );
                let dnd_id = egui::Id::new("frame-dnd");
                let resp = ui.dnd_drag_source(dnd_id, FrameDragPayload, |ui| {
                    ui.add(egui::Button::new("+ Frame")
                        .wrap_mode(egui::TextWrapMode::Extend))
                }).inner;
                if resp.clicked() {
                    self.graph.add_frame_at(centre);
                }
                resp.on_hover_text(
                    "Click or drag onto canvas to add a decorative frame for visually \
                     grouping nodes. Drag the title bar to move, the bottom-\
                     right corner to resize.",
                );
                ui.add_space(4.0);
            }

            // --- Registered node types, grouped by category ---
            let mut last_cat = "";
            for (idx, cat, label, desc) in &node_entries {
                if !searching && cat != last_cat {
                    if !last_cat.is_empty() { ui.add_space(4.0); }
                    ui.colored_label(
                        theme::TEXT_DIM,
                        egui::RichText::new(cat).strong().size(11.0),
                    );
                    last_cat = cat;
                }
                let dnd_id = egui::Id::new(("node-dnd", *idx));
                let payload = NodeDragPayload { registry_idx: *idx };
                let resp = ui.dnd_drag_source(dnd_id, payload, |ui| {
                    ui.add(egui::Button::new(label.as_str())
                        .wrap_mode(egui::TextWrapMode::Extend))
                }).inner;
                if resp.clicked() {
                    self.graph.spawn_from_registry(*idx, centre);
                }
                let mut hover = "Click or drag onto canvas to add.".to_string();
                if searching {
                    hover.push_str(&format!("\n\n{cat}"));
                }
                if !desc.is_empty() {
                    hover.push_str(&format!("\n\n{desc}"));
                }
                resp.on_hover_text(hover);
            }

            // --- Macros, grouped by their on-disk group path ---
            if !macro_entries.is_empty() {
                if !node_entries.is_empty() || frame_matches { ui.add_space(4.0); }
                ui.colored_label(
                    theme::ACCENT_MACRO,
                    egui::RichText::new("Macros").strong().size(11.0),
                );
                // Match the title-bar tint macro nodes get in the graph.
                let macro_fill = theme::mix_color(theme::ACCENT_MACRO, theme::BG_HIGH, 0.7);
                let mut current_group: Option<String> = None;
                for (_idx, e) in &macro_entries {
                    if Some(&e.group) != current_group.as_ref() {
                        if current_group.is_some() { ui.add_space(2.0); }
                        let label = if e.group.is_empty() { "(root)".to_string() } else { e.group.clone() };
                        ui.colored_label(
                            theme::TEXT_DIM,
                            egui::RichText::new(label).size(10.0),
                        );
                        current_group = Some(e.group.clone());
                    }
                    let dnd_id = egui::Id::new(("macro-dnd", &e.path));
                    let payload = MacroDragPayload { path: e.path.clone() };
                    let inner_resp = ui.dnd_drag_source(dnd_id, payload, |ui| {
                        ui.add(
                            egui::Button::new(egui::RichText::new(&e.name).color(theme::TEXT_BRIGHT))
                                .fill(macro_fill)
                                .wrap_mode(egui::TextWrapMode::Extend)
                        )
                    });
                    let mut hover = format!("Click or drag onto canvas to add.\n\n{}", e.description);
                    if !e.tags.is_empty() {
                        hover.push_str(&format!("\n\nTags: {}", e.tags.join(", ")));
                    }
                    let btn_resp = inner_resp.inner.on_hover_text(hover);
                    if btn_resp.clicked() {
                        self.instantiate_macro_from_path(&e.path, centre);
                    }
                    btn_resp.context_menu(|ui| {
                        if ui.button("Delete from library").clicked() {
                            delete = Some(e.path.clone());
                            ui.close_menu();
                        }
                    });
                }
            }

            if node_entries.is_empty() && macro_entries.is_empty() && !frame_matches {
                ui.colored_label(theme::TEXT_DIM, "No matches.");
            }
        });

        if let Some(p) = delete {
            self.confirm_delete_macro = Some(p);
        }
    }

    /// The Setup window's body: the sidebar of areas and pages on the left,
    /// the chosen page on the right.
    pub(crate) fn show_setup_pages(&mut self, ui: &mut egui::Ui) {
        // Cut by hand: panels shown inside a window take no room in it, so the
        // window shrank to the sidebar and the page was drawn over the canvas.
        let full = ui.available_rect_before_wrap();
        ui.allocate_rect(full, egui::Sense::hover());
        let split = (full.left() + SETUP_SIDEBAR_WIDTH).min(full.right());
        let side = egui::Rect::from_min_max(full.min, egui::pos2(split, full.bottom()));
        let page = egui::Rect::from_min_max(egui::pos2((split + 10.0).min(full.right()), full.top()), full.max);
        ui.painter().vline(split + 5.0, full.y_range(), ui.visuals().widgets.noninteractive.bg_stroke);

        let mut side_ui = ui.new_child(
            egui::UiBuilder::new().id_salt("setup_sidebar").max_rect(side).layout(egui::Layout::top_down(egui::Align::LEFT)),
        );
        side_ui.set_clip_rect(side.intersect(ui.clip_rect()));
        egui::ScrollArea::vertical().id_salt("setup_sidebar_scroll").auto_shrink([false, false]).show(&mut side_ui, |ui| {
            ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), |ui| {
                for (k, (caption, pages)) in SETUP_AREAS.iter().enumerate() {
                    if let Some(caption) = caption {
                        ui.add_space(if k == 0 { 0.0 } else { 8.0 });
                        ui.colored_label(theme::TEXT_DIM, egui::RichText::new(*caption).strong().size(11.0));
                    }
                    for page in *pages {
                        ui.selectable_value(&mut self.setup_active_tab, page.tab, page.title);
                    }
                }
            });
        });

        let mut page_ui = ui.new_child(
            egui::UiBuilder::new().id_salt("setup_page_area").max_rect(page).layout(egui::Layout::top_down(egui::Align::LEFT)),
        );
        page_ui.set_clip_rect(page.intersect(ui.clip_rect()));
        self.show_setup_page(&mut page_ui);
    }

    fn show_setup_page(&mut self, ui: &mut egui::Ui) {
        let tab = self.setup_active_tab;
        let page = page_of(tab);
        // Above every page, so that someone who went to another page still sees it.
        if self.identify.active() {
            let notice = widgets::identify::Identify::blocked_notice(&self.dmx_shared);
            if self.identify.show_banner(ui, notice) {
                self.identify.stop();
            }
        }
        ui.label(egui::RichText::new(page.title).strong().size(16.0));
        ui.colored_label(theme::TEXT_DIM, page.about);
        ui.separator();
        // The meters, lights and rates only move when the window is redrawn,
        // and the app idles at a low rate: ask for ~20 Hz while one is shown.
        if is_live_page(tab) {
            ui.ctx().request_repaint_after(LIVE_TAB_REPAINT);
        }
        let mut rescan = false;
        // One id per page, so that scrolling one page does not move another.
        egui::ScrollArea::both().id_salt(("setup_page", tab)).auto_shrink([false, false]).show(ui, |ui| {
            match tab {
                SetupTab::Start => {
                    self.show_start_page(ui);
                }
                SetupTab::DmxOutputs => {
                    let refs: Vec<u32> = self.object_manager.objects.iter().map(|o| o.interface_id).collect();
                    // Only while this page is on screen is the network asked.
                    self.dmx_inputs.discover();
                    let found = self.dmx_inputs.found_nodes();
                    let error = self.dmx_inputs.discovery_error();
                    self.interface_manager.show(ui, &refs, &self.dmx_shared, &found, error.as_deref());
                }
                SetupTab::FixtureTypes => {
                    let refs: Vec<u32> = self.object_manager.objects.iter().map(|o| o.fixture_id).collect();
                    self.fixture_manager.show(ui, &refs);
                    // Fixtures own a copy of their type's channels, so edits of the type must be pushed down.
                    let fixtures = &self.fixture_manager.fixtures;
                    for obj in &mut self.object_manager.objects {
                        if let Some(f) = fixtures.iter().find(|f| f.id == obj.fixture_id)
                            && !obj.matches_fixture(f)
                        {
                            obj.sync_with_fixture(f);
                            self.object_manager.needs_sync = true;
                        }
                    }
                }
                SetupTab::Fixtures => {
                    let interface_names: Vec<(u32, String)> = self.interface_manager.interfaces
                        .iter().map(|e| (e.id, e.name.clone())).collect();
                    self.object_manager.show(
                        ui, &mut self.fixture_manager, &mut self.group_manager, &interface_names,
                        &self.dmx_shared, &mut self.identify,
                    );
                }
                SetupTab::Groups => {
                    self.group_manager.show(
                        ui, &self.object_manager.objects, &self.fixture_manager.fixtures,
                        &self.dmx_shared, &mut self.identify,
                    );
                }
                SetupTab::Palettes => {
                    // Both managers number their items from 1, so each gets its own id scope.
                    ui.push_id("palettes", |ui| {
                        widgets::setup_ui::section(ui, "Palettes");
                        let refs: Vec<u32> = self.color_palette_group_manager.groups.iter().flat_map(|g| g.palette_ids.iter().copied()).collect();
                        self.color_palette_manager.show(ui, &refs);
                    });
                    ui.add_space(12.0);
                    ui.separator();
                    ui.push_id("palette_groups", |ui| {
                        widgets::setup_ui::section(ui, "Palette groups");
                        ui.colored_label(theme::TEXT_DIM, "A group is what the Palette Select node picks a palette from.");
                        self.color_palette_group_manager.show(ui, &self.color_palette_manager.palettes);
                    });
                }
                SetupTab::Gradients => self.gradient_preset_manager.show(ui),
                SetupTab::AudioInputs => {
                    let missing = self.missing_hardware();
                    rescan |= widgets::audio_input_list::show(ui, &mut self.audio_inputs, &missing);
                }
                SetupTab::Controllers => {
                    let missing = self.missing_hardware();
                    rescan |= widgets::input_controller_list::show(ui, &mut self.input_controllers, &missing);
                }
                SetupTab::DmxInputs => widgets::dmx_input_list::show(ui, &self.dmx_inputs),
                SetupTab::Mqtt => widgets::mqtt_list::show(ui, &self.mqtt),
            }
        });
        if rescan {
            self.rescan_hardware();
        }
    }

    /// Everything set up but not present: controllers, audio inputs, MIDI devices.
    pub(crate) fn missing_hardware(&self) -> Vec<String> {
        let mut missing = self.input_controllers.missing_controllers();
        missing.extend(self.audio_inputs.missing_inputs());
        missing.extend(self.midi_hub.missing_devices());
        missing
    }

    /// The one Rescan: the status bar and both hardware tabs call this.
    pub(crate) fn rescan_hardware(&mut self) {
        self.input_controllers.rescan();
        self.audio_inputs.force_rescan();
        self.midi_hub.rescan();
    }
}

/// Several frames selected: only what makes sense for all of them, the colour.
pub(crate) fn show_frames_colour_inspector(
    ui: &mut egui::Ui,
    graph: &mut widgets::nodes::NodeGraph,
    frame_ids: &[u64],
) {
    ui.heading(format!("{} frames selected", frame_ids.len()));
    ui.separator();
    let frames = graph.frames_mut();
    let Some(first_color) = frames.iter().find(|f| frame_ids.contains(&f.id)).map(|f| f.color) else {
        return;
    };
    ui.horizontal(|ui| {
        ui.label("Color");
        let mut rgb = [
            first_color.r() as f32 / 255.0,
            first_color.g() as f32 / 255.0,
            first_color.b() as f32 / 255.0,
        ];
        if ui.color_edit_button_rgb(&mut rgb).changed() {
            let color = egui::Color32::from_rgb(
                (rgb[0] * 255.0) as u8,
                (rgb[1] * 255.0) as u8,
                (rgb[2] * 255.0) as u8,
            );
            for frame in frames.iter_mut().filter(|f| frame_ids.contains(&f.id)) {
                frame.color = color;
            }
        }
    });
    ui.add_space(4.0);
    ui.colored_label(theme::TEXT_DIM, "Select one frame to edit its title and notes.");
}

/// Inline inspector for a selected decorative frame.
pub(crate) fn show_frame_inspector(
    ui: &mut egui::Ui,
    graph: &mut widgets::nodes::NodeGraph,
    frame_id: u64,
) {
    ui.heading("Frame");
    ui.separator();
    let frames = graph.frames_mut();
    let Some(frame) = frames.iter_mut().find(|f| f.id == frame_id) else {
        ui.label("Frame not found.");
        return;
    };
    ui.horizontal(|ui| {
        ui.label("Title");
        ui.add(egui::TextEdit::singleline(&mut frame.title).desired_width(160.0));
    });
    ui.horizontal(|ui| {
        ui.label("Color");
        let mut rgb = [
            frame.color.r() as f32 / 255.0,
            frame.color.g() as f32 / 255.0,
            frame.color.b() as f32 / 255.0,
        ];
        if ui.color_edit_button_rgb(&mut rgb).changed() {
            frame.color = egui::Color32::from_rgb(
                (rgb[0] * 255.0) as u8,
                (rgb[1] * 255.0) as u8,
                (rgb[2] * 255.0) as u8,
            );
        }
    });
    ui.label("Notes");
    ui.add(
        egui::TextEdit::multiline(&mut frame.notes)
            .desired_rows(4)
            .desired_width(f32::INFINITY),
    );
    ui.add_space(8.0);
    ui.colored_label(
        theme::TEXT_DIM,
        "Drag the title bar to move; the bottom-right corner to resize. Delete key removes the frame.",
    );
}
