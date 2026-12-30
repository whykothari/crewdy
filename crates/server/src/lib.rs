//! The Crewdy server. It listens on 127.0.0.1 only and gives every frontend one WebSocket: the app window, a
//! browser, and tests. Each start makes a new token, and a client must send it first. The server also checks
//! the Host and Origin headers, so another web page on this computer cannot use it.
//!
//! Remote access (issue 29) needs its own sign-in first, so this server never binds another address.

use axum::Router;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Request as HttpRequest, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use crewdy_core::api::Crewdy;
use crewdy_core::{Result, gateway, new_token};
use crewdy_protocol::{Event, Hello, Reply, Request, SOCKET_PATH};
use serde_json::Value;
use std::net::{Ipv4Addr, TcpListener};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::broadcast;

/// A client that sends no token in this time is closed.
const HELLO_WAIT: Duration = Duration::from_secs(5);
/// Events that a slow client has not read yet. A client that falls further behind reads the view again.
const EVENT_BACKLOG: usize = 256;
/// Origins of the app window: macOS uses the first, Linux the others.
const APP_ORIGINS: [&str; 3] = ["tauri://localhost", "http://tauri.localhost", "https://tauri.localhost"];

/// Sends events to every connected client. Make it before the host, because the host sends events through it.
#[derive(Clone)]
pub struct Events(broadcast::Sender<String>);

impl Default for Events {
    fn default() -> Self {
        Self(broadcast::channel(EVENT_BACKLOG).0)
    }
}

impl Events {
    pub fn send(&self, event: &str, payload: Value) {
        let event = Event { event: event.into(), payload };
        if let Ok(text) = serde_json::to_string(&event) {
            // An error means that no client is connected now, which is fine.
            let _ = self.0.send(text);
        }
    }
}

pub struct Options {
    /// 0 picks a free port.
    pub port: u16,
    /// A folder to serve as the web page, for tests in a browser. The app serves its page itself.
    pub site: Option<PathBuf>,
    /// Write each request to stderr, so a person or an agent can read what happened.
    pub log: bool,
}

pub struct Server {
    pub port: u16,
    pub token: String,
}

impl Server {
    pub fn socket_url(&self) -> String {
        format!("ws://127.0.0.1:{}{SOCKET_PATH}", self.port)
    }

    /// The page with the token, for a browser. Only a server with a site serves the page.
    pub fn page_url(&self) -> String {
        format!("http://127.0.0.1:{}/#token={}", self.port, self.token)
    }
}

struct Shared {
    crewdy: &'static Crewdy,
    events: Events,
    token: String,
    port: u16,
    site: Option<PathBuf>,
    log: bool,
}

/// Compares in constant time, so the time of a wrong guess tells nothing about the token.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn host_ok(headers: &HeaderMap, port: u16) -> bool {
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok());
    host.is_some_and(|host| host == format!("127.0.0.1:{port}") || host == format!("localhost:{port}"))
}

/// A client with no Origin is not a web page, so another site cannot use it. It still needs the token.
fn origin_ok(headers: &HeaderMap, port: u16) -> bool {
    let Some(origin) = headers.get(header::ORIGIN) else {
        return true;
    };
    let Ok(origin) = origin.to_str() else {
        return false;
    };
    APP_ORIGINS.contains(&origin)
        || origin == format!("http://127.0.0.1:{port}")
        || origin == format!("http://localhost:{port}")
}

/// Starts the server on its own thread and returns when it listens.
pub fn start(crewdy: &'static Crewdy, events: Events, options: Options) -> Result<Server> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, options.port))?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    let token = new_token()?;
    crewdy.gateway.set_port(port)?;
    let shared = Arc::new(Shared {
        crewdy,
        events,
        token: token.clone(),
        port,
        site: options.site,
        log: options.log,
    });
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    std::thread::Builder::new()
        .name("crewdy-server".into())
        .spawn(move || {
            runtime.block_on(async move {
                let listener = match tokio::net::TcpListener::from_std(listener) {
                    Ok(listener) => listener,
                    Err(error) => return eprintln!("crewdy server: {error}"),
                };
                if let Err(error) = axum::serve(listener, router(shared)).await {
                    eprintln!("crewdy server: {error}");
                }
            });
        })?;
    Ok(Server { port, token })
}

fn router(shared: Arc<Shared>) -> Router {
    let mut router = Router::new().route(SOCKET_PATH, get(socket)).route(gateway::PATH, post(tools)).route(gateway::HELLO, get(prove)).route(gateway::SIGNED_IN, get(signed_in));
    if shared.site.is_some() {
        router = router.fallback(get(page));
    }
    router
        .layer(middleware::from_fn_with_state(shared.clone(), check_headers))
        .with_state(shared)
}

/// Refuses a request with a Host or Origin that is not this server or the app. This stops DNS rebinding and
/// other web pages.
async fn check_headers(State(shared): State<Arc<Shared>>, request: HttpRequest, next: Next) -> Response {
    let headers = request.headers();
    if !host_ok(headers, shared.port) || !origin_ok(headers, shared.port) {
        if shared.log {
            eprintln!("refused {} from origin {:?}", request.uri().path(), headers.get(header::ORIGIN));
        }
        return StatusCode::FORBIDDEN.into_response();
    }
    next.run(request).await
}

/// The gateway for the agents. An agent has a token for its turn, which is not the token of the clients.
async fn tools(State(shared): State<Arc<Shared>>, headers: HeaderMap, body: String) -> Response {
    let token = headers.get(header::AUTHORIZATION).and_then(|value| value.to_str().ok()).and_then(|value| value.strip_prefix("Bearer "));
    let (Some(token), Ok(message)) = (token.map(String::from), serde_json::from_str::<Value>(&body)) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    // A call can wait for the person, so it runs off the async threads.
    let answer = tokio::task::spawn_blocking(move || shared.crewdy.gateway_call(&token, &message)).await;
    match answer {
        Ok(Ok(Some(answer))) => ([(header::CONTENT_TYPE, "application/json")], answer.to_string()).into_response(),
        Ok(Ok(None)) => StatusCode::ACCEPTED.into_response(),
        Ok(Err(_)) => StatusCode::FORBIDDEN.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// Shows `crewdy mcp` that this is Crewdy, before it sends a token. The answer gives nothing away about the secret.
async fn prove(State(shared): State<Arc<Shared>>, request: HttpRequest) -> Response {
    let proof = shared.crewdy.gateway.proof(request.uri().query().unwrap_or_default());
    proof.map_or_else(|| StatusCode::NOT_FOUND.into_response(), IntoResponse::into_response)
}

/// The page where the browser comes back from the sign-in to an app. It has no token, so it works only with the secret
/// that Crewdy put in the address of the sign-in.
async fn signed_in(State(shared): State<Arc<Shared>>, request: HttpRequest) -> Response {
    let query = request.uri().query().unwrap_or_default().to_string();
    let line = tokio::task::spawn_blocking(move || shared.crewdy.signed_in(&query)).await;
    let line = line.unwrap_or_else(|_| "The sign-in did not work. Start it again in Crewdy.".into());
    // Plain text, because the line can have words from the app.
    ([(header::CONTENT_TYPE, "text/plain; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], line).into_response()
}

async fn socket(State(shared): State<Arc<Shared>>, upgrade: WebSocketUpgrade) -> Response {
    upgrade.on_upgrade(move |socket| serve_client(shared, socket))
}

async fn send<T: serde::Serialize>(socket: &mut WebSocket, message: &T) -> bool {
    let Ok(text) = serde_json::to_string(message) else {
        return false;
    };
    socket.send(Message::Text(text.into())).await.is_ok()
}

async fn hello(shared: &Shared, socket: &mut WebSocket) -> bool {
    let Ok(Some(Ok(Message::Text(text)))) = tokio::time::timeout(HELLO_WAIT, socket.recv()).await else {
        return false;
    };
    serde_json::from_str::<Hello>(&text).is_ok_and(|hello| same(&hello.token, &shared.token))
}

async fn serve_client(shared: Arc<Shared>, mut socket: WebSocket) {
    if !hello(&shared, &mut socket).await {
        if shared.log {
            eprintln!("refused a client with no valid token");
        }
        let _ = socket.send(Message::Close(None)).await;
        return;
    }
    let mut events = shared.events.0.subscribe();
    let (replies, mut finished) = tokio::sync::mpsc::unbounded_channel::<Reply>();
    if !send(&mut socket, &Event { event: "ready".into(), payload: Value::Null }).await {
        return;
    }
    loop {
        tokio::select! {
            message = socket.recv() => {
                let text = match message {
                    Some(Ok(Message::Text(text))) => text,
                    Some(Ok(Message::Close(_)) | Err(_)) | None => return,
                    Some(Ok(_)) => continue,
                };
                let request: Request = match serde_json::from_str(&text) {
                    Ok(request) => request,
                    Err(error) => {
                        let reply = Reply { id: 0, ok: None, error: Some(format!("Bad request: {error}")) };
                        if !send(&mut socket, &reply).await { return; }
                        continue;
                    }
                };
                let (shared, replies) = (shared.clone(), replies.clone());
                // Commands can wait on files, a harness, or the microphone, so they run off the async threads.
                tokio::task::spawn_blocking(move || {
                    let started = Instant::now();
                    let result = shared.crewdy.call(&request.cmd, &request.args);
                    if shared.log {
                        let outcome = result.as_ref().map_or_else(|e| format!("error: {e}"), |_| "ok".into());
                        eprintln!("{} {outcome} {}ms", request.cmd, started.elapsed().as_millis());
                    }
                    let reply = match result {
                        Ok(value) => Reply { id: request.id, ok: Some(value), error: None },
                        Err(error) => Reply { id: request.id, ok: None, error: Some(error.to_string()) },
                    };
                    let _ = replies.send(reply);
                });
            }
            Some(reply) = finished.recv() => {
                if !send(&mut socket, &reply).await { return; }
            }
            event = events.recv() => {
                let text = match event {
                    Ok(text) => text,
                    // The client missed events. A changed event makes it read the whole view again.
                    Err(broadcast::error::RecvError::Lagged(_)) => r#"{"event":"changed","payload":null}"#.into(),
                    Err(broadcast::error::RecvError::Closed) => return,
                };
                if socket.send(Message::Text(text.into())).await.is_err() { return; }
            }
        }
    }
}

fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        Some("woff2") => "font/woff2",
        _ => "text/plain; charset=utf-8",
    }
}

/// Serves a file of the site. The policy is the app's policy, so a browser test also checks it.
async fn page(State(shared): State<Arc<Shared>>, request: HttpRequest) -> Response {
    let Some(site) = &shared.site else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let wanted = request.uri().path().trim_start_matches('/');
    let wanted = if wanted.is_empty() { "index.html" } else { wanted };
    let relative = Path::new(wanted);
    if !relative.components().all(|part| matches!(part, Component::Normal(_))) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let path = site.join(relative);
    let Ok(body) = tokio::fs::read(&path).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let policy = format!(
        "default-src 'self'; style-src 'self'; script-src 'self'; img-src 'self' data:; connect-src ws://127.0.0.1:{}",
        shared.port
    );
    (
        [
            (header::CONTENT_TYPE, content_type(&path).to_string()),
            (header::CACHE_CONTROL, "no-store".into()),
            (header::CONTENT_SECURITY_POLICY, policy),
        ],
        body,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn headers(host: &str, origin: Option<&str>) -> HeaderMap {
        let mut map = HeaderMap::new();
        map.insert(header::HOST, HeaderValue::from_str(host).unwrap());
        if let Some(origin) = origin {
            map.insert(header::ORIGIN, HeaderValue::from_str(origin).unwrap());
        }
        map
    }

    #[test]
    fn only_this_server_and_the_app_pass_the_header_checks() {
        assert!(host_ok(&headers("127.0.0.1:4000", None), 4000));
        assert!(host_ok(&headers("localhost:4000", None), 4000));
        assert!(!host_ok(&headers("evil.example:4000", None), 4000));
        assert!(!host_ok(&headers("127.0.0.1:4001", None), 4000));
        assert!(origin_ok(&headers("127.0.0.1:4000", Some("tauri://localhost")), 4000));
        assert!(origin_ok(&headers("127.0.0.1:4000", Some("http://127.0.0.1:4000")), 4000));
        assert!(!origin_ok(&headers("127.0.0.1:4000", Some("https://evil.example")), 4000));
        assert!(!origin_ok(&headers("127.0.0.1:4000", Some("http://127.0.0.1:4001")), 4000));
    }

    #[test]
    fn tokens_are_new_each_time_and_compare_exactly() {
        let (a, b) = (new_token().unwrap(), new_token().unwrap());
        assert_ne!(a, b);
        assert_eq!(a.len(), 43);
        assert!(same(&a, &a.clone()));
        assert!(!same(&a, &b));
        assert!(!same(&a, &a[1..]));
    }
}
