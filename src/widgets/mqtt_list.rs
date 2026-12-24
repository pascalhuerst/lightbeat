//! The "MQTT" page of the setup: brokers, the topics read from them, a live
//! view of what arrives, and Learn and Browse to add topics without typing.

use std::time::Duration;

use egui::{self, Color32, Ui};

use crate::mqtt::payload::Reading;
use crate::mqtt::{LEARN_SETTLE, LinkState, MqttConnection, MqttHub, MqttTopic, TopicStatus};
use crate::theme;
use crate::widgets::setup_ui::{self, ItemHeader, Live, Status};

/// The words every device page uses for where a connection stands.
fn link_status(c: &MqttConnection, link: &LinkState) -> Status {
    if !c.enabled {
        Status::Disabled
    } else if c.host.trim().is_empty() {
        Status::NoMapping
    } else if *link == LinkState::Connected {
        Status::Connected
    } else {
        Status::Waiting
    }
}

/// A sentence for what the connection is doing, and whether it is trouble.
fn link_text(c: &MqttConnection, link: &LinkState) -> (String, Option<Color32>) {
    if !c.enabled {
        return ("Not connecting: it is disabled.".to_string(), None);
    }
    if c.host.trim().is_empty() {
        return ("Not connecting: enter the broker's address.".to_string(), None);
    }
    match link {
        LinkState::Off | LinkState::Connecting => (format!("Connecting to {}:{}...", c.host.trim(), c.port), None),
        LinkState::Connected => (format!("Connected to {}:{}.", c.host.trim(), c.port), None),
        LinkState::Error(e) => (format!("{e} Trying again every few seconds."), Some(theme::SEM_DANGER)),
    }
}

/// What a topic shows: the payload as it came and what it became.
fn value_text(t: &TopicStatus) -> String {
    match (t.raw.is_empty(), t.value) {
        (true, _) => "no message yet".to_string(),
        (false, Some(v)) => format!("{}  ->  {v:.2}", t.raw),
        (false, None) => format!("{}  (not a number or on/off: set a key path for JSON)", t.raw),
    }
}

/// A copy with a fresh id, kept as is otherwise.
fn duplicate_connection(list: &mut Vec<MqttConnection>, id: u32) {
    let Some(pos) = list.iter().position(|c| c.id == id) else { return };
    let mut copy = list[pos].clone();
    copy.id = list.iter().map(|c| c.id).max().map_or(1, |m| m + 1);
    copy.name = setup_ui::copy_name(&copy.name);
    list.insert(pos + 1, copy);
}

/// A topic heard on the wire that the user asked to add.
struct Adding {
    connection: u32,
    topic: String,
    path: String,
    reading: Reading,
}

/// Where the Learn of one connection started, kept in egui's memory.
fn learn_key(id: u32) -> egui::Id {
    egui::Id::new(("mqtt_learn_topic", id))
}

pub fn show(ui: &mut Ui, hub: &MqttHub) {
    ui.colored_label(
        theme::TEXT_DIM,
        "An MQTT broker (Mosquitto, for example) that carries switches and sensors: ESPHome devices, Zigbee, Home Assistant. \
         Add the topics you want to read; MQTT Input nodes and Learn mapping use them. \
         The connection is plain TCP: TLS is not supported. This is for switches and sensors, not for anything beat-accurate.",
    );
    ui.separator();

    // Learn runs first so that what it adds is in the list drawn below.
    for id in hub.enabled_ids() {
        let Some(since) = ui.data(|d| d.get_temp::<u64>(learn_key(id))) else { continue };
        hub.watch(Some(id));
        ui.ctx().request_repaint_after(Duration::from_millis(50));
        let found = hub.events_since(since).into_iter().find_map(|e| (e.connection == id).then(|| hub.adopt(&e, LEARN_SETTLE)).flatten());
        if found.is_some() {
            ui.data_mut(|d| d.remove::<u64>(learn_key(id)));
        }
    }

    let mut connections = hub.export();
    let mut changed = false;
    let mut remove: Option<u32> = None;
    let mut duplicate: Option<u32> = None;
    let mut adding: Vec<Adding> = Vec::new();

    if connections.is_empty() {
        setup_ui::empty_state(ui, "No MQTT connections yet. Add one below.");
    }
    let open = setup_ui::open_by_default(connections.len());

    for c in &mut connections {
        let status = hub.status(c.id);
        let link = status.as_ref().map(|s| s.link.clone()).unwrap_or_default();
        let since_rx = status.as_ref().and_then(|s| s.last_rx).map(|t| t.elapsed().as_secs_f64());
        let title = if c.host.trim().is_empty() { c.name.clone() } else { format!("{} ({})", c.name, c.host.trim()) };
        let mut header = ItemHeader::new(&title, "Delete MQTT connection");
        header.duplicate = Some("Duplicate MQTT connection");
        header.enabled = Some(c.enabled);
        header.status = Some(link_status(c, &link));
        header.live = Some(Live::Activity { seconds_since: since_rx, what: "message" });
        let learning = ui.data(|d| d.get_temp::<u64>(learn_key(c.id))).is_some();
        let actions = setup_ui::item_header(ui, c.id, open, header, |ui| {
            changed |= setup_ui::name_field(ui, &mut c.name);
            ui.horizontal(|ui| {
                ui.label("Broker");
                changed |= ui.add(egui::TextEdit::singleline(&mut c.host).hint_text("address, for example 192.168.1.20").desired_width(190.0)).changed();
                ui.label(":");
                changed |= ui.add(egui::DragValue::new(&mut c.port).range(1..=65535)).changed();
            });
            ui.horizontal(|ui| {
                ui.label("User name");
                changed |= ui.add(egui::TextEdit::singleline(&mut c.username).hint_text("none").desired_width(110.0)).changed();
                ui.label("Password");
                changed |= ui.add(egui::TextEdit::singleline(&mut c.password).password(true).desired_width(110.0)).changed();
            });
            ui.colored_label(theme::TEXT_DIM, "The password is stored in setup.json in clear text, and in an exported setup.");
            ui.horizontal(|ui| {
                ui.label("Client id");
                changed |= ui.add(egui::TextEdit::singleline(&mut c.client_id).desired_width(110.0)).changed();
                ui.label("Learn filter");
                changed |= ui
                    .add(egui::TextEdit::singleline(&mut c.learn_filter).desired_width(150.0))
                    .on_hover_text("What Learn and Browse listen to. # is everything the broker has; kitchen/# only the topics under kitchen.")
                    .changed();
            });
            if c.client_id.trim().is_empty() {
                ui.colored_label(theme::SEM_WARNING, "A client id is needed; the broker may refuse an empty one.");
            }

            let (text, trouble) = link_text(c, &link);
            ui.colored_label(trouble.unwrap_or(theme::TEXT_DIM), text);
            if let Some(s) = &status {
                if let Some(notice) = &s.notice {
                    ui.colored_label(theme::SEM_WARNING, notice);
                }
                if link == LinkState::Connected {
                    ui.colored_label(theme::TEXT_DIM, format!("{:.0} messages/s", s.rate));
                }
            }

            setup_ui::section(ui, "Topics");
            let mut drop_topic: Option<usize> = None;
            if c.topics.is_empty() {
                setup_ui::empty_state(ui, "No topics yet. Use Learn topic and flip the switch, or Browse.");
            }
            for (i, t) in c.topics.iter_mut().enumerate() {
                let live = status.as_ref().and_then(|s| s.topics.iter().find(|ts| ts.id == t.id));
                ui.horizontal(|ui| {
                    let since = live.and_then(|l| l.last_rx).map(|r| r.elapsed().as_secs_f64());
                    setup_ui::activity_light(ui, since).on_hover_text(setup_ui::last_event_text(since, "message"));
                    changed |= ui.add(egui::TextEdit::singleline(&mut t.name).hint_text("name").desired_width(120.0)).changed();
                    changed |= ui.add(egui::TextEdit::singleline(&mut t.topic).hint_text("topic").desired_width(220.0)).changed();
                    if setup_ui::delete_button(ui, "Delete topic") {
                        drop_topic = Some(i);
                    }
                });
                ui.horizontal(|ui| {
                    ui.add_space(18.0);
                    egui::ComboBox::from_id_salt(("mqtt_kind", c.id, t.id))
                        .selected_text(if t.binary { "On / off" } else { "Level" })
                        .width(80.0)
                        .show_ui(ui, |ui| {
                            changed |= ui.selectable_value(&mut t.binary, true, "On / off").changed();
                            changed |= ui.selectable_value(&mut t.binary, false, "Level").changed();
                        })
                        .response
                        .on_hover_text("An on/off topic gives a switch (press and release); a level gives a value.");
                    changed |= ui
                        .add(egui::TextEdit::singleline(&mut t.value.path).hint_text("JSON key").desired_width(110.0))
                        .on_hover_text("For a JSON payload: the key to read, such as state or attributes.brightness. Empty when the payload is the value itself.")
                        .changed();
                    if !t.binary {
                        changed |= ui.add(egui::DragValue::new(&mut t.min).prefix("min ")).changed();
                        changed |= ui.add(egui::DragValue::new(&mut t.max).prefix("max ")).changed();
                        for (label, lo, hi) in [("0..1", 0.0, 1.0), ("0..100", 0.0, 100.0), ("0..255", 0.0, 255.0)] {
                            if ui.small_button(label).on_hover_text("Set min and max").clicked() {
                                t.min = lo;
                                t.max = hi;
                                changed = true;
                            }
                        }
                    }
                });
                if let Some(l) = live {
                    ui.horizontal(|ui| {
                        ui.add_space(18.0);
                        ui.colored_label(theme::TEXT, value_text(l)).on_hover_text(format!("{} changes", l.changes));
                    });
                }
                ui.add_space(2.0);
            }
            if let Some(i) = drop_topic {
                c.topics.remove(i);
                changed = true;
            }

            ui.horizontal(|ui| {
                if setup_ui::add_button(ui, "Add topic") {
                    let id = c.next_topic_id();
                    c.topics.push(MqttTopic::new(id));
                    changed = true;
                }
                let label = if learning { "Listening... (cancel)" } else { "Learn topic" };
                if ui
                    .selectable_label(learning, label)
                    .on_hover_text("Then flip the switch or move the sensor: the first topic under the learn filter that changes is added.")
                    .clicked()
                {
                    if learning {
                        ui.data_mut(|d| d.remove::<u64>(learn_key(c.id)));
                    } else {
                        let since = hub.latest_event_seq();
                        ui.data_mut(|d| d.insert_temp(learn_key(c.id), since));
                    }
                }
            });

            // What the broker has been saying, to pick from.
            egui::CollapsingHeader::new("Browse").id_salt(("mqtt_browse", c.id)).show(ui, |ui| {
                hub.watch(Some(c.id));
                ui.ctx().request_repaint_after(Duration::from_millis(100));
                let seen = hub.seen(c.id);
                if seen.is_empty() {
                    setup_ui::empty_state(ui, &format!("Nothing heard under {} in the last seconds.", c.learn_filter.trim()));
                }
                for s in seen {
                    ui.horizontal(|ui| {
                        let known = c.topics.iter().any(|t| t.topic == s.topic);
                        ui.add_enabled_ui(!known && s.reading.is_some(), |ui| {
                            if setup_ui::add_button(ui, "Add")
                                && let Some(reading) = s.reading
                            {
                                adding.push(Adding { connection: c.id, topic: s.topic.clone(), path: s.path.clone(), reading });
                            }
                        });
                        ui.colored_label(theme::TEXT, &s.topic);
                        ui.colored_label(theme::TEXT_DIM, &s.raw);
                    });
                }
            });
            ui.add_space(4.0);
        });
        if let Some(on) = actions.enabled {
            c.enabled = on;
            changed = true;
        }
        if actions.delete {
            remove = Some(c.id);
        }
        if actions.duplicate {
            duplicate = Some(c.id);
        }
    }

    if let Some(id) = remove {
        connections.retain(|c| c.id != id);
        ui.data_mut(|d| d.remove::<u64>(learn_key(id)));
        changed = true;
    }
    if let Some(id) = duplicate {
        duplicate_connection(&mut connections, id);
        changed = true;
    }
    ui.separator();
    if setup_ui::add_button(ui, "Add MQTT connection") {
        let id = connections.iter().map(|c| c.id).max().map_or(1, |m| m + 1);
        connections.push(MqttConnection::new(id, if connections.is_empty() { "Home".to_string() } else { format!("Broker {id}") }));
        changed = true;
    }
    if changed {
        hub.set_connections(&connections);
    }
    // After the list, so that an add goes onto what the user has just edited.
    for a in adding {
        hub.add_learned(a.connection, &a.topic, &a.path, a.reading);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connection(enabled: bool, host: &str) -> MqttConnection {
        let mut c = MqttConnection::new(1, "Home");
        c.enabled = enabled;
        c.host = host.into();
        c
    }

    #[test]
    fn status_words_follow_the_other_device_pages() {
        let up = LinkState::Connected;
        assert_eq!(link_status(&connection(false, "x"), &up), Status::Disabled);
        assert_eq!(link_status(&connection(true, " "), &up), Status::NoMapping);
        assert_eq!(link_status(&connection(true, "x"), &up), Status::Connected);
        assert_eq!(link_status(&connection(true, "x"), &LinkState::Connecting), Status::Waiting);
        assert_eq!(link_status(&connection(true, "x"), &LinkState::Error("no".into())), Status::Waiting);
    }

    #[test]
    fn the_link_is_worded_and_trouble_is_marked() {
        let c = connection(true, "broker");
        assert_eq!(link_text(&c, &LinkState::Connected).0, "Connected to broker:1883.");
        assert!(link_text(&c, &LinkState::Connecting).1.is_none());
        let (text, trouble) = link_text(&c, &LinkState::Error("Cannot connect.".into()));
        assert!(text.starts_with("Cannot connect.") && trouble.is_some());
        assert!(link_text(&connection(true, ""), &LinkState::Off).0.contains("address"));
    }

    #[test]
    fn a_topic_shows_what_came_and_what_it_became() {
        let mut t = TopicStatus { id: 1, raw: String::new(), value: None, word: false, last_rx: None, changes: 0 };
        assert_eq!(value_text(&t), "no message yet");
        t.raw = "ON".into();
        t.value = Some(1.0);
        assert_eq!(value_text(&t), "ON  ->  1.00");
        t.raw = "{\"a\":1}".into();
        t.value = None;
        assert!(value_text(&t).contains("key path"));
    }

    #[test]
    fn duplicate_copies_the_topics_with_a_fresh_connection_id() {
        let mut a = connection(true, "broker");
        a.id = 3;
        a.topics.push(MqttTopic::new(1));
        let mut list = vec![a];
        duplicate_connection(&mut list, 3);
        assert_eq!(list[1].id, 4);
        assert_eq!(list[1].name, "Home copy");
        assert_eq!(list[1].topics, list[0].topics);
    }
}
