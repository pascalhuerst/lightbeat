//! The HTTP server: one accept thread, and one short-lived thread per request
//! so that a request waiting for the UI thread never holds up the others.
//!
//! A route that must keep the connection (the WebSocket of a later feature)
//! is handled in `dispatch`, which owns the `tiny_http::Request`: call
//! `request.upgrade("websocket", response)` there and hand the returned stream
//! (`Box<dyn ReadWrite + Send>`) to the thread that runs the session. The
//! per-request thread is free to live as long as it likes.

use std::io::Read;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::Deserialize;
use tiny_http::{Header, Request, Response, Server, StatusCode};
use tungstenite::protocol::Role;

use super::Info;
use super::bridge::{AskError, UiBridge, UiRequest};
use super::ids;
use super::lockout::Lockout;
use super::router::{self, Route};
use super::web::hub::WebDesk;
use super::layer::hub::LayerHub;
use super::layer::session as layer_session;
use super::web::session;

pub const PIN_HEADER: &str = "X-LightBeat-Pin";

/// How long a request waits for the UI thread before it is answered with 503.
const UI_TIMEOUT: Duration = Duration::from_secs(3);
/// Requests handled at the same time; more are answered with 503 at once.
const MAX_IN_FLIGHT: usize = 16;
/// The login body is a PIN; anything longer is not one.
const LOGIN_BODY_MAX: u64 = 512;

/// What the server threads read, written by the UI thread.
pub struct Shared {
    pub bridge: Arc<UiBridge>,
    /// What the web Desk's sessions share with the UI thread.
    pub web: Arc<WebDesk>,
    /// The layers guests stream in.
    pub layers: Arc<LayerHub>,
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
            web: Arc::new(WebDesk::default()),
            layers: Arc::new(LayerHub::default()),
            state: Mutex::new(PublicState { pin: String::new(), info: Info::default() }),
            lockout: Mutex::new(Lockout::default()),
        })
    }

    /// The UI thread publishes who we are and the PIN to ask for.
    pub fn publish(&self, pin: &str, info: Info) {
        let mut state = self.state.lock();
        if state.pin != pin {
            // Whoever knew the old PIN is out.
            self.web.end_all_sessions();
        }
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
        Route::Page => {
            shared.web.note_interest();
            respond_html(request, &super::web::page());
        }
        Route::Login => login(shared, request),
        Route::Ws => websocket(shared, request),
        Route::Layer => layer_socket(shared, request),
        Route::MethodNotAllowed => respond(request, 405, "method not allowed"),
        Route::NotFound => respond(request, 404, "not found"),
    }
}

/// The PIN rule: 429 while the address is blocked, 403 for a missing or wrong
/// PIN (only a wrong one counts towards the block).
fn authorize(shared: &Shared, request: &Request) -> Result<(), (u16, &'static str)> {
    let given = request
        .headers()
        .iter()
        .find(|h| h.field.equiv(PIN_HEADER))
        .map(|h| h.value.as_str().trim().to_string());
    check_pin(shared, request.remote_addr().map(SocketAddr::ip), given.as_deref())
}

fn check_pin(shared: &Shared, ip: Option<std::net::IpAddr>, given: Option<&str>) -> Result<(), (u16, &'static str)> {
    let now = Instant::now();
    if let Some(ip) = ip
        && !shared.lockout.lock().allowed(ip, now)
    {
        return Err((429, "too many wrong PINs, try again later"));
    }
    let Some(given) = given else { return Err((403, "PIN required")) };
    let right = {
        let state = shared.state.lock();
        !state.pin.is_empty() && ids::same_secret(given.trim(), &state.pin)
    };
    if let Some(ip) = ip {
        let mut lockout = shared.lockout.lock();
        if right { lockout.right_pin(ip) } else { lockout.wrong_pin(ip, now) }
    }
    if right { Ok(()) } else { Err((403, "wrong PIN")) }
}

/// `POST /api/login {"pin":"123456"}`: the page's way in. A browser cannot set
/// a header on a WebSocket, so the PIN is traded once for a token that goes in
/// the address of `/ws`. The PIN rules (and the lockout) are the same.
fn login(shared: &Shared, mut request: Request) {
    #[derive(Deserialize)]
    struct Login {
        pin: String,
    }
    let mut body = String::new();
    let _ = request.as_reader().take(LOGIN_BODY_MAX).read_to_string(&mut body);
    let given = serde_json::from_str::<Login>(&body).ok().map(|l| l.pin);
    let ip = request.remote_addr().map(SocketAddr::ip);
    match check_pin(shared, ip, given.as_deref()) {
        Ok(()) => {
            shared.web.note_interest();
            let token = shared.web.issue_token(Instant::now());
            respond(request, 200, &serde_json::json!({ "token": token }).to_string());
        }
        Err((code, why)) => respond(request, code, why),
    }
}

/// The upgrade both WebSocket routes share. The handshake is always
/// completed so that the client learns why it is refused (a `bye` message
/// says "token", "locked" or "busy"); a browser sees only "failed" in a
/// refused upgrade.
struct Upgraded {
    stream: Box<dyn tiny_http::ReadWrite + Send>,
    token: String,
    blocked: bool,
}

fn upgrade(shared: &Shared, request: Request) -> Option<Upgraded> {
    let key = request.headers().iter().find(|h| h.field.equiv("Sec-WebSocket-Key")).map(|h| h.value.as_str().trim().to_string());
    let Some(key) = key else {
        respond(request, 400, "a WebSocket upgrade is needed");
        return None;
    };
    let token = router::query_param(request.url(), "token").unwrap_or("").to_string();
    let ip = request.remote_addr().map(SocketAddr::ip);
    let blocked = ip.is_some_and(|ip| !shared.lockout.lock().allowed(ip, Instant::now()));
    let accept = tungstenite::handshake::derive_accept_key(key.as_bytes());
    let response = Response::new_empty(StatusCode(101)).with_header(header("Sec-WebSocket-Accept", &accept));
    Some(Upgraded { stream: request.upgrade("websocket", response), token, blocked })
}

/// `GET /layer?token=T`: a guest streaming the layers of its stacks. Its
/// thread reads frames into the layer hub until the guest goes.
fn layer_socket(shared: &Shared, request: Request) {
    let Some(Upgraded { stream, token, blocked }) = upgrade(shared, request) else { return };
    let ws = tungstenite::WebSocket::from_raw_socket(stream, Role::Server, Some(layer_session::socket_config()));
    if blocked {
        return layer_session::refuse(ws, "locked");
    }
    if !shared.web.token_ok(&token, Instant::now()) {
        return layer_session::refuse(ws, "token");
    }
    let (layers, web) = (shared.layers.clone(), shared.web.clone());
    let _ = std::thread::Builder::new()
        .name("net-layer-session".into())
        .spawn(move || layer_session::run(ws, &layers, || web.token_ok(&token, Instant::now())));
}

/// `GET /ws?token=T`: the web Desk's session, on a thread of its own so that
/// it does not use up one of the request slots.
fn websocket(shared: &Shared, request: Request) {
    let Some(Upgraded { stream, token, blocked }) = upgrade(shared, request) else { return };
    let ws = tungstenite::WebSocket::from_raw_socket(stream, Role::Server, Some(session::socket_config()));
    if blocked {
        return session::refuse(ws, "locked");
    }
    if !shared.web.token_ok(&token, Instant::now()) {
        return session::refuse(ws, "token");
    }
    let Some(guard) = shared.web.join() else { return session::refuse(ws, "busy") };
    shared.web.note_interest();
    let web = shared.web.clone();
    // If the thread cannot start, `ws` and the guard are dropped with it.
    let _ = std::thread::Builder::new().name("net-web-session".into()).spawn(move || session::run(ws, &web, &token, &guard));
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

fn respond_html(request: Request, body: &str) {
    let response = Response::from_string(body)
        .with_header(header("Content-Type", "text/html; charset=utf-8"))
        .with_header(header("Cache-Control", "no-store"));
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

    fn post_login(port: u16, pin: &str) -> (u16, String) {
        let body = serde_json::json!({ "pin": pin }).to_string();
        match ureq::post(&format!("http://127.0.0.1:{port}/api/login")).timeout(Duration::from_secs(5)).send_string(&body) {
            Ok(r) => (r.status(), r.into_string().unwrap_or_default()),
            Err(ureq::Error::Status(code, r)) => (code, r.into_string().unwrap_or_default()),
            Err(e) => panic!("{e}"),
        }
    }

    /// A browser's side of the handshake, by hand.
    fn open_socket(port: u16, token: &str) -> tungstenite::WebSocket<std::net::TcpStream> {
        use std::io::{Read, Write};
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let request = format!(
            "GET /ws?token={token} HTTP/1.1\r\nHost: 127.0.0.1\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).unwrap();
        // Byte by byte up to the blank line: a refused socket is sent its
        // "bye" right behind the headers, and a buffered reader would
        // swallow it before the WebSocket gets the stream.
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            stream.read_exact(&mut byte).unwrap();
            head.push(byte[0]);
        }
        let head = String::from_utf8(head).unwrap();
        let mut lines = head.lines();
        let status = lines.next().unwrap_or_default();
        assert!(status.contains("101"), "{status}");
        let accept = lines
            .find(|line| line.to_ascii_lowercase().starts_with("sec-websocket-accept"))
            .and_then(|line| line.split_once(':'))
            .map(|(_, value)| value.trim().to_string())
            .unwrap_or_default();
        // The example key of RFC 6455.
        assert_eq!(accept, "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
        tungstenite::WebSocket::from_raw_socket(stream, Role::Client, None)
    }

    fn next_msg(ws: &mut tungstenite::WebSocket<std::net::TcpStream>) -> serde_json::Value {
        match ws.read().unwrap() {
            tungstenite::Message::Text(t) => serde_json::from_str(t.as_str()).unwrap(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_page_is_open_and_themed() {
        let (server, _shared, answerer, done) = start();
        let (code, html) = get(server.port(), "/", None);
        assert_eq!(code, 200);
        assert!(html.contains("LightBeat Desk"));
        assert!(html.contains("--bg:#"), "the theme is in");
        done.store(true, Ordering::Relaxed);
        answerer.join().unwrap();
    }

    #[test]
    fn a_browser_trades_the_pin_for_a_token_and_plays_a_fader() {
        use crate::engine::mappings::HandControl;
        use crate::engine::types::new_shared_state;
        use crate::net::web::controls::{Facts, Part, derive};
        use crate::net::web::hub::{ItemSpec, assemble};

        let (server, shared, answerer, done) = start();
        let port = server.port();
        assert_eq!(post_login(port, "000000").0, 403);
        let (code, body) = post_login(port, "123456");
        assert_eq!(code, 200);
        let token = serde_json::from_str::<serde_json::Value>(&body).unwrap()["token"].as_str().unwrap().to_string();

        let node = new_shared_state(0, 1);
        {
            let mut n = node.lock();
            n.hand_controls = vec![HandControl::level("value")];
            n.hand_values = vec![0.25];
        }
        let derived = {
            let n = node.lock();
            derive(&Facts { type_name: "Fader", part: Part::Node, setting_label: "", shared: &n, shown: None })
        };
        shared.web.publish(assemble(
            "Test",
            Vec::new(),
            vec![ItemSpec { page: 0, rect: [0.0, 0.0, 80.0, 200.0], title: "Fader".into(), node: node.clone(), derived }],
        ));

        let mut ws = open_socket(port, &token);
        ws.send(tungstenite::Message::text(r#"{"t":"sync"}"#)).unwrap();
        let layout = next_msg(&mut ws);
        assert_eq!(layout["t"], "layout");
        assert_eq!(layout["name"], "Test");
        assert_eq!(layout["items"][0]["controls"][0]["kind"], "fader");
        let version = layout["version"].as_u64().unwrap();
        let values = next_msg(&mut ws);
        assert_eq!(values["t"], "values");
        assert_eq!(values["v"][0]["v"], 0.25);
        assert_eq!(shared.web.connected(Instant::now()), 1);

        ws.send(tungstenite::Message::text(format!(r#"{{"t":"set","l":{version},"id":0,"v":0.8}}"#))).unwrap();
        // A message of another layout is dropped.
        ws.send(tungstenite::Message::text(r#"{"t":"set","l":999,"id":0,"v":0.1}"#)).unwrap();
        ws.send(tungstenite::Message::text(r#"{"t":"sync"}"#)).unwrap();
        let started = Instant::now();
        while node.lock().pending_hand.is_empty() && started.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(node.lock().pending_hand, vec![("value".to_string(), 0.8)]);

        // The engine moved it: the next sync brings the new reading.
        node.lock().hand_values = vec![0.8];
        ws.send(tungstenite::Message::text(r#"{"t":"sync"}"#)).unwrap();
        let moved = next_msg(&mut ws);
        assert_eq!(moved["v"][0]["v"].as_f64().map(|v| (v * 10.0).round()), Some(8.0));

        // A new PIN ends the session at its next message.
        shared.publish("654321", Info::default());
        ws.send(tungstenite::Message::text(r#"{"t":"sync"}"#)).unwrap();
        assert_eq!(next_msg(&mut ws), serde_json::json!({"t": "bye", "why": "token"}));

        done.store(true, Ordering::Relaxed);
        answerer.join().unwrap();
    }

    #[test]
    fn a_socket_with_a_bad_token_is_told_so_and_gets_nothing() {
        let (server, shared, answerer, done) = start();
        let mut ws = open_socket(server.port(), "not-a-token");
        assert_eq!(next_msg(&mut ws), serde_json::json!({"t": "bye", "why": "token"}));
        assert_eq!(shared.web.connected(Instant::now()), 0);
        done.store(true, Ordering::Relaxed);
        answerer.join().unwrap();
    }

    #[test]
    fn a_page_request_without_an_upgrade_is_refused() {
        let (server, _shared, answerer, done) = start();
        assert_eq!(get(server.port(), "/ws?token=x", None).0, 400);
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
