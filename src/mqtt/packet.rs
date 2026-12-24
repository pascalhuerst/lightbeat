//! The part of MQTT 3.1.1 LightBeat speaks: CONNECT, SUBSCRIBE, UNSUBSCRIBE,
//! PUBLISH at QoS 0, keep-alive pings and DISCONNECT, and the answers a
//! broker gives. A small codec of our own keeps an async runtime out of the
//! build; the bytes are checked against the specification's examples in the
//! tests below.

/// A packet longer than this (header included) is skipped instead of held in
/// memory: a camera image published under a `#` filter is not ours to buffer.
pub const MAX_PACKET: usize = 1 << 20;

#[derive(Debug, Clone, PartialEq)]
pub struct Connect {
    pub client_id: String,
    /// Seconds the broker waits for a sign of life before it drops us.
    pub keep_alive: u16,
    pub username: Option<String>,
    pub password: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Publish {
    pub topic: String,
    pub payload: Vec<u8>,
    pub retain: bool,
    /// Only used by a broker that delivers above QoS 0, which we never ask for.
    pub qos: u8,
    pub packet_id: Option<u16>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Packet {
    Connect(Connect),
    ConnAck { code: u8 },
    Publish(Publish),
    /// Filters with the QoS asked for.
    Subscribe { id: u16, filters: Vec<(String, u8)> },
    SubAck { id: u16, codes: Vec<u8> },
    Unsubscribe { id: u16, filters: Vec<String> },
    UnsubAck { id: u16 },
    PingReq,
    PingResp,
    Disconnect,
    /// A packet type we neither send nor need (PUBACK and the QoS 2 steps).
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodecError {
    Malformed(&'static str),
    /// A packet over `MAX_PACKET`; the number is its full length in bytes, so
    /// the reader can skip it.
    TooLarge(usize),
}

impl std::fmt::Display for CodecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CodecError::Malformed(what) => write!(f, "malformed MQTT packet ({what})"),
            CodecError::TooLarge(n) => write!(f, "MQTT packet of {n} bytes is too large"),
        }
    }
}

// -- encoding ----------------------------------------------------------------

/// The remaining-length field: seven bits a byte, the high bit says more follow.
pub fn encode_remaining_length(mut n: usize, out: &mut Vec<u8>) {
    loop {
        let byte = (n % 128) as u8;
        n /= 128;
        if n > 0 {
            out.push(byte | 0x80);
        } else {
            out.push(byte);
            return;
        }
    }
}

/// A length-prefixed string. A string past what the two length bytes can say
/// is cut; no topic is that long.
fn put_str(s: &str, out: &mut Vec<u8>) {
    let bytes = s.as_bytes();
    let n = u16::try_from(bytes.len()).unwrap_or(u16::MAX);
    out.extend_from_slice(&n.to_be_bytes());
    out.extend_from_slice(&bytes[..usize::from(n)]);
}

fn frame(first: u8, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 5);
    out.push(first);
    encode_remaining_length(body.len(), &mut out);
    out.extend_from_slice(body);
    out
}

impl Packet {
    pub fn encode(&self) -> Vec<u8> {
        match self {
            Packet::Connect(c) => {
                let mut body = Vec::new();
                put_str("MQTT", &mut body);
                body.push(4);
                // Clean session; user name and password flags as given.
                let flags = 0x02 | (u8::from(c.username.is_some()) << 7) | (u8::from(c.password.is_some()) << 6);
                body.push(flags);
                body.extend_from_slice(&c.keep_alive.to_be_bytes());
                put_str(&c.client_id, &mut body);
                if let Some(u) = &c.username {
                    put_str(u, &mut body);
                }
                if let Some(p) = &c.password {
                    put_str(p, &mut body);
                }
                frame(0x10, &body)
            }
            Packet::ConnAck { code } => frame(0x20, &[0, *code]),
            Packet::Publish(p) => {
                let mut body = Vec::new();
                put_str(&p.topic, &mut body);
                if let Some(id) = p.packet_id {
                    body.extend_from_slice(&id.to_be_bytes());
                }
                body.extend_from_slice(&p.payload);
                frame(0x30 | ((p.qos & 3) << 1) | u8::from(p.retain), &body)
            }
            Packet::Subscribe { id, filters } => {
                let mut body = id.to_be_bytes().to_vec();
                for (filter, qos) in filters {
                    put_str(filter, &mut body);
                    body.push(*qos);
                }
                frame(0x82, &body)
            }
            Packet::SubAck { id, codes } => {
                let mut body = id.to_be_bytes().to_vec();
                body.extend_from_slice(codes);
                frame(0x90, &body)
            }
            Packet::Unsubscribe { id, filters } => {
                let mut body = id.to_be_bytes().to_vec();
                for filter in filters {
                    put_str(filter, &mut body);
                }
                frame(0xA2, &body)
            }
            Packet::UnsubAck { id } => frame(0xB0, &id.to_be_bytes()),
            Packet::PingReq => frame(0xC0, &[]),
            Packet::PingResp => frame(0xD0, &[]),
            Packet::Disconnect => frame(0xE0, &[]),
            Packet::Other => frame(0x40, &[0, 0]),
        }
    }
}

// -- decoding ----------------------------------------------------------------

/// Reads a packet's body front to back.
struct Body<'a>(&'a [u8]);

impl<'a> Body<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], CodecError> {
        if self.0.len() < n {
            return Err(CodecError::Malformed("ends early"));
        }
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        Ok(head)
    }

    fn u8(&mut self) -> Result<u8, CodecError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, CodecError> {
        let b = self.take(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }

    fn string(&mut self) -> Result<String, CodecError> {
        let n = usize::from(self.u16()?);
        String::from_utf8(self.take(n)?.to_vec()).map_err(|_| CodecError::Malformed("text is not UTF-8"))
    }

    fn rest(&mut self) -> &'a [u8] {
        std::mem::take(&mut self.0)
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// The remaining length at the start of `buf` (after the type byte): its value
/// and how many bytes it took; `None` when the bytes so far do not end it.
fn decode_remaining_length(buf: &[u8]) -> Result<Option<(usize, usize)>, CodecError> {
    let mut value = 0usize;
    for (i, byte) in buf.iter().take(4).enumerate() {
        value += usize::from(byte & 0x7F) << (7 * i);
        if byte & 0x80 == 0 {
            return Ok(Some((value, i + 1)));
        }
    }
    if buf.len() >= 4 { Err(CodecError::Malformed("remaining length is over four bytes")) } else { Ok(None) }
}

/// The first packet in `buf` and how many bytes it took, `None` while it has
/// not arrived whole (read more and try again).
pub fn decode(buf: &[u8]) -> Result<Option<(Packet, usize)>, CodecError> {
    let Some(&first) = buf.first() else { return Ok(None) };
    let Some((len, len_bytes)) = decode_remaining_length(&buf[1..])? else { return Ok(None) };
    let total = 1 + len_bytes + len;
    if total > MAX_PACKET {
        return Err(CodecError::TooLarge(total));
    }
    if buf.len() < total {
        return Ok(None);
    }
    let mut body = Body(&buf[1 + len_bytes..total]);
    let flags = first & 0x0F;
    let packet = match first >> 4 {
        1 => {
            if body.string()? != "MQTT" || body.u8()? != 4 {
                return Err(CodecError::Malformed("not MQTT 3.1.1"));
            }
            let connect_flags = body.u8()?;
            if connect_flags & 0x04 != 0 {
                return Err(CodecError::Malformed("a will is not supported"));
            }
            let keep_alive = body.u16()?;
            let client_id = body.string()?;
            let username = if connect_flags & 0x80 != 0 { Some(body.string()?) } else { None };
            let password = if connect_flags & 0x40 != 0 { Some(body.string()?) } else { None };
            Packet::Connect(Connect { client_id, keep_alive, username, password })
        }
        2 => {
            body.u8()?;
            Packet::ConnAck { code: body.u8()? }
        }
        3 => {
            let qos = (flags >> 1) & 3;
            let topic = body.string()?;
            let packet_id = if qos > 0 { Some(body.u16()?) } else { None };
            Packet::Publish(Publish { topic, payload: body.rest().to_vec(), retain: flags & 1 != 0, qos, packet_id })
        }
        8 => {
            let id = body.u16()?;
            let mut filters = Vec::new();
            while !body.is_empty() {
                let filter = body.string()?;
                filters.push((filter, body.u8()?));
            }
            Packet::Subscribe { id, filters }
        }
        9 => Packet::SubAck { id: body.u16()?, codes: body.rest().to_vec() },
        10 => {
            let id = body.u16()?;
            let mut filters = Vec::new();
            while !body.is_empty() {
                filters.push(body.string()?);
            }
            Packet::Unsubscribe { id, filters }
        }
        11 => Packet::UnsubAck { id: body.u16()? },
        12 => Packet::PingReq,
        13 => Packet::PingResp,
        14 => Packet::Disconnect,
        _ => Packet::Other,
    };
    Ok(Some((packet, total)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(p: Packet) {
        let bytes = p.encode();
        let (back, used) = decode(&bytes).unwrap().expect("whole");
        assert_eq!(back, p);
        assert_eq!(used, bytes.len());
    }

    #[test]
    fn remaining_length_uses_seven_bits_a_byte() {
        // The boundaries from the specification, section 2.2.3.
        for (n, bytes) in [
            (0usize, vec![0x00]),
            (127, vec![0x7F]),
            (128, vec![0x80, 0x01]),
            (16_383, vec![0xFF, 0x7F]),
            (16_384, vec![0x80, 0x80, 0x01]),
            (2_097_151, vec![0xFF, 0xFF, 0x7F]),
            (2_097_152, vec![0x80, 0x80, 0x80, 0x01]),
            (268_435_455, vec![0xFF, 0xFF, 0xFF, 0x7F]),
        ] {
            let mut out = Vec::new();
            encode_remaining_length(n, &mut out);
            assert_eq!(out, bytes, "encoding {n}");
            assert_eq!(decode_remaining_length(&bytes).unwrap(), Some((n, bytes.len())), "decoding {n}");
        }
    }

    #[test]
    fn an_unfinished_remaining_length_waits_and_a_runaway_one_is_refused() {
        assert_eq!(decode_remaining_length(&[0x80]).unwrap(), None);
        assert_eq!(decode_remaining_length(&[0x80, 0x80, 0x80]).unwrap(), None);
        assert!(decode_remaining_length(&[0x80, 0x80, 0x80, 0x80]).is_err());
    }

    #[test]
    fn connect_is_the_bytes_the_specification_shows() {
        let bytes = Packet::Connect(Connect { client_id: "lb".into(), keep_alive: 30, username: None, password: None }).encode();
        assert_eq!(bytes, [0x10, 14, 0, 4, b'M', b'Q', b'T', b'T', 4, 0x02, 0, 30, 0, 2, b'l', b'b']);
        let with_login =
            Packet::Connect(Connect { client_id: "lb".into(), keep_alive: 30, username: Some("u".into()), password: Some("p".into()) }).encode();
        assert_eq!(with_login[9], 0xC2, "clean session, user name and password");
    }

    #[test]
    fn subscribe_publish_and_the_small_packets_have_their_flags() {
        let sub = Packet::Subscribe { id: 7, filters: vec![("a/b".into(), 0)] }.encode();
        assert_eq!(sub, [0x82, 8, 0, 7, 0, 3, b'a', b'/', b'b', 0]);
        let publish = Packet::Publish(Publish { topic: "t".into(), payload: b"ON".to_vec(), retain: true, qos: 0, packet_id: None }).encode();
        assert_eq!(publish, [0x31, 5, 0, 1, b't', b'O', b'N']);
        assert_eq!(Packet::PingReq.encode(), [0xC0, 0]);
        assert_eq!(Packet::PingResp.encode(), [0xD0, 0]);
        assert_eq!(Packet::Disconnect.encode(), [0xE0, 0]);
        assert_eq!(Packet::ConnAck { code: 0 }.encode(), [0x20, 2, 0, 0]);
    }

    #[test]
    fn every_packet_comes_back_from_its_bytes() {
        round_trip(Packet::Connect(Connect { client_id: "x".into(), keep_alive: 60, username: Some("u".into()), password: Some("pw".into()) }));
        round_trip(Packet::Connect(Connect { client_id: "x".into(), keep_alive: 0, username: None, password: None }));
        round_trip(Packet::ConnAck { code: 5 });
        round_trip(Packet::Publish(Publish { topic: "home/kitchen/switch".into(), payload: b"{\"state\":\"ON\"}".to_vec(), retain: false, qos: 0, packet_id: None }));
        round_trip(Packet::Publish(Publish { topic: "t".into(), payload: Vec::new(), retain: true, qos: 1, packet_id: Some(9) }));
        round_trip(Packet::Subscribe { id: 1, filters: vec![("a/+".into(), 0), ("b/#".into(), 1)] });
        round_trip(Packet::SubAck { id: 1, codes: vec![0, 0x80] });
        round_trip(Packet::Unsubscribe { id: 2, filters: vec!["a/+".into(), "b".into()] });
        round_trip(Packet::UnsubAck { id: 2 });
        round_trip(Packet::PingReq);
        round_trip(Packet::PingResp);
        round_trip(Packet::Disconnect);
    }

    #[test]
    fn a_long_payload_has_a_two_byte_length_and_round_trips() {
        let payload = vec![b'x'; 300];
        let bytes = Packet::Publish(Publish { topic: "t".into(), payload: payload.clone(), retain: false, qos: 0, packet_id: None }).encode();
        assert_eq!(&bytes[..3], [0x30, 0xAF, 0x02], "303 bytes follow");
        let (Packet::Publish(p), used) = decode(&bytes).unwrap().unwrap() else { panic!("not a publish") };
        assert_eq!(p.payload, payload);
        assert_eq!(used, bytes.len());
    }

    #[test]
    fn a_packet_split_across_reads_is_waited_for_and_two_in_one_read_come_out_one_by_one() {
        let a = Packet::Publish(Publish { topic: "a".into(), payload: b"1".to_vec(), retain: false, qos: 0, packet_id: None }).encode();
        let b = Packet::PingResp.encode();
        let mut all = a.clone();
        all.extend_from_slice(&b);
        for cut in 0..a.len() {
            assert_eq!(decode(&all[..cut]).unwrap(), None, "{cut} bytes are not a packet yet");
        }
        let (first, used) = decode(&all).unwrap().unwrap();
        assert!(matches!(first, Packet::Publish(_)));
        assert_eq!(used, a.len());
        let (second, used2) = decode(&all[used..]).unwrap().unwrap();
        assert_eq!((second, used2), (Packet::PingResp, b.len()));
    }

    #[test]
    fn a_packet_too_large_to_hold_says_how_much_to_skip() {
        let mut head = vec![0x30];
        encode_remaining_length(MAX_PACKET, &mut head);
        let skip = head.len() + MAX_PACKET;
        assert_eq!(decode(&head), Err(CodecError::TooLarge(skip)));
    }

    #[test]
    fn broken_bodies_are_errors_and_unknown_types_are_ignorable() {
        // A publish whose topic length runs past the end.
        assert!(matches!(decode(&[0x30, 3, 0, 9, b'a']), Err(CodecError::Malformed(_))));
        // A topic that is not UTF-8.
        assert!(matches!(decode(&[0x30, 3, 0, 1, 0xFF]), Err(CodecError::Malformed(_))));
        // PUBACK is a type we have no use for.
        assert_eq!(decode(&[0x40, 2, 0, 1]).unwrap().unwrap().0, Packet::Other);
    }
}
