//! The typed stream address, for networks where announcements do not get
//! through: `dante://239.255.1.2:4321?channels=2&bits=24&rate=48000` and
//! `aes67://239.69.1.2:5004?channels=2&bits=24&rate=48000&pt=97`.

use std::net::Ipv4Addr;

use super::{DANTE_PORT, Encoding, MAX_CHANNELS, RTP_PORT, StreamParams, Wire};

pub fn is_address(text: &str) -> bool {
    text.starts_with("dante://") || text.starts_with("aes67://")
}

pub fn parse(text: &str) -> Result<StreamParams, String> {
    let (dante, rest) = if let Some(rest) = text.strip_prefix("dante://") {
        (true, rest)
    } else if let Some(rest) = text.strip_prefix("aes67://") {
        (false, rest)
    } else {
        return Err("An address starts with dante:// or aes67://".to_string());
    };
    let (host, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (host, port) = match host.split_once(':') {
        Some((host, port)) => {
            let port = port.parse::<u16>().ok().filter(|p| *p != 0);
            (host, port.ok_or("The port is a number from 1 to 65535")?)
        }
        None => (host, if dante { DANTE_PORT } else { RTP_PORT }),
    };
    let address: Ipv4Addr = host
        .parse()
        .map_err(|_| format!("'{host}' is not an IPv4 address such as 239.255.12.34"))?;

    let mut channels = 2;
    let mut encoding = Encoding::L24;
    let mut sample_rate = 48_000;
    let mut payload_type = None;
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (key, value) = pair.split_once('=').ok_or_else(|| format!("'{pair}' needs a value, as in {pair}=2"))?;
        let number: u32 = value.parse().map_err(|_| format!("{key}: '{value}' is not a number"))?;
        match key {
            "channels" => {
                channels = u16::try_from(number)
                    .ok()
                    .filter(|c| (1..=MAX_CHANNELS).contains(c))
                    .ok_or_else(|| format!("channels is 1 to {MAX_CHANNELS}"))?;
            }
            "bits" => {
                encoding = Encoding::from_bits(number)
                    .filter(|e| dante || *e != Encoding::L32)
                    .ok_or(if dante { "bits is 16, 24 or 32" } else { "bits is 16 or 24" })?;
            }
            "rate" => {
                sample_rate = Some(number)
                    .filter(|r| (8_000..=192_000).contains(r))
                    .ok_or("rate is 8000 to 192000")?;
            }
            "pt" if !dante => {
                payload_type = Some(u8::try_from(number).ok().filter(|p| *p < 128).ok_or("pt is 0 to 127")?);
            }
            _ => return Err(format!("Unknown setting '{key}'")),
        }
    }
    let wire = if dante { Wire::Dante } else { Wire::Rtp { payload_type } };
    Ok(StreamParams { wire, address, port, channels, encoding, sample_rate })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_everything_given() {
        let d = parse("dante://239.255.12.34").unwrap();
        assert_eq!((d.port, d.channels, d.encoding, d.sample_rate), (4321, 2, Encoding::L24, 48_000));
        assert_eq!(d.wire, Wire::Dante);
        let a = parse("aes67://239.69.1.2:6000?channels=8&bits=16&rate=96000&pt=97").unwrap();
        assert_eq!((a.port, a.channels, a.encoding, a.sample_rate), (6000, 8, Encoding::L16, 96_000));
        assert_eq!(a.wire, Wire::Rtp { payload_type: Some(97) });
        assert_eq!(parse("aes67://127.0.0.1").unwrap().port, 5004);
    }

    #[test]
    fn bad_input_gets_a_message() {
        for bad in [
            "239.255.1.1",
            "dante://",
            "dante://desk.local",
            "dante://239.255.1.1:0",
            "dante://239.255.1.1?channels=0",
            "dante://239.255.1.1?bits=8",
            "dante://239.255.1.1?pt=97",
            "aes67://239.69.1.1?bits=32",
            "aes67://239.69.1.1?rate",
            "aes67://239.69.1.1?rate=fast",
            "aes67://239.69.1.1?volume=1",
        ] {
            assert!(!parse(bad).unwrap_err().is_empty(), "{bad}");
        }
    }
}
