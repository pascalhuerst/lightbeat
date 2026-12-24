//! The part of an SDP description (RFC 4566) that names an AES67 stream.

use std::net::Ipv4Addr;

use super::{Encoding, MAX_CHANNELS};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub name: String,
    pub address: Ipv4Addr,
    pub port: u16,
    pub payload_type: u8,
    pub encoding: Encoding,
    pub sample_rate: u32,
    pub channels: u16,
}

/// The `o=` line without its version number, which changes on every edit of
/// the same session.
pub fn origin(text: &str) -> Option<String> {
    let line = text.lines().find_map(|l| l.trim().strip_prefix("o="))?;
    let fields: Vec<&str> = line.split_whitespace().collect();
    (fields.len() >= 6).then(|| [fields[0], fields[1], fields[3], fields[4], fields[5]].join(" "))
}

/// The first audio stream that carries L16 or L24.
pub fn parse(text: &str) -> Result<Session, String> {
    let mut name = String::new();
    let mut session_address = None;
    // Per audio section: port, offered payload types, own address, rtpmaps.
    let mut media: Vec<(u16, Vec<u8>, Option<Ipv4Addr>, Vec<&str>)> = Vec::new();
    let mut in_other_media = false;
    for line in text.lines().map(str::trim) {
        let Some((kind, value)) = line.split_once('=') else { continue };
        match kind {
            "s" => name = value.to_string(),
            "m" => {
                let mut words = value.split_whitespace();
                in_other_media = words.next() != Some("audio");
                if !in_other_media {
                    let port = words.next().and_then(|p| p.split('/').next()?.parse().ok());
                    let port = port.ok_or("bad port")?;
                    let types = words.skip(1).filter_map(|t| t.parse().ok()).collect();
                    media.push((port, types, None, Vec::new()));
                }
            }
            "c" if !in_other_media => {
                let address = value
                    .strip_prefix("IN IP4 ")
                    .and_then(|a| a.split('/').next()?.trim().parse().ok());
                match media.last_mut() {
                    Some(section) => section.2 = address,
                    None => session_address = address,
                }
            }
            "a" if !in_other_media => {
                if let (Some(section), Some(map)) = (media.last_mut(), value.strip_prefix("rtpmap:")) {
                    section.3.push(map);
                }
            }
            _ => {}
        }
    }
    for (port, types, address, maps) in media {
        for map in maps {
            let Some((payload_type, format)) = map.split_once(' ') else { continue };
            let Ok(payload_type) = payload_type.parse::<u8>() else { continue };
            let mut parts = format.trim().split('/');
            let encoding = match parts.next() {
                Some(e) if e.eq_ignore_ascii_case("L24") => Encoding::L24,
                Some(e) if e.eq_ignore_ascii_case("L16") => Encoding::L16,
                _ => continue,
            };
            if !types.contains(&payload_type) {
                continue;
            }
            let Some(sample_rate) = parts.next().and_then(|r| r.parse().ok()) else { continue };
            let channels = match parts.next() {
                Some(c) => c.parse().ok().filter(|c| (1..=MAX_CHANNELS).contains(c)).ok_or("bad channel count")?,
                None => 1,
            };
            let address = address.or(session_address).ok_or("no IPv4 connection address")?;
            if name.trim().is_empty() || name == "-" {
                name = format!("{address}:{port}");
            }
            return Ok(Session { name, address, port, payload_type, encoding, sample_rate, channels });
        }
    }
    Err("no L16 or L24 audio stream".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "v=0\r\no=- 123 1 IN IP4 10.0.0.2\r\ns=Desk : 2\r\n";

    #[test]
    fn session_level_address() {
        let s = parse(&format!("{BASE}c=IN IP4 239.69.1.2/32\r\nm=audio 5004 RTP/AVP 97\r\na=rtpmap:97 L24/48000/2\r\n")).unwrap();
        assert_eq!(s.name, "Desk : 2");
        assert_eq!((s.address, s.port, s.payload_type), (Ipv4Addr::new(239, 69, 1, 2), 5004, 97));
        assert_eq!((s.encoding, s.sample_rate, s.channels), (Encoding::L24, 48_000, 2));
    }

    #[test]
    fn media_level_address_wins_and_the_right_rtpmap_is_picked() {
        let text = format!(
            "{BASE}c=IN IP4 239.1.1.1/32\nm=video 6000 RTP/AVP 96\nc=IN IP4 239.2.2.2\na=rtpmap:96 raw/90000\n\
             m=audio 5006 RTP/AVP 98 99\nc=IN IP4 239.3.3.3/15\na=rtpmap:98 AM824/48000/2\na=rtpmap:99 L16/44100\n"
        );
        let s = parse(&text).unwrap();
        assert_eq!((s.address, s.port, s.payload_type), (Ipv4Addr::new(239, 3, 3, 3), 5006, 99));
        assert_eq!((s.encoding, s.sample_rate, s.channels), (Encoding::L16, 44_100, 1));
    }

    #[test]
    fn unusable_descriptions() {
        assert!(parse(BASE).is_err());
        assert!(parse(&format!("{BASE}m=audio 5004 RTP/AVP 97\na=rtpmap:97 L24/48000/2\n")).is_err());
        assert!(parse(&format!("{BASE}c=IN IP4 239.1.1.1\nm=audio 5004 RTP/AVP 0\n")).is_err());
    }

    #[test]
    fn origin_ignores_the_version() {
        assert_eq!(origin("o=- 123 1 IN IP4 10.0.0.2"), origin("o=- 123 2 IN IP4 10.0.0.2"));
        assert_eq!(origin("s=x"), None);
    }
}
