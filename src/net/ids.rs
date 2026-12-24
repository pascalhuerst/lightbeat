//! Identity helpers: random ids and PINs, the host name, hashes, local addresses.

use std::io::Read;
use std::net::Ipv4Addr;

use sha2::{Digest, Sha256};

/// Eight random bytes from the operating system. The fallback (the per-process
/// random seed of the standard hasher plus the clock) only matters where
/// /dev/urandom does not exist.
fn random_u64() -> u64 {
    let mut bytes = [0u8; 8];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom")
        && f.read_exact(&mut bytes).is_ok()
    {
        return u64::from_le_bytes(bytes);
    }
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    h.write_u128(nanos);
    h.finish()
}

/// 32 hex digits, made once per install.
pub fn new_instance_id() -> String {
    format!("{:016x}{:016x}", random_u64(), random_u64())
}

/// Six digits.
pub fn new_pin() -> String {
    format!("{:06}", random_u64() % 1_000_000)
}

pub fn is_valid_pin(pin: &str) -> bool {
    pin.len() == 6 && pin.bytes().all(|b| b.is_ascii_digit())
}

pub fn sha256_hex(text: &str) -> String {
    Sha256::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// Compares without stopping at the first difference, so the time taken does
/// not tell how much of a guess was right.
pub fn same_secret(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut diff = a.len() ^ b.len();
    for (i, x) in a.iter().enumerate() {
        diff |= usize::from(x ^ b.get(i).copied().unwrap_or(0));
    }
    diff == 0
}

/// The name of this computer, for the default instance name.
pub fn host_name() -> String {
    let from_env = ["HOSTNAME", "HOST", "COMPUTERNAME"].iter().find_map(|k| std::env::var(k).ok());
    let candidate = from_env
        .or_else(|| std::fs::read_to_string("/proc/sys/kernel/hostname").ok())
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .or_else(|| {
            let out = std::process::Command::new("hostname").output().ok()?;
            String::from_utf8(out.stdout).ok()
        })
        .map(|s| s.trim().trim_end_matches(".local").to_string())
        .unwrap_or_default();
    if candidate.is_empty() { "LightBeat".to_string() } else { candidate }
}

/// The host label of the mDNS record: letters, digits and dashes only.
pub fn dns_label(name: &str) -> String {
    let label: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
        .collect();
    let label = label.trim_matches('-');
    if label.is_empty() { "lightbeat".to_string() } else { label.to_string() }
}

/// Addresses other computers can reach this one on.
pub fn local_ipv4s() -> Vec<Ipv4Addr> {
    let mut found: Vec<Ipv4Addr> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| !i.is_loopback())
        .filter_map(|i| match i.ip() {
            std::net::IpAddr::V4(v4) => Some(v4),
            std::net::IpAddr::V6(_) => None,
        })
        .collect();
    found.sort();
    found.dedup();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pin_is_six_digits_and_ids_differ() {
        assert!(is_valid_pin(&new_pin()));
        assert_ne!(new_instance_id(), new_instance_id());
        assert_eq!(new_instance_id().len(), 32);
    }

    #[test]
    fn pin_validity() {
        assert!(!is_valid_pin("12345"));
        assert!(!is_valid_pin("12345a"));
        assert!(is_valid_pin("000123"));
    }

    #[test]
    fn secrets_compare_by_content() {
        assert!(same_secret("123456", "123456"));
        assert!(!same_secret("123456", "123457"));
        assert!(!same_secret("123456", "12345"));
        assert!(!same_secret("", "123456"));
    }

    #[test]
    fn the_hash_is_the_known_sha256() {
        assert_eq!(sha256_hex("abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn a_dns_label_is_made_of_safe_characters() {
        assert_eq!(dns_label("Pascal's Mac (2)"), "pascal-s-mac--2");
        assert_eq!(dns_label("***"), "lightbeat");
    }
}
