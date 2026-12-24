//! The binary message of a layer stream, defined once for both ends.
//!
//! ```text
//! byte 0        kind: 1 = pixels, 2 = keep-alive
//! byte 1        n, the length of the layer name in bytes (1..=MAX_NAME)
//! n bytes       the layer name (the sender's stack), UTF-8
//! 4 bytes       pixel count, little endian
//! kind 1 only   count x 8 bytes: r, g, b, alpha as u16 little endian
//! ```
//!
//! The pixels are the stack's final image in the order of its geometry
//! (target after target), linear light, 0..1 scaled to 0..65535. A keep-alive
//! says "the same image as before"; it carries the count so that the host can
//! tell a changed setup from a quiet sender.

use crate::color::Rgb;
use crate::engine::effects::Pixel;

/// One pixel as sent: r, g, b and alpha, 16 bit each.
pub type Sample = [u16; 4];

/// A frame bigger than this is refused: 32768 pixels is 262 kB, many times
/// what a shelf of strips needs, and bounds what a bad client can make us hold.
pub const MAX_PIXELS: usize = 32_768;
/// Layer names are stack names; anything longer is cut by the sender and
/// refused by the receiver.
pub const MAX_NAME: usize = 64;
/// The most a message can be: its header and a full frame.
pub const MAX_MESSAGE: usize = 2 + MAX_NAME + 4 + MAX_PIXELS * 8;

const KIND_PIXELS: u8 = 1;
const KIND_KEEPALIVE: u8 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    Pixels { name: String, pixels: Vec<Sample> },
    KeepAlive { name: String, count: usize },
}

impl Frame {
    pub fn name(&self) -> &str {
        match self {
            Frame::Pixels { name, .. } | Frame::KeepAlive { name, .. } => name,
        }
    }

}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeError {
    Truncated,
    UnknownKind,
    BadName,
    TooManyPixels,
    /// More bytes than the count says.
    Trailing,
}

/// The name as it is sent: cut at a character boundary.
pub fn clip_name(name: &str) -> &str {
    let mut end = name.len().min(MAX_NAME);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    &name[..end]
}

pub fn quantize(p: &Pixel) -> Sample {
    let q = |v: f32| (v.clamp(0.0, 1.0) * 65535.0).round() as u16;
    [q(p.color.r), q(p.color.g), q(p.color.b), q(p.alpha)]
}

pub fn dequantize(s: &Sample) -> Pixel {
    let f = |v: u16| f32::from(v) / 65535.0;
    Pixel { color: Rgb::new(f(s[0]), f(s[1]), f(s[2])), alpha: f(s[3]) }
}

fn header(kind: u8, name: &str, count: usize, extra: usize) -> Vec<u8> {
    let name = clip_name(name);
    let mut out = Vec::with_capacity(2 + name.len() + 4 + extra);
    out.push(kind);
    out.push(name.len() as u8);
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(&(count as u32).to_le_bytes());
    out
}

pub fn encode_pixels(name: &str, pixels: &[Sample]) -> Vec<u8> {
    let mut out = header(KIND_PIXELS, name, pixels.len(), pixels.len() * 8);
    for sample in pixels {
        for value in sample {
            out.extend_from_slice(&value.to_le_bytes());
        }
    }
    out
}

pub fn encode_keepalive(name: &str, count: usize) -> Vec<u8> {
    header(KIND_KEEPALIVE, name, count, 0)
}

pub fn decode(bytes: &[u8]) -> Result<Frame, DecodeError> {
    let (&kind, rest) = bytes.split_first().ok_or(DecodeError::Truncated)?;
    let (&n, rest) = rest.split_first().ok_or(DecodeError::Truncated)?;
    let n = usize::from(n);
    if n == 0 || n > MAX_NAME {
        return Err(DecodeError::BadName);
    }
    if rest.len() < n + 4 {
        return Err(DecodeError::Truncated);
    }
    let (name, rest) = rest.split_at(n);
    let name = std::str::from_utf8(name).map_err(|_| DecodeError::BadName)?.to_string();
    let (count, body) = rest.split_at(4);
    let count = u32::from_le_bytes([count[0], count[1], count[2], count[3]]) as usize;
    if count > MAX_PIXELS {
        return Err(DecodeError::TooManyPixels);
    }
    match kind {
        KIND_KEEPALIVE if body.is_empty() => Ok(Frame::KeepAlive { name, count }),
        KIND_KEEPALIVE => Err(DecodeError::Trailing),
        KIND_PIXELS => {
            if body.len() < count * 8 {
                return Err(DecodeError::Truncated);
            }
            if body.len() > count * 8 {
                return Err(DecodeError::Trailing);
            }
            let pixels = body
                .as_chunks::<8>()
                .0
                .iter()
                .map(|c| [0, 2, 4, 6].map(|i| u16::from_le_bytes([c[i], c[i + 1]])))
                .collect();
            Ok(Frame::Pixels { name, pixels })
        }
        _ => Err(DecodeError::UnknownKind),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixels_survive_a_round_trip() {
        let pixels = vec![[0, 1, 65535, 300], [7, 8, 9, 10]];
        let bytes = encode_pixels("Main", &pixels);
        assert_eq!(bytes.len(), 2 + 4 + 4 + 16);
        assert_eq!(decode(&bytes), Ok(Frame::Pixels { name: "Main".into(), pixels }));
    }

    #[test]
    fn a_keep_alive_carries_the_count_and_no_pixels() {
        let bytes = encode_keepalive("Main", 948);
        assert_eq!(decode(&bytes), Ok(Frame::KeepAlive { name: "Main".into(), count: 948 }));
    }

    #[test]
    fn a_pixel_goes_through_16_bit_without_visible_loss() {
        let p = Pixel { color: Rgb::new(0.25, 1.0, 0.0), alpha: 0.5 };
        let back = dequantize(&quantize(&p));
        assert!((back.color.r - 0.25).abs() < 1e-4 && back.color.g == 1.0 && back.color.b == 0.0);
        assert!((back.alpha - 0.5).abs() < 1e-4);
        // Out of range values are clamped, not wrapped.
        assert_eq!(quantize(&Pixel { color: Rgb::new(2.0, -1.0, 0.0), alpha: 9.0 }), [65535, 0, 0, 65535]);
    }

    #[test]
    fn truncated_input_is_an_error_at_every_length() {
        let bytes = encode_pixels("Main", &[[1, 2, 3, 4]; 3]);
        for cut in 0..bytes.len() {
            assert!(decode(&bytes[..cut]).is_err(), "cut at {cut}");
        }
        assert!(decode(&bytes).is_ok());
    }

    #[test]
    fn more_bytes_than_the_count_says_is_refused() {
        let mut bytes = encode_pixels("Main", &[[1, 2, 3, 4]]);
        bytes.push(0);
        assert_eq!(decode(&bytes), Err(DecodeError::Trailing));
        let mut alive = encode_keepalive("Main", 1);
        alive.push(0);
        assert_eq!(decode(&alive), Err(DecodeError::Trailing));
    }

    #[test]
    fn an_absurd_pixel_count_is_refused_before_anything_is_allocated() {
        let mut bytes = encode_keepalive("Main", 0);
        let at = bytes.len() - 4;
        bytes[at..].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(decode(&bytes), Err(DecodeError::TooManyPixels));
        bytes[0] = KIND_PIXELS;
        assert_eq!(decode(&bytes), Err(DecodeError::TooManyPixels));
        let just_over = encode_keepalive("Main", MAX_PIXELS + 1);
        assert_eq!(decode(&just_over), Err(DecodeError::TooManyPixels));
        assert!(decode(&encode_keepalive("Main", MAX_PIXELS)).is_ok());
    }

    #[test]
    fn names_are_checked() {
        assert_eq!(decode(&[1, 0, 0, 0, 0, 0]), Err(DecodeError::BadName));
        assert_eq!(decode(&[9, 1]), Err(DecodeError::Truncated));
        let long = "x".repeat(MAX_NAME + 10);
        let Ok(Frame::KeepAlive { name, .. }) = decode(&encode_keepalive(&long, 1)) else { panic!() };
        assert_eq!(name.len(), MAX_NAME, "the sender cuts a long name");
        // A cut never lands inside a character.
        assert!(clip_name(&"\u{e9}".repeat(MAX_NAME)).len() <= MAX_NAME);
        assert_eq!(decode(&[1, 2, 0xff, 0xfe, 0, 0, 0, 0]), Err(DecodeError::BadName));
        assert_eq!(decode(&[7, 1, b'a', 0, 0, 0, 0]), Err(DecodeError::UnknownKind));
    }
}
