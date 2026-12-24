//! The Session Announcement Protocol of RFC 2974: an SDP description sent to a
//! known group, again and again, and once more as a deletion.

use std::net::Ipv4Addr;

pub const PORT: u16 = 9875;
/// The administratively scoped group AES67 devices use, the global one, and
/// the organisation-local scope.
pub const GROUPS: [Ipv4Addr; 3] = [
    Ipv4Addr::new(239, 255, 255, 255),
    Ipv4Addr::new(224, 2, 127, 254),
    Ipv4Addr::new(239, 195, 255, 255),
];

#[derive(Debug, PartialEq, Eq)]
pub struct Announcement<'a> {
    pub deletion: bool,
    pub sdp: &'a str,
}

/// None for anything that cannot be read, encrypted and compressed included.
pub fn parse(data: &[u8]) -> Option<Announcement<'_>> {
    let flags = *data.first()?;
    if flags >> 5 != 1 || flags & 0b11 != 0 {
        return None;
    }
    let source_bytes = if flags & 0x10 != 0 { 16 } else { 4 };
    let auth_bytes = 4 * usize::from(*data.get(1)?);
    let mut payload = data.get(4 + source_bytes + auth_bytes..)?;
    // The payload type string is optional; without it the SDP starts at once.
    if !payload.starts_with(b"v=") && !payload.starts_with(b"o=") {
        let end = payload.iter().position(|&b| b == 0)?;
        if !payload[..end].eq_ignore_ascii_case(b"application/sdp") {
            return None;
        }
        payload = &payload[end + 1..];
    }
    Some(Announcement { deletion: flags & 0x04 != 0, sdp: std::str::from_utf8(payload).ok()? })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(flags: u8, auth_words: u8, payload: &[u8]) -> Vec<u8> {
        let mut p = vec![flags, auth_words, 0x12, 0x34, 10, 0, 0, 2];
        p.extend(std::iter::repeat_n(0xaa, 4 * usize::from(auth_words)));
        p.extend_from_slice(payload);
        p
    }

    #[test]
    fn with_and_without_payload_type_and_with_authentication() {
        for payload in [&b"application/sdp\0v=0\n"[..], b"v=0\n"] {
            for auth in [0, 2] {
                let data = packet(0x20, auth, payload);
                assert_eq!(parse(&data), Some(Announcement { deletion: false, sdp: "v=0\n" }));
            }
        }
    }

    #[test]
    fn deletion_and_refusals() {
        assert!(parse(&packet(0x24, 0, b"o=- 1 1 IN IP4 10.0.0.2\n")).unwrap().deletion);
        assert_eq!(parse(&packet(0x22, 0, b"v=0")), None);
        assert_eq!(parse(&packet(0x40, 0, b"v=0")), None);
        assert_eq!(parse(&packet(0x20, 0, b"text/plain\0hi")), None);
        assert_eq!(parse(&[0x20, 9, 0, 0]), None);
    }
}
