//! mDNS: announcing this instance while sharing is on, and browsing for others
//! while the Network window is open (or a linked setup is being watched).
//! The daemon thread belongs to mdns-sd; the UI thread only polls the browse
//! channel, which never blocks.

use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};

use super::SERVICE_TYPE;
use super::ids;
use super::peers::Found;

/// What an announcement says; a change means unregister and register again.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Announce {
    pub name: String,
    pub port: u16,
    pub instance_id: String,
}

#[derive(Default)]
pub struct Discovery {
    daemon: Option<ServiceDaemon>,
    announced: Option<(Announce, String)>,
    browse: Option<mdns_sd::Receiver<ServiceEvent>>,
    /// Why mDNS does not work here, to show in the window.
    pub error: Option<String>,
}

impl Discovery {
    /// Make the daemon, announcement and browsing match what is wanted.
    pub fn sync(&mut self, announce: Option<&Announce>, browse: bool) {
        if announce.is_none() && !browse {
            self.shutdown();
            return;
        }
        if self.daemon.is_none() {
            match ServiceDaemon::new() {
                Ok(d) => {
                    self.daemon = Some(d);
                    self.error = None;
                }
                Err(e) => {
                    self.error = Some(format!("Finding other instances is not available ({e}); use \"Connect to address\"."));
                    return;
                }
            }
        }
        let Some(daemon) = self.daemon.as_ref() else { return };

        let current = self.announced.as_ref().map(|(a, _)| a);
        if current != announce {
            if let Some((_, fullname)) = self.announced.take() {
                let _ = daemon.unregister(&fullname);
            }
            if let Some(a) = announce {
                match register(daemon, a) {
                    Ok(fullname) => self.announced = Some((a.clone(), fullname)),
                    Err(e) => self.error = Some(format!("Could not announce on the network ({e}).")),
                }
            }
        }

        if browse && self.browse.is_none() {
            match daemon.browse(SERVICE_TYPE) {
                Ok(rx) => self.browse = Some(rx),
                Err(e) => self.error = Some(format!("Could not look for other instances ({e}).")),
            }
        } else if !browse && self.browse.take().is_some() {
            let _ = daemon.stop_browse(SERVICE_TYPE);
        }
    }

    pub fn is_browsing(&self) -> bool {
        self.browse.is_some()
    }

    fn shutdown(&mut self) {
        self.announced = None;
        self.browse = None;
        if let Some(daemon) = self.daemon.take() {
            let _ = daemon.shutdown();
        }
    }

    pub fn stop(&mut self) {
        self.shutdown();
    }

    /// What browsing has seen since the last call.
    pub fn poll(&mut self) -> Vec<Event> {
        let Some(rx) = &self.browse else { return Vec::new() };
        rx.try_iter()
            .filter_map(|event| match event {
                ServiceEvent::ServiceResolved(service) => found_from(&service).map(Event::Found),
                ServiceEvent::ServiceRemoved(_, fullname) => Some(Event::Removed(fullname)),
                _ => None,
            })
            .collect()
    }
}

pub enum Event {
    Found(Found),
    Removed(String),
}

fn register(daemon: &ServiceDaemon, a: &Announce) -> Result<String, String> {
    let host = format!("{}.local.", ids::dns_label(&ids::host_name()));
    let properties = [("instance_id", a.instance_id.as_str()), ("version", crate::version::version())];
    // An empty address with auto-detection announces whatever the interfaces
    // have, and follows them when they change.
    let info = ServiceInfo::new(SERVICE_TYPE, &a.name, &host, "", a.port, &properties[..])
        .map_err(|e| e.to_string())?
        .enable_addr_auto();
    let fullname = info.get_fullname().to_string();
    daemon.register(info).map_err(|e| e.to_string())?;
    Ok(fullname)
}

/// IPv6 link-local addresses need a scope the HTTP client cannot take, so only
/// IPv4 is used.
fn found_from(service: &mdns_sd::ResolvedService) -> Option<Found> {
    let instance_id = service.get_property_val_str("instance_id")?.to_string();
    let mut addresses: Vec<std::net::IpAddr> = service.get_addresses_v4().into_iter().map(Into::into).collect();
    addresses.sort();
    let fullname = service.get_fullname().to_string();
    let instance = fullname.strip_suffix(SERVICE_TYPE).unwrap_or(&fullname).trim_end_matches('.');
    let name = mdns_sd::instance_name_unescaped(instance);
    Some(Found {
        instance_id,
        name,
        addresses,
        port: service.get_port(),
        version: service.get_property_val_str("version").unwrap_or_default().to_string(),
        manual: false,
        fullname: Some(fullname),
    })
}
