//! Just enough multicast DNS to find Dante flows: build a query, and read the
//! PTR and TXT records out of whatever answers pass by.
//!
//! Our own, because a Dante flow is found by asking for the TXT record of its
//! exact name (`<flow id>@<device>._netaudio-bund._udp.local`), which is what
//! receivers do, and a browsing library offers no such question. It also means
//! nothing has to be resolved: the group address and port are in that TXT
//! record, so SRV and A records are never needed.

use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};

pub const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);
pub const PORT: u16 = 5353;
pub const PTR: u16 = 12;
pub const TXT: u16 = 16;

const HEADER_BYTES: usize = 12;
const RESPONSE_FLAG: u8 = 0x80;
const MAX_LABEL: usize = 63;
/// Stays under one Ethernet frame, so a query is never fragmented.
const MAX_QUERY: usize = 1200;
/// A name is at most 255 bytes, so more pointers than this is a loop.
const MAX_JUMPS: usize = 64;

/// A name as its labels. A service instance is one label and may hold dots
/// and spaces, which is why names are never kept as dotted text.
pub type Name = Vec<String>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Data {
    Ptr(Name),
    /// Entries in order, keys in lower case; an entry without `=` has an empty value.
    Txt(Vec<(String, String)>),
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub name: Name,
    /// 0 says the record is withdrawn.
    pub ttl: u32,
    pub data: Data,
}

fn u16_at(packet: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*packet.get(at)?, *packet.get(at + 1)?]))
}

/// The name at `at` and where the data after it goes on.
fn name_at(packet: &[u8], at: usize) -> Option<(Name, usize)> {
    let mut labels = Name::new();
    let mut cursor = at;
    let mut after = None;
    for _ in 0..MAX_JUMPS {
        let length = usize::from(*packet.get(cursor)?);
        if length == 0 {
            return Some((labels, after.unwrap_or(cursor + 1)));
        }
        if length & 0xC0 == 0xC0 {
            let low = usize::from(*packet.get(cursor + 1)?);
            after.get_or_insert(cursor + 2);
            cursor = (length & 0x3F) << 8 | low;
        } else {
            let label = packet.get(cursor + 1..cursor + 1 + length)?;
            labels.push(String::from_utf8_lossy(label).into_owned());
            cursor += 1 + length;
        }
    }
    None
}

fn txt(data: &[u8]) -> Vec<(String, String)> {
    let mut entries = Vec::new();
    let mut rest = data;
    while let Some((&length, tail)) = rest.split_first() {
        let Some(entry) = tail.get(..usize::from(length)) else { break };
        rest = &tail[usize::from(length)..];
        let text = String::from_utf8_lossy(entry);
        let (key, value) = text.split_once('=').unwrap_or((&text, ""));
        if !key.is_empty() {
            entries.push((key.to_ascii_lowercase(), value.to_string()));
        }
    }
    entries
}

/// The records of a response, from all its sections (a responder puts the
/// TXT of a service it lists into the additional section). None for a query
/// and for a packet that is cut short.
pub fn parse(packet: &[u8]) -> Option<Vec<Record>> {
    if packet.len() < HEADER_BYTES || packet[2] & RESPONSE_FLAG == 0 {
        return None;
    }
    let questions = u16_at(packet, 4)?;
    let records = usize::from(u16_at(packet, 6)?) + usize::from(u16_at(packet, 8)?) + usize::from(u16_at(packet, 10)?);
    let mut at = HEADER_BYTES;
    for _ in 0..questions {
        at = name_at(packet, at)?.1 + 4;
    }
    let mut found = Vec::new();
    for _ in 0..records {
        let (name, after) = name_at(packet, at)?;
        let kind = u16_at(packet, after)?;
        let ttl = u32::from(u16_at(packet, after + 4)?) << 16 | u32::from(u16_at(packet, after + 6)?);
        let length = usize::from(u16_at(packet, after + 8)?);
        let start = after + 10;
        let rdata = packet.get(start..start + length)?;
        let data = match kind {
            PTR => name_at(packet, start).map_or(Data::Other, |(target, _)| Data::Ptr(target)),
            TXT => Data::Txt(txt(rdata)),
            _ => Data::Other,
        };
        found.push(Record { name, ttl, data });
        at = start + length;
    }
    Some(found)
}

/// Query packets asking for `kind` of each name; several when one would be
/// too large. A name with an impossible label is left out.
pub fn queries(questions: &[(Name, u16)]) -> Vec<Vec<u8>> {
    let mut packets = Vec::new();
    let mut body = Vec::new();
    let mut count = 0u16;
    let mut flush = |body: &mut Vec<u8>, count: &mut u16| {
        if *count > 0 {
            let mut packet = vec![0, 0, 0, 0];
            packet.extend_from_slice(&count.to_be_bytes());
            packet.extend_from_slice(&[0; 6]);
            packet.append(body);
            packets.push(packet);
            *count = 0;
        }
    };
    for (name, kind) in questions {
        if name.iter().any(|label| label.is_empty() || label.len() > MAX_LABEL) {
            continue;
        }
        let mut question = Vec::new();
        for label in name {
            // Checked above to fit the one length byte.
            question.push(label.len() as u8);
            question.extend_from_slice(label.as_bytes());
        }
        question.push(0);
        question.extend_from_slice(&kind.to_be_bytes());
        question.extend_from_slice(&[0, 1]);
        if body.len() + question.len() > MAX_QUERY {
            flush(&mut body, &mut count);
        }
        body.append(&mut question);
        count += 1;
    }
    flush(&mut body, &mut count);
    packets
}

/// Sends a query out of every local network, since nothing says which one
/// the audio devices are on.
pub fn ask(socket: &UdpSocket, packet: &[u8]) {
    let to = SocketAddrV4::new(GROUP, PORT);
    let interfaces = crate::dmx_input::artnet::local_interfaces();
    if interfaces.is_empty() {
        let _ = socket.send_to(packet, to);
    }
    for interface in interfaces {
        // A network that just went away fails here; the next round asks again.
        if socket2::SockRef::from(socket).set_multicast_if_v4(&interface.ip).is_ok() {
            let _ = socket.send_to(packet, to);
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn name(dotted: &[&str]) -> Name {
        dotted.iter().map(|l| l.to_string()).collect()
    }

    fn put_name(packet: &mut Vec<u8>, labels: &[&str]) {
        for label in labels {
            packet.push(label.len() as u8);
            packet.extend_from_slice(label.as_bytes());
        }
        packet.push(0);
    }

    /// A response with one record per entry: (name, type, ttl, rdata).
    pub fn response(records: &[(&[&str], u16, u32, Vec<u8>)]) -> Vec<u8> {
        let mut packet = vec![0, 0, 0x84, 0, 0, 0];
        packet.extend_from_slice(&(records.len() as u16).to_be_bytes());
        packet.extend_from_slice(&[0; 4]);
        for (labels, kind, ttl, rdata) in records {
            put_name(&mut packet, labels);
            packet.extend_from_slice(&kind.to_be_bytes());
            packet.extend_from_slice(&[0x80, 1]);
            packet.extend_from_slice(&ttl.to_be_bytes());
            packet.extend_from_slice(&(rdata.len() as u16).to_be_bytes());
            packet.extend_from_slice(rdata);
        }
        packet
    }

    /// A name as the data of a PTR record.
    pub fn name_data(labels: &[&str]) -> Vec<u8> {
        let mut data = Vec::new();
        put_name(&mut data, labels);
        data
    }

    pub fn txt_data(entries: &[&str]) -> Vec<u8> {
        let mut data = Vec::new();
        for entry in entries {
            data.push(entry.len() as u8);
            data.extend_from_slice(entry.as_bytes());
        }
        data
    }

    #[test]
    fn a_response_gives_its_txt_entries() {
        let labels: &[&str] = &["3@Desk.A 1", "_netaudio-bund", "_udp", "local"];
        let packet = response(&[(labels, TXT, 4500, txt_data(&["txtvers=1", "A.0=239.255.1.2", "default", "x=a=b"]))]);
        let records = parse(&packet).unwrap();
        assert_eq!(records[0].name, name(labels));
        assert_eq!(records[0].ttl, 4500);
        let pair = |k: &str, v: &str| (k.to_string(), v.to_string());
        assert_eq!(
            records[0].data,
            Data::Txt(vec![pair("txtvers", "1"), pair("a.0", "239.255.1.2"), pair("default", ""), pair("x", "a=b")])
        );
    }

    #[test]
    fn compressed_names_are_followed() {
        // One PTR record whose target ends in a pointer back to the record's own name.
        let mut packet = vec![0, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 0];
        put_name(&mut packet, &["_netaudio-chan", "_udp", "local"]);
        packet.extend_from_slice(&[0, 12, 0, 1, 0, 0, 0, 120]);
        let target = [&[7u8][..], b"L@Desk1", &[0xC0, 12]].concat();
        packet.extend_from_slice(&(target.len() as u16).to_be_bytes());
        packet.extend_from_slice(&target);
        let records = parse(&packet).unwrap();
        assert_eq!(records[0].data, Data::Ptr(name(&["L@Desk1", "_netaudio-chan", "_udp", "local"])));
    }

    #[test]
    fn queries_cut_packets_and_pointer_loops_are_refused() {
        assert_eq!(parse(&queries(&[(name(&["a", "local"]), TXT)])[0]), None);
        let whole = response(&[(&["a", "local"], TXT, 1, txt_data(&["k=v"]))]);
        assert_eq!(parse(&whole[..whole.len() - 1]), None);
        let mut looping = vec![0, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0xC0, 12];
        looping.extend_from_slice(&[0; 10]);
        assert_eq!(parse(&looping), None);
    }

    #[test]
    fn a_query_asks_for_each_name() {
        let packets = queries(&[
            (name(&["3@Desk", "_netaudio-bund", "_udp", "local"]), TXT),
            (name(&["x".repeat(64).as_str(), "local"]), TXT),
            (name(&["_netaudio-chan", "_udp", "local"]), PTR),
        ]);
        assert_eq!(packets.len(), 1);
        let packet = &packets[0];
        assert_eq!(&packet[..12], &[0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0]);
        let (first, after) = name_at(packet, 12).unwrap();
        assert_eq!(first, name(&["3@Desk", "_netaudio-bund", "_udp", "local"]));
        assert_eq!(&packet[after..after + 4], &[0, 16, 0, 1]);

        let many: Vec<(Name, u16)> = (0..100).map(|i| (name(&[&format!("{i}@{}", "d".repeat(40)), "local"]), TXT)).collect();
        let packets = queries(&many);
        assert!(packets.len() > 1 && packets.iter().all(|p| p.len() <= MAX_QUERY + 12));
        let asked: usize = packets.iter().map(|p| usize::from(u16_at(p, 4).unwrap())).sum();
        assert_eq!(asked, 100);
    }
}
