//! The RTP packet of RFC 3550, as far as receiving linear PCM needs it.

#[derive(Debug, PartialEq, Eq)]
pub struct Packet<'a> {
    pub payload_type: u8,
    pub sequence: u16,
    pub ssrc: u32,
    pub payload: &'a [u8],
}

pub fn parse(data: &[u8]) -> Option<Packet<'_>> {
    let header = data.get(..12)?;
    if header[0] >> 6 != 2 {
        return None;
    }
    let csrc_count = usize::from(header[0] & 0x0f);
    let mut start = 12 + 4 * csrc_count;
    if header[0] & 0x10 != 0 {
        let extension = data.get(start..start + 4)?;
        start += 4 + 4 * usize::from(u16::from_be_bytes([extension[2], extension[3]]));
    }
    let mut end = data.len();
    if header[0] & 0x20 != 0 {
        // The last byte counts the padding, itself included.
        let padding = usize::from(*data.last()?);
        if padding == 0 {
            return None;
        }
        end = end.checked_sub(padding)?;
    }
    Some(Packet {
        payload_type: header[1] & 0x7f,
        sequence: u16::from_be_bytes([header[2], header[3]]),
        ssrc: u32::from_be_bytes([header[8], header[9], header[10], header[11]]),
        payload: data.get(start..end)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_header() {
        let p = parse(&[0x80, 0xe1, 0x12, 0x34, 0, 0, 0, 0, 0, 0, 0, 7, 9, 8]).unwrap();
        assert_eq!((p.payload_type, p.sequence, p.ssrc, p.payload), (97, 0x1234, 7, &[9u8, 8][..]));
    }

    #[test]
    fn csrcs_extension_and_padding_are_not_audio() {
        let mut data = vec![0x80 | 0x20 | 0x10 | 2, 97, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1];
        data.extend_from_slice(&[0; 8]);
        data.extend_from_slice(&[0xbe, 0xde, 0, 1, 5, 5, 5, 5]);
        data.extend_from_slice(&[1, 2, 3, 0, 0, 3]);
        assert_eq!(parse(&data).unwrap().payload, [1, 2, 3]);
    }

    #[test]
    fn broken_packets_are_refused() {
        assert_eq!(parse(&[0x80, 97, 0]), None);
        assert_eq!(parse(&[0x40, 97, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1]), None);
        assert_eq!(parse(&[0x8f, 97, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1]), None);
        assert_eq!(parse(&[0xa0, 97, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1, 200]), None);
    }
}
