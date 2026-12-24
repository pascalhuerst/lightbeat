//! Dante multicast flows: the audio packet and the mDNS announcements.
//!
//! An independent implementation written from wire-format facts only. The
//! packet layout (a 9 byte header of kind, media clock seconds and sample
//! offset, then interleaved big-endian PCM) matches the public domain
//! project network-audio-controller (netaudio), which also documents the
//! channel records. The keys of the flow ("bundle") announcement were learned
//! by reading what the Inferno project (GPL-3) puts on the wire; no code of it
//! is used. None of this is an Audinate specification, and the announcement
//! format has not been checked against a real device.

use std::collections::HashMap;
use std::net::Ipv4Addr;

use super::{Encoding, MAX_CHANNELS};

pub const BUNDLE_SERVICE: &str = "_netaudio-bund._udp.local.";
pub const CHANNEL_SERVICE: &str = "_netaudio-chan._udp.local.";
const HEADER_BYTES: usize = 9;

/// The PCM of a flow packet, or None when it is too short or does not hold a
/// whole number of frames. The header is not needed without a media clock.
pub fn audio(datagram: &[u8], frame_bytes: usize) -> Option<&[u8]> {
    let pcm = datagram.get(HEADER_BYTES..)?;
    (!pcm.is_empty() && frame_bytes > 0 && pcm.len().is_multiple_of(frame_bytes)).then_some(pcm)
}

/// A multicast flow as announced: instance `<flow id>@<device>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bundle {
    pub device: String,
    pub flow: String,
    pub address: Ipv4Addr,
    pub port: u16,
    pub channels: u16,
    pub encoding: Encoding,
    pub sample_rate: u32,
}

pub fn bundle(instance: &str, txt: &HashMap<String, String>) -> Result<Bundle, String> {
    let (flow, device) = instance.rsplit_once('@').unwrap_or((instance, "unknown device"));
    let get = |key: &str| txt.get(key).ok_or_else(|| format!("no '{key}' entry"));
    let number = |key: &str| get(key)?.parse::<u32>().map_err(|_| format!("'{key}' is not a number"));
    let channels = u16::try_from(number("nchan")?)
        .ok()
        .filter(|c| (1..=MAX_CHANNELS).contains(c))
        .ok_or("impossible channel count")?;
    let bits = number("enc").or_else(|_| number("en"))?;
    Ok(Bundle {
        device: device.to_string(),
        flow: flow.to_string(),
        address: get("a.0")?.parse().map_err(|_| "'a.0' is not an IPv4 address")?,
        port: get("p.0")?.parse().map_err(|_| "'p.0' is not a port")?,
        channels,
        encoding: Encoding::from_bits(bits).ok_or_else(|| format!("unknown encoding {bits}"))?,
        sample_rate: number("rate")?,
    })
}

/// A transmit channel: instance `<channel>@<device>`. A `b.<flow id>` entry
/// says it is part of a multicast flow, at the 1-based position in the value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Channel {
    pub device: String,
    pub name: String,
    /// The factory name; a renamed channel is announced under both.
    pub factory: bool,
    pub flows: Vec<(String, u16)>,
}

pub fn channel(instance: &str, txt: &HashMap<String, String>) -> Option<Channel> {
    let (name, device) = instance.rsplit_once('@')?;
    let flows = txt
        .iter()
        .filter_map(|(key, value)| Some((key.strip_prefix("b.")?.to_string(), value.parse().ok()?)))
        .collect();
    Some(Channel {
        device: device.to_string(),
        name: name.to_string(),
        factory: txt.contains_key("default"),
        flows,
    })
}

/// The channel names of a flow in order, friendly names before factory ones.
pub fn channel_names<'a>(bundle: &Bundle, channels: impl Iterator<Item = &'a Channel>) -> Vec<String> {
    let mut at: Vec<(u16, bool, &str)> = channels
        .filter(|c| c.device == bundle.device)
        .flat_map(|c| {
            c.flows
                .iter()
                .filter(|(flow, _)| *flow == bundle.flow)
                .map(|(_, position)| (*position, c.factory, c.name.as_str()))
        })
        .collect();
    at.sort();
    at.dedup_by_key(|(position, ..)| *position);
    at.into_iter().map(|(.., name)| name.to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn txt(entries: &[(&str, &str)]) -> HashMap<String, String> {
        entries.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn a_packet_gives_its_audio_only_when_whole_frames_follow_the_header() {
        let mut packet = vec![2, 0, 0, 0, 1, 0, 0, 0, 48];
        assert_eq!(audio(&packet, 6), None);
        packet.extend_from_slice(&[1, 2, 3, 4, 5, 6]);
        assert_eq!(audio(&packet, 6), Some(&packet[9..]));
        assert_eq!(audio(&packet, 4), None);
        assert_eq!(audio(&packet[..5], 6), None);
        assert_eq!(audio(b"KEEPALIVE\0", 6), None);
    }

    #[test]
    fn bundle_announcement() {
        let entries = [("id", "3"), ("nchan", "2"), ("rate", "48000"), ("enc", "24"), ("a.0", "239.255.1.2"), ("p.0", "4321")];
        let b = bundle("3@Desk", &txt(&entries)).unwrap();
        assert_eq!((b.device.as_str(), b.flow.as_str(), b.channels, b.port), ("Desk", "3", 2, 4321));
        assert_eq!(b.encoding, Encoding::L24);
        assert!(bundle("3@Desk", &txt(&entries[..4])).unwrap_err().contains("a.0"));
        assert!(bundle("3@Desk", &txt(&[("nchan", "0")])).is_err());
    }

    #[test]
    fn channel_names_follow_their_position_in_the_flow() {
        let entries = [("id", "3"), ("nchan", "2"), ("rate", "48000"), ("enc", "24"), ("a.0", "239.255.1.2"), ("p.0", "4321")];
        let b = bundle("3@Desk", &txt(&entries)).unwrap();
        let channels = [
            channel("02@Desk", &txt(&[("b.3", "2"), ("default", "")])).unwrap(),
            channel("Right@Desk", &txt(&[("b.3", "2")])).unwrap(),
            channel("Left@Desk", &txt(&[("b.3", "1")])).unwrap(),
            channel("Other@Amp", &txt(&[("b.3", "1")])).unwrap(),
            channel("Solo@Desk", &txt(&[])).unwrap(),
        ];
        assert_eq!(channel_names(&b, channels.iter()), ["Left", "Right"]);
    }
}
