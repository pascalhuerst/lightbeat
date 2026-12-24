//! The receiving thread of one open stream.

use std::hash::{BuildHasher, RandomState};
use std::net::{SocketAddrV4, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;

use super::{StreamParams, Wire, dante, rtp, socket};
use crate::audio::backend::{AudioChunk, InputStream, dispatch_samples};

/// A stream with no packet for this long is waiting for audio.
pub const SILENT_AFTER: Duration = Duration::from_secs(2);
const REJOIN_EVERY: Duration = Duration::from_secs(60);
/// How long a read waits, and so how long dropping the stream can take.
const READ_TIMEOUT: Duration = Duration::from_millis(10);
/// Recent datagrams remembered to drop copies: a multicast packet arrives once
/// per joined interface that is on the same network.
const REMEMBERED: usize = 32;

/// Counters the receiving thread writes and the Setup page reads.
pub struct Stats {
    started: Instant,
    /// Milliseconds after `started` of the last good packet, plus one; 0 = none.
    last: AtomicU64,
    pub packets: AtomicU64,
    /// Wrong length, format or payload type.
    pub dropped: AtomicU64,
    /// RTP sequence numbers that never came.
    pub lost: AtomicU64,
    /// RTP packets that came after a later one.
    pub reordered: AtomicU64,
}

impl Stats {
    fn new() -> Self {
        Self {
            started: Instant::now(),
            last: AtomicU64::new(0),
            packets: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
            lost: AtomicU64::new(0),
            reordered: AtomicU64::new(0),
        }
    }

    /// Time since the last packet, or since the stream was opened.
    pub fn silent_for(&self) -> Duration {
        let last = self.last.load(Ordering::Relaxed);
        self.started.elapsed().saturating_sub(Duration::from_millis(last.saturating_sub(1)))
    }

    pub fn receiving(&self) -> bool {
        self.last.load(Ordering::Relaxed) != 0 && self.silent_for() < SILENT_AFTER
    }
}

/// What an open network stream is, besides its audio.
#[derive(Clone)]
pub struct Link {
    pub params: StreamParams,
    pub stats: Arc<Stats>,
}

struct Handle {
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Joined so that the socket is closed, and the group left, on return.
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

pub fn open(
    params: StreamParams,
    chunk_frames: Option<u32>,
    subscribers: Vec<Sender<AudioChunk>>,
) -> Result<InputStream, String> {
    let multicast = params.address.is_multicast();
    // Binding the group itself keeps out the other flows on the same port,
    // which all Dante flows share.
    let bind = SocketAddrV4::new(params.address, params.port);
    let socket = socket::open(bind, multicast, READ_TIMEOUT)
        .map_err(|e| format!("cannot listen on {bind}: {e}"))?;
    if multicast {
        socket::join(&socket, params.address).map_err(|e| format!("cannot join {}: {e}", params.address))?;
    }

    // About 5 ms: one packet (often 1 ms or less) per chunk would make every
    // analyzer run far more often than a sound card does.
    let chunk_frames = chunk_frames.map_or(params.sample_rate as usize / 200, |f| f as usize).max(1);
    let stats = Arc::new(Stats::new());
    let stop = Arc::new(AtomicBool::new(false));
    let last_chunk = Arc::new(AtomicUsize::new(0));
    let receiver = Receiver {
        params,
        socket,
        subscribers,
        stats: stats.clone(),
        chunk_frames,
        last_chunk: last_chunk.clone(),
        samples: Vec::new(),
        recent: [0; REMEMBERED],
        recent_at: 0,
        hasher: RandomState::new(),
        payload_type: match params.wire {
            Wire::Rtp { payload_type } => payload_type,
            Wire::Dante => None,
        },
        source: None,
    };
    let stop_thread = stop.clone();
    let thread = thread::Builder::new()
        .name("lightbeat-network-audio".into())
        .spawn(move || receiver.run(&stop_thread))
        .map_err(|e| e.to_string())?;

    let handle = Handle { stop, thread: Some(thread) };
    Ok(InputStream::from_parts(Box::new(handle), params.sample_rate, last_chunk)
        .with_network(Link { params, stats }))
}

struct Receiver {
    params: StreamParams,
    socket: UdpSocket,
    subscribers: Vec<Sender<AudioChunk>>,
    stats: Arc<Stats>,
    chunk_frames: usize,
    last_chunk: Arc<AtomicUsize>,
    /// Interleaved samples not yet dispatched.
    samples: Vec<f32>,
    recent: [u64; REMEMBERED],
    recent_at: usize,
    hasher: RandomState,
    payload_type: Option<u8>,
    /// RTP source and its last sequence number.
    source: Option<(u32, u16)>,
}

impl Receiver {
    fn run(mut self, stop: &AtomicBool) {
        let mut datagram = vec![0u8; 65_536];
        let mut joined = Instant::now();
        let mut buffered_since = Instant::now();
        // What is left of a chunk goes out after this when packets stop.
        let flush_after = Duration::from_secs_f64(2.0 * self.chunk_frames as f64 / f64::from(self.params.sample_rate))
            .max(Duration::from_millis(10));
        while !stop.load(Ordering::Relaxed) {
            if self.params.address.is_multicast() && joined.elapsed() >= REJOIN_EVERY {
                // A failure (cable out) is tried again at the next round.
                let _ = socket::join(&self.socket, self.params.address);
                joined = Instant::now();
            }
            match self.socket.recv(&mut datagram) {
                Ok(length) => {
                    if self.samples.is_empty() {
                        buffered_since = Instant::now();
                    }
                    self.take(&datagram[..length]);
                }
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                Err(_) => thread::sleep(READ_TIMEOUT),
            }
            let frames = self.samples.len() / usize::from(self.params.channels);
            if frames >= self.chunk_frames || (frames > 0 && buffered_since.elapsed() >= flush_after) {
                self.last_chunk.store(frames, Ordering::Relaxed);
                dispatch_samples(&self.samples, usize::from(self.params.channels), &self.subscribers, |s| s);
                self.samples.clear();
            }
        }
    }

    fn take(&mut self, datagram: &[u8]) {
        let hash = self.hasher.hash_one(datagram);
        if self.recent.contains(&hash) {
            return;
        }
        self.recent[self.recent_at] = hash;
        self.recent_at = (self.recent_at + 1) % REMEMBERED;

        let frame_bytes = self.params.frame_bytes();
        let pcm = match self.params.wire {
            Wire::Dante => dante::audio(datagram, frame_bytes),
            Wire::Rtp { .. } => self.rtp_audio(datagram, frame_bytes),
        };
        let Some(pcm) = pcm else {
            self.stats.dropped.fetch_add(1, Ordering::Relaxed);
            return;
        };
        self.params.encoding.decode(pcm, &mut self.samples);
        self.stats.packets.fetch_add(1, Ordering::Relaxed);
        let now = self.stats.started.elapsed().as_millis() as u64;
        self.stats.last.store(now + 1, Ordering::Relaxed);
    }

    fn rtp_audio<'a>(&mut self, datagram: &'a [u8], frame_bytes: usize) -> Option<&'a [u8]> {
        let packet = rtp::parse(datagram)?;
        if *self.payload_type.get_or_insert(packet.payload_type) != packet.payload_type {
            return None;
        }
        if packet.payload.is_empty() || !packet.payload.len().is_multiple_of(frame_bytes) {
            return None;
        }
        match self.source {
            // A new source (the sender restarted) starts its own numbering.
            Some((ssrc, last)) if ssrc == packet.ssrc => {
                let step = packet.sequence.wrapping_sub(last);
                if step > 0x8000 {
                    self.stats.reordered.fetch_add(1, Ordering::Relaxed);
                } else {
                    self.stats.lost.fetch_add(u64::from(step.saturating_sub(1)), Ordering::Relaxed);
                    self.source = Some((ssrc, packet.sequence));
                }
            }
            _ => self.source = Some((packet.ssrc, packet.sequence)),
        }
        Some(packet.payload)
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;
    use std::net::Ipv4Addr;

    use super::*;
    use crate::audio::backend::{AudioBackend, StreamRequest, mk_subscriber};
    use crate::audio::network::NetworkBackend;

    fn free_port() -> u16 {
        UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
    }

    /// A 1 kHz sine at half scale on both channels, 48 frames of L24.
    fn pcm(packet: usize) -> Vec<u8> {
        (0..48)
            .flat_map(|i| {
                let t = (packet * 48 + i) as f32 / 48_000.0;
                let v = ((TAU * 1000.0 * t).sin() * 0.5 * 8_388_607.0) as i32;
                let b = v.to_be_bytes();
                [b[1], b[2], b[3], b[1], b[2], b[3]]
            })
            .collect()
    }

    fn receive(scheme: &str, header: impl Fn(usize) -> Vec<u8>) {
        let port = free_port();
        let (tx, rx) = mk_subscriber();
        let stream = NetworkBackend
            .open_input(&format!("{scheme}://127.0.0.1:{port}"), StreamRequest::default(), vec![tx])
            .unwrap();
        assert_eq!(stream.sample_rate, 48_000);
        let link = stream.network().unwrap().clone();

        let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
        for packet in 0..100 {
            let mut datagram = header(packet);
            datagram.extend(pcm(packet));
            sender.send_to(&datagram, (Ipv4Addr::LOCALHOST, port)).unwrap();
            // A copy, as a second network interface would deliver it.
            sender.send_to(&datagram, (Ipv4Addr::LOCALHOST, port)).unwrap();
            thread::sleep(Duration::from_micros(500));
        }
        let mut samples: Vec<f32> = Vec::new();
        while samples.len() < 4800 {
            let chunk = rx.recv_timeout(Duration::from_secs(2)).expect("audio");
            assert!(chunk.mono_f32.len() <= 288);
            samples.extend_from_slice(&chunk.mono_f32);
        }
        assert_eq!(samples.len(), 4800);
        let rms = (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt();
        assert!((rms - 0.5 / 2f32.sqrt()).abs() < 0.005, "rms {rms}");
        let rising = samples.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        assert!((99..=101).contains(&rising), "{rising} periods in 100 ms");
        assert!(link.stats.receiving());
        assert_eq!(link.stats.packets.load(Ordering::Relaxed), 100);
        assert_eq!(link.stats.lost.load(Ordering::Relaxed), 0);

        drop(stream);
        assert!(rx.recv_timeout(Duration::from_secs(1)).is_err_and(|e| e.is_disconnected()));
        UdpSocket::bind((Ipv4Addr::LOCALHOST, port)).expect("the port is free again");
    }

    #[test]
    fn dante_packets_over_udp() {
        receive("dante", |packet| {
            let mut h = vec![2, 0, 0, 0, 1];
            h.extend(((packet * 48) as u32).to_be_bytes());
            h
        });
    }

    #[test]
    fn rtp_l24_over_udp() {
        receive("aes67", |packet| {
            let mut h = vec![0x80, 97];
            h.extend((packet as u16).to_be_bytes());
            h.extend(((packet * 48) as u32).to_be_bytes());
            h.extend(5u32.to_be_bytes());
            h
        });
    }
}
