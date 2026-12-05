//! The network settings, kept in settings.json (not in the setup: they belong
//! to this computer).

use serde::{Deserialize, Serialize};

use super::ids;

pub const DEFAULT_PORT: u16 = 7700;

/// The setup of another instance this one was loaded from, to notice when that
/// one has changed since.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct LinkedSetup {
    pub instance_id: String,
    pub name: String,
    pub setup_hash: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct NetworkConfig {
    /// Off until the user switches it on: nothing listens and nothing is
    /// announced while this is false.
    pub enabled: bool,
    /// What other instances see in their list.
    pub name: String,
    pub port: u16,
    /// Six digits, made on first enable and kept.
    pub pin: String,
    /// Random, made once per install; tells this instance from the others.
    pub instance_id: String,
    pub linked_setup: Option<LinkedSetup>,
}

impl Default for NetworkConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            name: ids::host_name(),
            port: DEFAULT_PORT,
            pin: String::new(),
            instance_id: String::new(),
            linked_setup: None,
        }
    }
}

impl NetworkConfig {
    /// Fill in what has to exist before anything is shared. True when
    /// something was made, so that the caller saves the settings.
    pub fn ensure_identity(&mut self) -> bool {
        let mut changed = false;
        if self.instance_id.is_empty() {
            self.instance_id = ids::new_instance_id();
            changed = true;
        }
        if self.name.trim().is_empty() {
            self.name = ids::host_name();
            changed = true;
        }
        if self.enabled && !ids::is_valid_pin(&self.pin) {
            self.pin = ids::new_pin();
            changed = true;
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_settings_file_has_it_switched_off() {
        let c: crate::config::AppConfig = serde_json::from_str(r#"{"snap_to_grid": true}"#).unwrap();
        assert!(!c.network.enabled);
        assert_eq!(c.network.port, DEFAULT_PORT);
        assert!(!c.network.name.is_empty());
    }

    #[test]
    fn identity_is_made_once_and_the_pin_only_when_enabled() {
        let mut c = NetworkConfig::default();
        assert!(c.ensure_identity());
        assert!(!c.instance_id.is_empty());
        assert!(c.pin.is_empty());
        let id = c.instance_id.clone();
        assert!(!c.ensure_identity());
        c.enabled = true;
        assert!(c.ensure_identity());
        let pin = c.pin.clone();
        assert!(ids::is_valid_pin(&pin));
        assert!(!c.ensure_identity());
        assert_eq!((c.instance_id, c.pin), (id, pin));
    }
}
