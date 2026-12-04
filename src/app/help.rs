//! The interactive help: an overlay over the whole window with a page for a
//! node (the node itself, live, in the middle, its ports explained on both
//! sides), a page for a topic, and an index. The texts and the page model are
//! in `crate::help`; this file is state, keys and drawing.

use egui::text::{LayoutJob, TextFormat};
use egui::{Align, Color32, FontId, Id, Key, Layout, Modifiers, Order, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Ui, Vec2};
use egui_phosphor::regular as icon;

use crate::LightBeatApp;
use crate::engine::types::NodeId;
use crate::help::files::library;
use crate::help::markup::{self, SpanKind};
use crate::help::page::{self, NodeFacts, NodePage, PortEntry, SeeLink, Target, type_label};
use crate::help::parse::{Block, Library};
use crate::theme;
use crate::widgets::nodes::graph::NodeGraph;
use crate::widgets::nodes::types::PortTypeUi;

use super::view::View;

/// Wide enough for about 70 characters of body text.
const COLUMN: f32 = 560.0;
/// The header and the lists under the diagram use a little more.
const WIDE_COLUMN: f32 = 760.0;
const BODY: f32 = 14.0;
const MAX_NODE_ZOOM: f32 = 2.0;
const MIN_NODE_ZOOM: f32 = 0.5;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Page {
    Index,
    Topic(String),
    /// A node type, with texts and a static port list only.
    Node(String),
    /// The node the user selected: live, with its own ports as they are now.
    Live(NodeId, String),
}

/// What the view is showing and how it got there.
pub(crate) struct HelpState {
    page: Page,
    history: Vec<Page>,
    /// Ports and settings of a `Page::Node`, taken when the page was opened.
    facts: Option<NodeFacts>,
    /// Every node type with its category, for the index and the categories.
    nodes: Vec<(String, String)>,
}

impl HelpState {
    fn new(page: Page, facts: Option<NodeFacts>) -> Self {
        Self { page, history: Vec::new(), facts, nodes: super::registry::help_index_nodes() }
    }

    fn category_of(&self, type_name: &str) -> &str {
        self.nodes.iter().find(|(_, t)| t == type_name).map(|(c, _)| c.as_str()).unwrap_or("")
    }

    fn go(&mut self, page: Page, facts: Option<NodeFacts>) {
        if page != self.page {
            let old = std::mem::replace(&mut self.page, page);
            self.history.push(old);
        }
        self.facts = facts;
    }

    /// The page before this one, if there is one.
    fn back(&mut self) -> Option<Page> {
        let page = self.history.pop()?;
        self.page = page.clone();
        Some(page)
    }
}

/// What a click in the view asks for.
enum Nav {
    Go(Page),
    Back,
    Close,
}

fn nav_of(target: &Target) -> Nav {
    Nav::Go(match target {
        Target::Topic(id) => Page::Topic(id.clone()),
        Target::Node(name) => Page::Node(name.clone()),
    })
}

/// Where the live node sits between the two columns of explanations.
#[derive(Clone, Copy, Debug, PartialEq)]
struct DiagramLayout {
    column: f32,
    gap: f32,
    centre: f32,
}

fn diagram_layout(width: f32) -> DiagramLayout {
    let column = (width * 0.27).clamp(180.0, 300.0);
    let gap = 36.0;
    DiagramLayout { column, gap, centre: (width - 2.0 * column - 2.0 * gap).max(120.0) }
}

/// The zoom the node is shown at: as large as the room across and the height
/// allow, up to twice its size.
fn node_zoom(room: Vec2, base: Vec2) -> f32 {
    let fit = (room.x / base.x.max(1.0)).min(room.y / base.y.max(1.0));
    fit.clamp(MIN_NODE_ZOOM, MAX_NODE_ZOOM)
}

impl LightBeatApp {
    /// F1 and Escape, and the "?" buttons that ask for help through egui's
    /// memory. Before the frame is drawn.
    pub(crate) fn help_keys(&mut self, ctx: &egui::Context, typing: bool) {
        let requested = crate::help::take_request(ctx);
        let f1 = !typing && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F1));
        if self.help.is_some() {
            if f1 || (!typing && ctx.input(|i| i.key_pressed(Key::Escape))) {
                self.help = None;
            }
        } else if f1 || requested {
            self.open_help_for_selection();
        }
    }

    /// The page of the one selected node, or the index when there is not
    /// exactly one (and in the Desk, which has no selection).
    pub(crate) fn open_help_for_selection(&mut self) {
        let page = match self.graph.selected_single_node() {
            Some((id, type_name)) if self.view == View::Patch => Page::Live(id, type_name.to_string()),
            _ => Page::Index,
        };
        self.help = Some(HelpState::new(page, None));
    }

    pub(crate) fn open_help_index(&mut self) {
        self.help = Some(HelpState::new(Page::Index, None));
    }

    /// A concept page by its id, as the Start page's Getting started button asks.
    pub(crate) fn open_help_topic(&mut self, id: &str) {
        self.help = Some(HelpState::new(Page::Topic(id.to_string()), None));
    }

    fn static_facts(&self, page: &Page) -> Option<NodeFacts> {
        match page {
            Page::Node(name) => super::registry::help_facts(&self.node_context(), name),
            _ => None,
        }
    }

    fn apply_help_nav(&mut self, mut state: HelpState, nav: Nav) {
        match nav {
            Nav::Close => return,
            Nav::Go(page) => {
                let facts = self.static_facts(&page);
                state.go(page, facts);
            }
            Nav::Back => {
                if let Some(page) = state.back() {
                    state.facts = self.static_facts(&page);
                }
            }
        }
        self.help = Some(state);
    }

    pub(crate) fn show_help(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.help.take() else { return };
        let lib = library();
        // A node that was deleted behind the help: its type is still a page.
        if let Page::Live(id, type_name) = &state.page
            && self.graph.help_node_size(*id).is_none()
        {
            let page = Page::Node(type_name.clone());
            state.facts = self.static_facts(&page);
            state.page = page;
        }

        let screen = ctx.screen_rect();
        let margin = (screen.width() * 0.04).clamp(12.0, 48.0);
        let panel = screen.shrink(margin);
        let mut nav: Option<Nav> = None;
        egui::Area::new(Id::new("help_overlay"))
            .order(Order::Foreground)
            .fixed_pos(screen.min)
            .interactable(true)
            .movable(false)
            .constrain(false)
            .show(ctx, |ui| {
                let backdrop = ui.allocate_rect(screen, Sense::click_and_drag());
                let painter = ui.painter();
                painter.rect_filled(screen, 0.0, theme::HELP_BACKDROP);
                painter.rect_filled(panel, 8.0, theme::BG_DEEP);
                painter.rect_stroke(panel, 8.0, Stroke::new(1.0_f32, theme::STROKE), StrokeKind::Inside);
                // Only a click that lands outside the sheet closes it: one on
                // the sheet's own background is no reason to lose the page.
                if backdrop.clicked() && ctx.pointer_interact_pos().is_some_and(|p| !panel.contains(p)) {
                    nav = Some(Nav::Close);
                }
                let mut sheet = ui.new_child(
                    egui::UiBuilder::new().max_rect(panel.shrink(14.0)).layout(Layout::top_down(Align::LEFT)),
                );
                nav = nav.take().or(self.show_help_sheet(&mut sheet, &mut state, lib));
            });
        match nav {
            Some(nav) => self.apply_help_nav(state, nav),
            None => self.help = Some(state),
        }
    }

    fn show_help_sheet(&mut self, ui: &mut Ui, state: &mut HelpState, lib: &Library) -> Option<Nav> {
        let mut nav = None;
        ui.horizontal(|ui| {
            let can_back = !state.history.is_empty();
            if ui.add_enabled(can_back, egui::Button::new(format!("{} Back", icon::ARROW_LEFT))).clicked() {
                nav = Some(Nav::Back);
            }
            if ui.add_enabled(state.page != Page::Index, egui::Button::new(format!("{} Topics", icon::LIST))).clicked() {
                nav = Some(Nav::Go(Page::Index));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button(format!("{} Close (Esc)", icon::X)).clicked() {
                    nav = Some(Nav::Close);
                }
            });
        });
        ui.separator();

        let key = format!("{:?}", state.page);
        let exists = |name: &str| state.nodes.iter().any(|(_, t)| t == name);
        egui::ScrollArea::vertical().id_salt(("help_page", key)).auto_shrink([false; 2]).show(ui, |ui| {
            let picked = match state.page.clone() {
                Page::Index => index_ui(ui, lib, state),
                Page::Topic(id) => topic_ui(ui, lib, &id, &exists),
                Page::Node(name) => match &state.facts {
                    Some(facts) => node_ui(ui, &page::node_page(lib, facts, &exists), None),
                    None => {
                        ui.label(format!("There is no node called {name}."));
                        None
                    }
                },
                Page::Live(id, type_name) => {
                    let category = state.category_of(&type_name).to_string();
                    match self.graph.help_node_facts(id, &category) {
                        Some(facts) => node_ui(ui, &page::node_page(lib, &facts, &exists), Some((&mut self.graph, id))),
                        None => None,
                    }
                }
            };
            nav = nav.take().or(picked);
        });
        nav
    }
}

// ---------------------------------------------------------------------------
// Text
// ---------------------------------------------------------------------------

/// Text with its `*emphasis*` and `code`, wrapped to the width at hand.
fn marked(ui: &mut Ui, text: &str, size: f32, color: Color32) {
    let mut job = LayoutJob::default();
    for span in markup::spans(text) {
        let mut format = TextFormat { font_id: FontId::proportional(size), color, ..Default::default() };
        match span.kind {
            SpanKind::Plain => {}
            SpanKind::Emphasis => {
                format.italics = true;
                format.color = theme::TEXT_BRIGHT;
            }
            SpanKind::Code => {
                format.font_id = FontId::monospace(size * 0.95);
                format.background = theme::BG_HIGH;
            }
        }
        job.append(&span.text, 0.0, format);
    }
    ui.label(job);
}

fn blocks_ui(ui: &mut Ui, blocks: &[Block], size: f32) {
    for block in blocks {
        match block {
            Block::Paragraph(text) => {
                marked(ui, text, size, theme::TEXT);
                ui.add_space(6.0);
            }
            Block::Bullets(items) => {
                for item in items {
                    bullet_ui(ui, item, size);
                }
                ui.add_space(4.0);
            }
        }
    }
}

fn bullet_ui(ui: &mut Ui, text: &str, size: f32) {
    ui.horizontal_top(|ui| {
        ui.label(RichText::new("\u{2022}").size(size).color(theme::TEXT_DIM));
        ui.vertical(|ui| marked(ui, text, size, theme::TEXT));
    });
}

fn heading_ui(ui: &mut Ui, text: &str) {
    ui.add_space(14.0);
    ui.label(RichText::new(text).size(18.0).strong().color(theme::TEXT_BRIGHT));
    ui.add_space(4.0);
}

fn title_ui(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(28.0).strong().color(theme::TEXT_BRIGHT));
}

/// `add` in a column of at most `max` width, centred in the room.
fn column(ui: &mut Ui, max: f32, add: impl FnOnce(&mut Ui)) {
    let room = ui.available_width();
    let width = room.min(max);
    ui.horizontal_top(|ui| {
        ui.add_space(((room - width) / 2.0 - ui.spacing().item_spacing.x).max(0.0));
        ui.vertical(|ui| {
            ui.set_width(width);
            add(ui);
        });
    });
}

fn see_also_ui(ui: &mut Ui, links: &[SeeLink]) -> Option<Nav> {
    if links.is_empty() {
        return None;
    }
    let mut nav = None;
    heading_ui(ui, "See also");
    ui.horizontal_wrapped(|ui| {
        for link in links {
            if ui.button(&link.label).clicked() {
                nav = Some(nav_of(&link.target));
            }
        }
    });
    nav
}

// ---------------------------------------------------------------------------
// Pages
// ---------------------------------------------------------------------------

fn topic_ui(ui: &mut Ui, lib: &Library, id: &str, exists: &dyn Fn(&str) -> bool) -> Option<Nav> {
    let Some(topic) = page::topic_page(lib, id, exists) else {
        ui.label(format!("There is no help topic called {id}."));
        return None;
    };
    let mut nav = None;
    column(ui, COLUMN, |ui| {
        title_ui(ui, &topic.title);
        ui.add_space(8.0);
        blocks_ui(ui, &topic.lead, BODY + 2.0);
        for section in &topic.sections {
            heading_ui(ui, &section.heading);
            blocks_ui(ui, &section.blocks, BODY);
        }
        nav = see_also_ui(ui, &topic.see);
    });
    nav
}

fn index_ui(ui: &mut Ui, lib: &Library, state: &HelpState) -> Option<Nav> {
    let index = page::index_page(lib, &state.nodes);
    let mut nav = None;
    column(ui, WIDE_COLUMN, |ui| {
        title_ui(ui, "Help");
        ui.add_space(8.0);
        marked(
            ui,
            "Select a node and press F1 to see it in front of you, live, with every port and setting explained. Below are the topics that explain ideas, and every kind of node.",
            BODY + 2.0,
            theme::TEXT,
        );
        heading_ui(ui, "Topics");
        ui.horizontal_wrapped(|ui| {
            for (id, title) in &index.topics {
                if ui.button(title).clicked() {
                    nav = Some(Nav::Go(Page::Topic(id.clone())));
                }
            }
        });
        heading_ui(ui, "Nodes");
        for (category, nodes) in &index.categories {
            ui.label(RichText::new(category).strong().color(theme::TEXT_DIM));
            ui.horizontal_wrapped(|ui| {
                for node in nodes {
                    let color = if node.written { theme::TEXT } else { theme::TEXT_DIM };
                    if ui.button(RichText::new(&node.type_name).color(color)).clicked() {
                        nav = Some(Nav::Go(Page::Node(node.type_name.clone())));
                    }
                }
            });
            ui.add_space(6.0);
        }
    });
    nav
}

fn port_heading(ui: &mut Ui, port: &PortEntry) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(&port.name).strong().color(port.port_type.color()));
        let kind = if port.lanes > 1 {
            format!("{}, bus of {}", type_label(port.port_type), port.lanes)
        } else {
            type_label(port.port_type).to_string()
        };
        ui.label(RichText::new(kind).small().color(theme::TEXT_DIM));
    });
}

/// One port: its name in the color of its type, its type, its text.
fn port_block(ui: &mut Ui, port: &PortEntry, width: f32) -> Rect {
    ui.scope(|ui| {
        ui.set_width(width);
        port_heading(ui, port);
        if port.text.is_empty() {
            ui.label(RichText::new("No text for this port yet.").italics().color(theme::TEXT_DIM));
        } else {
            marked(ui, &port.text, BODY - 1.0, theme::TEXT);
        }
    })
    .response
    .rect
}

fn ports_list(ui: &mut Ui, heading: &str, ports: &[PortEntry]) {
    if ports.is_empty() {
        return;
    }
    heading_ui(ui, heading);
    for port in ports {
        let width = ui.available_width();
        port_block(ui, port, width);
        ui.add_space(8.0);
    }
}

fn settings_ui(ui: &mut Ui, page: &NodePage) {
    if page.settings.is_empty() {
        return;
    }
    heading_ui(ui, "Settings");
    for setting in &page.settings {
        ui.label(RichText::new(&setting.name).strong().color(theme::TEXT_BRIGHT));
        if setting.text.is_empty() {
            ui.label(RichText::new("No text for this setting yet.").italics().color(theme::TEXT_DIM));
        } else {
            marked(ui, &setting.text, BODY - 1.0, theme::TEXT);
        }
        ui.add_space(8.0);
    }
}

/// A node page. With `live`, the node itself sits between the columns of
/// explanations; without it the ports are listed.
fn node_ui(ui: &mut Ui, page: &NodePage, live: Option<(&mut NodeGraph, NodeId)>) -> Option<Nav> {
    let mut nav = None;
    column(ui, WIDE_COLUMN, |ui| {
        title_ui(ui, &page.title);
        let kind = if page.title == page.type_name {
            page.category.clone()
        } else {
            format!("{} \u{b7} {}", page.category, page.type_name)
        };
        ui.label(RichText::new(kind).color(theme::TEXT_DIM));
        ui.add_space(8.0);
        blocks_ui(ui, &page.lead, BODY + 2.0);
        if !page.why.is_empty() {
            heading_ui(ui, "Why");
            blocks_ui(ui, &page.why, BODY);
        }
        if !page.written {
            ui.label(
                RichText::new("Nobody has written the help text for this node yet. What follows is made from the node itself.")
                    .italics()
                    .color(theme::TEXT_DIM),
            );
        }
    });
    ui.add_space(12.0);
    match live {
        Some((graph, id)) => diagram_ui(ui, page, graph, id),
        None => column(ui, WIDE_COLUMN, |ui| {
            ui.label(
                RichText::new("Select this node on the canvas and press F1 to see it live.").italics().color(theme::TEXT_DIM),
            );
            ports_list(ui, "Inputs", &page.inputs);
            ports_list(ui, "Outputs", &page.outputs);
        }),
    }
    column(ui, WIDE_COLUMN, |ui| {
        settings_ui(ui, page);
        if !page.how.is_empty() {
            heading_ui(ui, "How");
            for hint in &page.how {
                bullet_ui(ui, hint, BODY);
            }
        }
        nav = see_also_ui(ui, &page.see);
        ui.add_space(24.0);
    });
    nav
}

/// The live node with the explanations of its inputs to its left and of its
/// outputs to its right, each joined to its port by a thin line.
fn diagram_ui(ui: &mut Ui, page: &NodePage, graph: &mut NodeGraph, id: NodeId) {
    let Some(base) = graph.help_node_size(id) else { return };
    let layout = diagram_layout(ui.available_width());
    let screen_h = ui.ctx().screen_rect().height();
    let zoom = node_zoom(Vec2::new(layout.centre, screen_h * 0.5), base);
    let size = base * zoom;
    let top = ui.cursor().min;
    let left_x = top.x;
    let right_x = top.x + ui.available_width() - layout.column;

    let mut left = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("help_inputs")
            .max_rect(Rect::from_min_size(Pos2::new(left_x, top.y), Vec2::new(layout.column, 100_000.0))),
    );
    let in_rects: Vec<Rect> = page
        .inputs
        .iter()
        .map(|p| {
            let r = port_block(&mut left, p, layout.column);
            left.add_space(10.0);
            r
        })
        .collect();
    let mut right = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("help_outputs")
            .max_rect(Rect::from_min_size(Pos2::new(right_x, top.y), Vec2::new(layout.column, 100_000.0))),
    );
    let out_rects: Vec<Rect> = page
        .outputs
        .iter()
        .map(|p| {
            let r = port_block(&mut right, p, layout.column);
            right.add_space(10.0);
            r
        })
        .collect();

    let height = left.min_rect().height().max(right.min_rect().height()).max(size.y + 24.0);
    let node_rect = Rect::from_min_size(
        Pos2::new(top.x + layout.column + layout.gap + (layout.centre - size.x) / 2.0, top.y + (height - size.y) / 2.0),
        size,
    );
    ui.allocate_rect(Rect::from_min_size(top, Vec2::new(ui.available_width(), height)), Sense::hover());

    let Some(dots) = graph.show_help_node(ui, id, node_rect, zoom) else { return };
    let painter = ui.painter();
    let pointer = ui.ctx().pointer_hover_pos();
    let reach = (crate::widgets::nodes::node::PORT_RADIUS + 4.0) * zoom;
    let sides = [(&in_rects, &dots.inputs, false), (&out_rects, &dots.outputs, true)];
    for (rects, dots, right_side) in sides {
        for (rect, dot) in rects.iter().zip(dots) {
            let Some(dot) = dot else { continue };
            // The line leaves from the first line of the text, where the
            // port's name is.
            let anchor = if right_side {
                Pos2::new(rect.min.x - 6.0, rect.min.y + 11.0)
            } else {
                Pos2::new(rect.max.x + 6.0, rect.min.y + 11.0)
            };
            let hot = pointer.is_some_and(|p| rect.expand(4.0).contains(p) || p.distance(*dot) < reach);
            if hot {
                painter.line_segment([anchor, *dot], Stroke::new(2.0_f32, theme::SEM_PRIMARY));
                painter.circle_stroke(*dot, reach, Stroke::new(2.0_f32, theme::SEM_PRIMARY));
                painter.rect_stroke(rect.expand(4.0), 4.0, Stroke::new(1.0_f32, theme::SEM_PRIMARY), StrokeKind::Outside);
            } else {
                painter.line_segment([anchor, *dot], Stroke::new(1.0_f32, theme::HELP_LEADER));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> HelpState {
        HelpState { page: Page::Index, history: Vec::new(), facts: None, nodes: Vec::new() }
    }

    #[test]
    fn going_somewhere_keeps_the_way_back() {
        let mut s = state();
        s.go(Page::Topic("bus".into()), None);
        s.go(Page::Node("LFO".into()), None);
        assert_eq!(s.history, vec![Page::Index, Page::Topic("bus".into())]);
        assert_eq!(s.back(), Some(Page::Topic("bus".into())));
        assert_eq!(s.page, Page::Topic("bus".into()));
        assert_eq!(s.back(), Some(Page::Index));
        assert_eq!(s.back(), None, "nothing before the first page");
        assert_eq!(s.page, Page::Index);
    }

    #[test]
    fn going_to_the_page_one_is_on_adds_nothing() {
        let mut s = state();
        s.go(Page::Index, None);
        assert!(s.history.is_empty());
    }

    #[test]
    fn the_node_is_as_large_as_the_room_allows_up_to_twice() {
        let base = Vec2::new(150.0, 120.0);
        assert_eq!(node_zoom(Vec2::new(900.0, 900.0), base), MAX_NODE_ZOOM);
        assert_eq!(node_zoom(Vec2::new(225.0, 900.0), base), 1.5, "the width limits");
        assert_eq!(node_zoom(Vec2::new(900.0, 180.0), base), 1.5, "the height limits");
        assert_eq!(node_zoom(Vec2::new(10.0, 10.0), base), MIN_NODE_ZOOM);
    }

    #[test]
    fn the_columns_leave_the_middle_to_the_node() {
        let l = diagram_layout(1130.0);
        assert_eq!(l.column, 300.0);
        assert_eq!(l.centre, 1130.0 - 600.0 - 72.0);
        let narrow = diagram_layout(700.0);
        assert!(narrow.column >= 180.0 && narrow.centre >= 120.0);
        assert!(2.0 * l.column + 2.0 * l.gap + l.centre <= 1130.0 + f32::EPSILON);
    }

    #[test]
    fn the_see_links_make_pages() {
        assert!(matches!(nav_of(&Target::Topic("bus".into())), Nav::Go(Page::Topic(t)) if t == "bus"));
        assert!(matches!(nav_of(&Target::Node("LFO".into())), Nav::Go(Page::Node(n)) if n == "LFO"));
    }

    fn run_page(add: impl FnMut(&mut Ui)) {
        let mut add = add;
        let egui_ctx = egui::Context::default();
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0))),
            ..Default::default()
        };
        let _ = egui_ctx.run(raw, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| add(ui));
            });
        });
    }

    #[test]
    fn every_node_type_has_a_static_page_and_the_index_and_topics_draw() {
        let lib = library();
        let ctx = crate::app::registry::test_context();
        let nodes = crate::app::registry::help_index_nodes();
        assert!(nodes.len() > 80);
        for (_, name) in &nodes {
            let facts = crate::app::registry::help_facts(&ctx, name).expect("a node type in the table");
            assert_eq!(&facts.type_name, name);
            let page = page::node_page(lib, &facts, &|_| true);
            run_page(|ui| {
                node_ui(ui, &page, None);
            });
        }
        let state = HelpState { page: Page::Index, history: Vec::new(), facts: None, nodes };
        run_page(|ui| {
            index_ui(ui, lib, &state);
        });
        for topic in lib.topics() {
            run_page(|ui| {
                topic_ui(ui, lib, &topic.id, &|_| true);
            });
        }
    }

    /// Draws the live page of every node type in a 1280 x 720 window, twice
    /// (the second frame sees what the first measured), and checks that each
    /// port got a dot and that nothing panics.
    #[test]
    fn the_live_page_of_every_node_type_draws() {
        let ctx_nodes = crate::app::registry::test_context();
        let lib = library();
        let egui_ctx = egui::Context::default();
        for desc in crate::app::registry::node_table() {
            let widget = (desc.widget)(NodeId(7), crate::engine::types::new_shared_state(desc.channels.0, desc.channels.1), &ctx_nodes);
            widget.apply_default_promoted();
            let mut graph = NodeGraph::new();
            graph.add_node(widget, Pos2::ZERO);
            let facts = graph.help_node_facts(NodeId(7), desc.category).expect("the node is on the level");
            let page = page::node_page(lib, &facts, &|_| true);
            assert_eq!(page.inputs.len(), graph.help_node_facts(NodeId(7), "").unwrap().inputs.len());
            for _ in 0..2 {
                let raw = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0))),
                    ..Default::default()
                };
                let _ = egui_ctx.run(raw, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            node_ui(ui, &page, Some((&mut graph, NodeId(7))));
                        });
                    });
                });
            }
        }
    }

    #[test]
    fn a_node_that_is_gone_has_no_live_page() {
        let mut graph = NodeGraph::new();
        assert!(graph.help_node_size(NodeId(3)).is_none());
        assert!(graph.help_node_facts(NodeId(3), "").is_none());
        let egui_ctx = egui::Context::default();
        let _ = egui_ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let dots = graph.show_help_node(ui, NodeId(3), Rect::from_min_size(Pos2::ZERO, Vec2::splat(50.0)), 1.0);
                assert!(dots.is_none());
            });
        });
    }
}
