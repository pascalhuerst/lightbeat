//! Audio straight from the network: Dante multicast flows and AES67 streams.
//! Only for analysis, so there is no PTP and no playout buffer: samples are
//! used as their packets arrive.
//!
//! `address` is the typed-in stream address, `dante` and `rtp` the two packet
//! formats, `sdp` and `sap` the AES67 announcements, `mdns` the questions
//! that find Dante flows, `discovery` the thread that collects announcements
//! and `stream` the thread that receives.

pub mod address;
pub mod dante;
pub mod discovery;
pub mod mdns;
pub mod rtp;
pub mod sap;
pub mod sdp;
pub mod socket;
pub mod stream;

use std::net::Ipv4Addr;

use crossbeam_channel::Sender;

use super::backend::{AudioBackend, AudioChunk, InputStream, StreamRequest};

pub const DANTE_PORT: u16 = 4321;
pub const RTP_PORT: u16 = 5004;
/// Far more than a Dante flow (8) or an AES67 stream carries; a bound for
/// what an announcement or a typed address may ask for.
pub const MAX_CHANNELS: u16 = 64;

/// Signed big-endian PCM, which both formats carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    L16,
    L24,
    L32,
}

impl Encoding {
    pub fn from_bits(bits: u32) -> Option<Self> {
        match bits {
            16 => Some(Self::L16),
            24 => Some(Self::L24),
            32 => Some(Self::L32),
            _ => None,
        }
    }

    pub fn bytes(self) -> usize {
        match self {
            Self::L16 => 2,
            Self::L24 => 3,
            Self::L32 => 4,
        }
    }

    pub fn bits(self) -> usize {
        self.bytes() * 8
    }

    /// Appends the samples of `data` as -1..1. Trailing bytes that do not
    /// make a sample are ignored; callers check the alignment first.
    pub fn decode(self, data: &[u8], out: &mut Vec<f32>) {
        // Shifting every width to the top of an i32 gives sign and scale at once.
        out.extend(data.chunks_exact(self.bytes()).map(|b| {
            let mut word = [0u8; 4];
            word[..b.len()].copy_from_slice(b);
            i32::from_be_bytes(word) as f32 / 2_147_483_648.0
        }));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wire {
    Dante,
    /// The RTP payload type to accept; None takes the first one that arrives.
    Rtp { payload_type: Option<u8> },
}

/// Everything needed to receive one stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamParams {
    pub wire: Wire,
    pub address: Ipv4Addr,
    pub port: u16,
    pub channels: u16,
    pub encoding: Encoding,
    pub sample_rate: u32,
}

impl StreamParams {
    pub fn frame_bytes(&self) -> usize {
        usize::from(self.channels) * self.encoding.bytes()
    }

    pub fn summary(&self) -> String {
        format!(
            "{}:{}, {} Hz, {} ch, {} bit",
            self.address,
            self.port,
            self.sample_rate,
            self.channels,
            self.encoding.bits()
        )
    }
}

/// The parameters behind a stored device name: a typed address says them
/// itself, a stream name needs a current announcement.
pub fn resolve(device_name: &str) -> Result<StreamParams, String> {
    if address::is_address(device_name) {
        return address::parse(device_name);
    }
    let streams = discovery::streams();
    discovery::find(&streams, device_name)
        .map(|s| s.params)
        .ok_or_else(|| format!("'{device_name}' is not announced on the network"))
}

pub struct NetworkBackend;

impl AudioBackend for NetworkBackend {
    fn list_input_names(&self) -> Vec<String> {
        discovery::streams().into_iter().map(|s| s.name).collect()
    }

    fn has_device(&self, device_name: &str, listed: &[String]) -> bool {
        address::is_address(device_name) || discovery::match_name(listed, device_name).is_some()
    }

    fn open_input(
        &self,
        device_name: &str,
        request: StreamRequest,
        subscribers: Vec<Sender<AudioChunk>>,
    ) -> Result<InputStream, String> {
        // The stream says its own sample rate; the requested one is ignored.
        stream::open(resolve(device_name)?, request.buffer_size_frames, subscribers)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_keep_sign_and_full_scale() {
        let decode = |e: Encoding, data: &[u8]| {
            let mut out = Vec::new();
            e.decode(data, &mut out);
            out
        };
        assert_eq!(decode(Encoding::L16, &[0x80, 0, 0x40, 0, 0xff, 0xff]), vec![-1.0, 0.5, -1.0 / 32768.0]);
        assert_eq!(decode(Encoding::L24, &[0x80, 0, 0, 0x40, 0, 0, 0xff, 0xff, 0xff]), vec![-1.0, 0.5, -1.0 / 8_388_608.0]);
        assert_eq!(decode(Encoding::L32, &[0x80, 0, 0, 0, 0x40, 0, 0, 0]), vec![-1.0, 0.5]);
        assert!((decode(Encoding::L24, &[0x7f, 0xff, 0xff])[0] - 1.0).abs() < 1e-6);
    }
}
