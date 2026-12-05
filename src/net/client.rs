//! Talking to another instance. Everything here blocks, so the callers run it
//! on a worker thread (`NetService`), never on the UI thread.

use std::io::Read;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::time::Duration;

use super::Info;
use super::config::DEFAULT_PORT;
use super::server::PIN_HEADER;

const INFO_TIMEOUT: Duration = Duration::from_millis(1500);
const BODY_TIMEOUT: Duration = Duration::from_secs(10);
/// A setup or project is a few hundred kB; this only stops a runaway peer.
const MAX_BODY: u64 = 128 * 1024 * 1024;

fn url(ip: IpAddr, port: u16, path: &str) -> String {
    format!("http://{}{path}", SocketAddr::new(ip, port))
}

/// Why a request failed: the address did not answer (another one may), or it
/// answered and said no (asking the others would only repeat the question,
/// and a wrong PIN counts towards the lockout).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchError {
    Unreachable(String),
    Refused(String),
    /// A refusal that the PIN is to blame for; the one remembered should go.
    BadPin(String),
}

impl FetchError {
    pub fn message(self) -> String {
        match self {
            FetchError::Unreachable(m) | FetchError::Refused(m) | FetchError::BadPin(m) => m,
        }
    }
}

fn describe(e: ureq::Error) -> FetchError {
    use FetchError::{BadPin, Refused, Unreachable};
    match e {
        ureq::Error::Status(403, _) => BadPin("Wrong PIN.".to_string()),
        ureq::Error::Status(429, _) => BadPin("Too many wrong PINs; the other LightBeat refuses this computer for 30 seconds.".to_string()),
        ureq::Error::Status(503, _) => Refused("The other LightBeat did not answer in time. Is its window open?".to_string()),
        ureq::Error::Status(code, _) => Refused(format!("The other LightBeat answered with status {code}.")),
        ureq::Error::Transport(t) => Unreachable(format!("Could not reach it ({t}).")),
    }
}

fn read_limited(response: ureq::Response) -> Result<String, FetchError> {
    let mut text = String::new();
    response
        .into_reader()
        .take(MAX_BODY)
        .read_to_string(&mut text)
        .map_err(|e| FetchError::Unreachable(format!("The answer could not be read ({e}).")))?;
    Ok(text)
}

/// `/api/info` of the first address that answers.
pub fn fetch_info(addresses: &[IpAddr], port: u16) -> Result<Info, String> {
    let mut last = "It has no address.".to_string();
    for ip in addresses {
        let result = ureq::get(&url(*ip, port, "/api/info"))
            .timeout(INFO_TIMEOUT)
            .call()
            .map_err(describe)
            .and_then(read_limited)
            .map_err(FetchError::message)
            .and_then(|t| parse_info(&t));
        match result {
            Ok(info) => return Ok(info),
            Err(e) => last = e,
        }
    }
    Err(last)
}

fn parse_info(text: &str) -> Result<Info, String> {
    let info: Info = serde_json::from_str(text).map_err(|_| "That is not a LightBeat.".to_string())?;
    if info.app == "lightbeat" { Ok(info) } else { Err("That is not a LightBeat.".to_string()) }
}

/// A private route (`/api/setup`, `/api/project`) of one address.
pub fn fetch_private(address: IpAddr, port: u16, path: &str, pin: &str) -> Result<String, FetchError> {
    ureq::get(&url(address, port, path))
        .set(PIN_HEADER, pin)
        .timeout(BODY_TIMEOUT)
        .call()
        .map_err(describe)
        .and_then(read_limited)
}

/// `POST /api/login`: the PIN in, a session token out (the one a WebSocket
/// route wants in its address).
pub fn login(address: IpAddr, port: u16, pin: &str) -> Result<String, FetchError> {
    let body = serde_json::json!({ "pin": pin }).to_string();
    let response = ureq::post(&url(address, port, "/api/login"))
        .timeout(BODY_TIMEOUT)
        .send_string(&body)
        .map_err(describe)?;
    let text = read_limited(response)?;
    serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .and_then(|v| v.get("token").and_then(|t| t.as_str().map(str::to_string)))
        .ok_or_else(|| FetchError::Refused("The other LightBeat gave no token. Is it an older version?".to_string()))
}

/// "host", "host:port" or "1.2.3.4:7700" typed by the user, resolved to
/// addresses (this may block on DNS).
pub fn resolve(text: &str) -> Result<(Vec<IpAddr>, u16), String> {
    let text = text.trim().trim_start_matches("http://").trim_end_matches('/');
    if text.is_empty() {
        return Err("Type an address like 192.168.1.20:7700.".to_string());
    }
    let with_port = if text.contains(':') { text.to_string() } else { format!("{text}:{DEFAULT_PORT}") };
    let resolved: Vec<SocketAddr> = with_port
        .to_socket_addrs()
        .map_err(|_| format!("\"{text}\" is not an address that can be found."))?
        .filter(|a| a.is_ipv4())
        .collect();
    let port = resolved.first().map(|a| a.port()).ok_or_else(|| format!("\"{text}\" has no IPv4 address."))?;
    Ok((resolved.iter().map(SocketAddr::ip).collect(), port))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_without_a_port_gets_the_default() {
        assert_eq!(resolve("127.0.0.1").unwrap(), (vec![IpAddr::from([127, 0, 0, 1])], DEFAULT_PORT));
        assert_eq!(resolve("http://127.0.0.1:9000/").unwrap().1, 9000);
        assert!(resolve("  ").is_err());
    }

    #[test]
    fn only_lightbeat_answers_count() {
        assert!(parse_info(r#"{"app":"other"}"#).is_err());
        assert!(parse_info("<html>").is_err());
        assert!(parse_info(r#"{"app":"lightbeat","instance_id":"a"}"#).is_ok());
    }
}
