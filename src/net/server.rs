//! The HTTP server: one accept thread, and one short-lived thread per request
//! so that a request waiting for the UI thread never holds up the others.
//!
//! A route that must keep the connection (the WebSocket of a later feature)
//! is handled in `dispatch`, which owns the `tiny_http::Request`: call
//! `request.upgrade("websocket", response)` there and hand the returned stream
//! (`Box<dyn ReadWrite + Send>`) to the thread that runs the session. The
//! per-request thread is free to live as long as it likes.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use tiny_http::{Header, Request, Response, Server};

use super::Info;
use super::bridge::{AskError, UiBridge, UiRequest};
use super::ids;
use super::lockout::Lockout;
use super::router::{self, Route};

pub const PIN_HEADER: &str = "X-LightBeat-Pin";

/// How long a request waits for the UI thread before it is answered with 503.
const UI_TIMEOUT: Duration = Duration::from_secs(3);
/// Requests handled at the same time; more are answered with 503 at once.
const MAX_IN_FLIGHT: usize = 16;

/// What the server threads read, written by the UI thread.
pub struct Shared {
    pub bridge: Arc<UiBridge>,
    state: Mutex<PublicState>,
    lockout: Mutex<Lockout>,
}

struct PublicState {
    pin: String,
    info: Info,
}

impl Shared {
    pub fn new(bridge: Arc<UiBridge>) -> Arc<Self> {
        Arc::new(Self {
            bridge,
            state: Mutex::new(PublicState { pin: String::new(), info: Info::default() }),
            lockout: Mutex::new(Lockout::default()),
        })
    }

    /// The UI thread publishes who we are and the PIN to ask for.
    pub fn publish(&self, pin: &str, info: Info) {
        let mut state = self.state.lock();
        state.pin = pin.to_string();
        state.info = info;
    }
}

/// The running server; dropping it stops it.
pub struct HttpServer {
    server: Arc<Server>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    port: u16,
}

impl HttpServer {
    /// Bind to every interface. `port` 0 picks a free one (tests).
    pub fn start(port: u16, shared: Arc<Shared>) -> Result<Self, String> {
        let server = Server::http(("0.0.0.0", port)).map_err(|e| format!("port {port}: {e}"))?;
        let bound = server.server_addr().to_ip().map(|a| a.port()).unwrap_or(port);
        let server = Arc::new(server);
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (server, stop) = (server.clone(), stop.clone());
            std::thread::Builder::new()
                .name("net-http".into())
                .spawn(move || accept_loop(&server, &stop, &shared))
                .map_err(|e| e.to_string())?
        };
        Ok(Self { server, stop, thread: Some(thread), port: bound })
    }

    pub fn port(&self) -> u16 {
        self.port
    }
}

impl Drop for HttpServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.server.unblock();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn accept_loop(server: &Server, stop: &AtomicBool, shared: &Arc<Shared>) {
    let in_flight = Arc::new(AtomicUsize::new(0));
    while !stop.load(Ordering::Relaxed) {
        let request = match server.recv_timeout(Duration::from_millis(250)) {
            Ok(Some(r)) => r,
            Ok(None) => continue,
            Err(_) => break,
        };
        if in_flight.fetch_add(1, Ordering::Relaxed) >= MAX_IN_FLIGHT {
            in_flight.fetch_sub(1, Ordering::Relaxed);
            respond(request, 503, "busy");
            continue;
        }
        let (shared, in_flight_done) = (shared.clone(), in_flight.clone());
        let spawned = std::thread::Builder::new().name("net-request".into()).spawn(move || {
            dispatch(&shared, request);
            in_flight_done.fetch_sub(1, Ordering::Relaxed);
        });
        if spawned.is_err() {
            in_flight.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

fn dispatch(shared: &Shared, request: Request) {
    let route = router::route(request.method().as_str(), request.url());
    match route {
        Route::Info => {
            let body = serde_json::to_string(&shared.state.lock().info).unwrap_or_default();
            respond(request, 200, &body);
        }
        Route::Setup | Route::Project => {
            if let Err((code, why)) = authorize(shared, &request) {
                respond(request, code, why);
                return;
            }
            let ask = if route == Route::Setup { UiRequest::Setup } else { UiRequest::Project };
            match shared.bridge.ask(ask, UI_TIMEOUT) {
                Ok(body) => respond(request, 200, &body),
                Err(AskError::Timeout) => respond(request, 503, "LightBeat did not answer in time"),
                Err(AskError::Closed) => respond(request, 503, "LightBeat is closing"),
                Err(AskError::Failed(why)) => respond(request, 500, &why),
            }
        }
        Route::MethodNotAllowed => respond(request, 405, "method not allowed"),
        Route::NotFound => respond(request, 404, "not found"),
    }
}

/// The PIN rule: 429 while the address is blocked, 403 for a missing or wrong
/// PIN (only a wrong one counts towards the block).
fn authorize(shared: &Shared, request: &Request) -> Result<(), (u16, &'static str)> {
    let ip = request.remote_addr().map(SocketAddr::ip);
    let now = Instant::now();
    if let Some(ip) = ip
        && !shared.lockout.lock().allowed(ip, now)
    {
        return Err((429, "too many wrong PINs, try again later"));
    }
    let given = request
        .headers()
        .iter()
        .find(|h| h.field.equiv(PIN_HEADER))
        .map(|h| h.value.as_str().trim().to_string());
    let Some(given) = given else { return Err((403, "PIN required")) };
    let right = {
        let state = shared.state.lock();
        !state.pin.is_empty() && ids::same_secret(&given, &state.pin)
    };
    if let Some(ip) = ip {
        let mut lockout = shared.lockout.lock();
        if right { lockout.right_pin(ip) } else { lockout.wrong_pin(ip, now) }
    }
    if right { Ok(()) } else { Err((403, "wrong PIN")) }
}

fn respond(request: Request, code: u16, body: &str) {
    let json = body.starts_with('{') || body.starts_with('[');
    let kind = if json { "application/json" } else { "text/plain; charset=utf-8" };
    let response = Response::from_string(body)
        .with_status_code(code)
        .with_header(header("Content-Type", kind))
        .with_header(header("Cache-Control", "no-store"));
    // The client may have hung up.
    let _ = request.respond(response);
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("static header text is valid")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start() -> (HttpServer, Arc<Shared>, std::thread::JoinHandle<()>, Arc<AtomicBool>) {
        let bridge = UiBridge::new();
        let shared = Shared::new(bridge.clone());
        let info = Info { name: "Test".into(), instance_id: "abc".into(), ..Info::default() };
        shared.publish("123456", info);
        let server = HttpServer::start(0, shared.clone()).expect("a free port");
        // Stands in for the UI thread.
        let done = Arc::new(AtomicBool::new(false));
        let answerer = {
            let done = done.clone();
            std::thread::spawn(move || {
                while !done.load(Ordering::Relaxed) {
                    for p in bridge.take_pending() {
                        let body = match p.request {
                            UiRequest::Setup => r#"{"setup":true}"#,
                            UiRequest::Project => r#"{"project":true}"#,
                        };
                        p.answer(Ok(body.to_string()));
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
            })
        };
        (server, shared, answerer, done)
    }

    fn get(port: u16, path: &str, pin: Option<&str>) -> (u16, String) {
        let mut req = ureq::get(&format!("http://127.0.0.1:{port}{path}")).timeout(Duration::from_secs(5));
        if let Some(pin) = pin {
            req = req.set(PIN_HEADER, pin);
        }
        match req.call() {
            Ok(r) => (r.status(), r.into_string().unwrap_or_default()),
            Err(ureq::Error::Status(code, r)) => (code, r.into_string().unwrap_or_default()),
            Err(e) => panic!("{e}"),
        }
    }

    #[test]
    fn info_is_open_and_the_rest_needs_the_pin() {
        let (server, _shared, answerer, done) = start();
        let port = server.port();
        let (code, body) = get(port, "/api/info", None);
        assert_eq!(code, 200);
        let info: Info = serde_json::from_str(&body).unwrap();
        assert_eq!((info.app.as_str(), info.name.as_str(), info.instance_id.as_str()), ("lightbeat", "Test", "abc"));

        assert_eq!(get(port, "/api/setup", None).0, 403);
        assert_eq!(get(port, "/api/project", Some("000000")).0, 403);
        assert_eq!(get(port, "/api/setup", Some("123456")), (200, r#"{"setup":true}"#.to_string()));
        assert_eq!(get(port, "/api/project", Some("123456")), (200, r#"{"project":true}"#.to_string()));
        assert_eq!(get(port, "/nothing", None).0, 404);

        done.store(true, Ordering::Relaxed);
        answerer.join().unwrap();
    }

    #[test]
    fn five_wrong_pins_lock_the_address_out() {
        let (server, _shared, answerer, done) = start();
        let port = server.port();
        for _ in 0..5 {
            assert_eq!(get(port, "/api/setup", Some("999999")).0, 403);
        }
        // Even the right PIN is refused now.
        assert_eq!(get(port, "/api/setup", Some("123456")).0, 429);
        // The open route is not.
        assert_eq!(get(port, "/api/info", None).0, 200);
        done.store(true, Ordering::Relaxed);
        answerer.join().unwrap();
    }

    #[test]
    fn a_taken_port_is_an_error_not_a_panic() {
        let (server, shared, answerer, done) = start();
        assert!(HttpServer::start(server.port(), shared).is_err());
        done.store(true, Ordering::Relaxed);
        answerer.join().unwrap();
    }

    #[test]
    fn an_unanswered_request_is_a_503() {
        let bridge = UiBridge::new();
        let shared = Shared::new(bridge);
        shared.publish("123456", Info::default());
        let server = HttpServer::start(0, shared).unwrap();
        // The queue is never read, so the 3 s timeout runs out.
        assert_eq!(get(server.port(), "/api/setup", Some("123456")).0, 503);
    }
}
