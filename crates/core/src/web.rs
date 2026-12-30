//! One web request with the system's `curl`, for the apps and their sign-in. The address, the headers, and the body can
//! hold a token, so they go in through the standard input, where no other program can see them.

use crate::mcp::STOPPED;
use crate::fetch::Address;
use crate::harness::Stop;
use crate::{Result, platform};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStderr, ChildStdout, Stdio};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::thread;
use std::time::Duration;

const CONNECT_SECONDS: &str = "15";
/// How often a running request looks at its `Stop`.
const TICK: Duration = Duration::from_millis(100);
/// The longest answer that Crewdy reads.
const BYTES: u64 = 10_000_000;

#[derive(Default)]
pub struct Request<'a> {
    pub url: &'a str,
    pub headers: Vec<(String, String)>,
    /// With a body, the request is a POST.
    pub body: Option<String>,
    pub seconds: u64,
    /// Refuse an address on this computer or a private network, because the address comes from a server and not from the
    /// person.
    pub public: bool,
    /// Ends the request early.
    pub stop: Option<&'a Stop>,
}

#[derive(Debug, Default)]
pub struct Response {
    pub status: u16,
    headers: Vec<(String, String)>,
    pub body: String,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(known, _)| known.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str())
    }
}

/// A quoted value in a curl config. A line break in it could add another option or header.
fn quoted(value: &str) -> Result<String> {
    if value.chars().any(char::is_control) {
        return Err("An address or a header has a character that is not allowed".into());
    }
    Ok(format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\"")))
}

/// Checks that an address is safe for a secret: https, or plain http on this computer.
pub fn check(url: &str) -> Result<Address> {
    let address = Address::parse(url)?;
    if address.scheme == "https" || address.is_local() { Ok(address) } else { Err("Use an https address".into()) }
}

fn config(request: &Request, address: &Address) -> Result<String> {
    let mut lines = vec![
        format!("url = {}", quoted(request.url)?),
        format!("max-time = {}", request.seconds),
        format!("connect-timeout = {CONNECT_SECONDS}"),
    ];
    if request.public {
        let server = address.server()?;
        let ip = if server.is_ipv6() { format!("[{}]", server.ip()) } else { server.ip().to_string() };
        lines.push(format!("resolve = \"{}:{}:{ip}\"", address.host, address.port));
    }
    if address.is_local() || request.public {
        lines.push("noproxy = \"*\"".into());
    }
    for (name, value) in &request.headers {
        lines.push(format!("header = {}", quoted(&format!("{name}: {value}"))?));
    }
    if let Some(body) = &request.body {
        lines.push(format!("data-raw = {}", quoted(body)?));
        // Without this, curl waits a second for a "100 Continue" before a long body.
        lines.push("header = \"Expect:\"".into());
    }
    Ok(lines.join("\n") + "\n")
}

/// Ends curl also when Crewdy has its answer before the server closes the stream.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The status and the headers of the answer, without the "100 Continue" before them.
fn head(lines: &mut impl BufRead) -> Result<Option<Response>> {
    loop {
        let mut line = String::new();
        if lines.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let status = line.split(' ').nth(1).and_then(|status| status.trim().parse().ok()).ok_or("This is not a web server")?;
        let mut response = Response { status, ..Response::default() };
        loop {
            let mut line = String::new();
            if lines.read_line(&mut line)? == 0 || line.trim().is_empty() {
                break;
            }
            if let Some((name, value)) = line.split_once(':') {
                response.headers.push((name.trim().into(), value.trim().into()));
            }
        }
        if status >= 200 {
            return Ok(Some(response));
        }
    }
}

/// Sends a request, with no redirect. When the server answers with a stream of events, the body is the data of the first
/// event that `wanted` takes.
pub fn send(request: &Request, wanted: &mut dyn FnMut(&str) -> bool) -> Result<Response> {
    let config = config(request, &check(request.url)?)?;
    let mut curl = Running(
        platform::command("curl")
            // -q ignores the person's own curl settings.
            .args(["-q", "--silent", "--show-error", "--no-buffer", "--include", "--globoff", "--suppress-connect-headers"])
            .args(["--proto", "=http,https", "--config", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("Crewdy could not start curl: {error}"))?,
    );
    curl.0.stdin.take().ok_or("curl has no input")?.write_all(config.as_bytes())?;
    let (output, errors) = (curl.0.stdout.take().ok_or("curl has no output")?, curl.0.stderr.take().ok_or("curl has no error output")?);
    let (done, running) = channel::<()>();
    let answer = thread::scope(|scope| {
        if let Some(stop) = request.stop {
            let curl = &mut curl.0;
            scope.spawn(move || {
                while running.recv_timeout(TICK) == Err(RecvTimeoutError::Timeout) {
                    if stop.is_stopped() {
                        let _ = curl.kill();
                        break;
                    }
                }
            });
        }
        let answer = read(output, errors, wanted);
        drop(done);
        answer
    });
    if request.stop.is_some_and(Stop::is_stopped) { Err(STOPPED.into()) } else { answer }
}

/// The answer that curl writes.
fn read(output: ChildStdout, mut errors: ChildStderr, wanted: &mut dyn FnMut(&str) -> bool) -> Result<Response> {
    let mut lines = BufReader::new(output.take(BYTES));
    let Some(mut response) = head(&mut lines)? else {
        let mut why = String::new();
        errors.read_to_string(&mut why)?;
        let why = why.trim();
        return Err(why.split_once(") ").map_or(why, |(_, why)| why).to_string().into());
    };
    if !response.header("content-type").is_some_and(|kind| kind.starts_with("text/event-stream")) {
        let mut body = Vec::new();
        lines.read_to_end(&mut body)?;
        response.body = String::from_utf8_lossy(&body).into_owned();
        return Ok(response);
    }
    let mut data: Vec<String> = Vec::new();
    for line in lines.lines() {
        let line = line?;
        if let Some(more) = line.strip_prefix("data:") {
            data.push(more.strip_prefix(' ').unwrap_or(more).into());
        } else if line.is_empty() && !data.is_empty() {
            let event = std::mem::take(&mut data).join("\n");
            if wanted(&event) {
                response.body = event;
                return Ok(response);
            }
        }
    }
    Err("The server closed the connection before its answer".into())
}

/// The value of one hexadecimal pair after a `%`.
fn hex_pair(bytes: &[u8]) -> Option<u8> {
    u8::from_str_radix(std::str::from_utf8(bytes.get(..2)?).ok()?, 16).ok()
}

/// The names and values of a query, such as `code=a%20b&state=c`.
pub fn read_query(query: &str) -> Vec<(String, String)> {
    let plain = |text: &str| {
        let bytes = text.as_bytes();
        let (mut out, mut at) = (Vec::new(), 0);
        while at < bytes.len() {
            match (bytes[at], hex_pair(&bytes[at + 1..])) {
                (b'%', Some(byte)) => {
                    out.push(byte);
                    at += 2;
                }
                (b'+', _) => out.push(b' '),
                (byte, _) => out.push(byte),
            }
            at += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    };
    let pairs = query.split('&').filter(|pair| !pair.is_empty());
    pairs.map(|pair| pair.split_once('=').unwrap_or((pair, ""))).map(|(name, value)| (plain(name), plain(value))).collect()
}

/// A query or a form from names and values.
pub fn query(pairs: &[(&str, &str)]) -> String {
    let safe = |text: &str| -> String {
        text.bytes()
            .map(|byte| match byte {
                b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => char::from(byte).to_string(),
                _ => format!("%{byte:02X}"),
            })
            .collect()
    };
    pairs.iter().map(|(name, value)| format!("{}={}", safe(name), safe(value))).collect::<Vec<_>>().join("&")
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::net::TcpListener;

    /// A server that gives each answer once, in order. It returns its address, and then each request that it got.
    pub fn serve(answers: Vec<String>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        (format!("http://{}", server.local_addr().unwrap()), serve_on(server, answers))
    }

    pub fn serve_on(server: TcpListener, answers: Vec<String>) -> std::thread::JoinHandle<Vec<String>> {
        std::thread::spawn(move || {
            let (mut got, mut open) = (Vec::new(), Vec::new());
            for answer in answers {
                let (mut stream, _) = server.accept().unwrap();
                let mut lines = BufReader::new(stream.try_clone().unwrap());
                let (mut request, mut length) = (String::new(), 0);
                loop {
                    let mut line = String::new();
                    lines.read_line(&mut line).unwrap();
                    if let Some(size) = line.to_lowercase().strip_prefix("content-length:") {
                        length = size.trim().parse().unwrap();
                    }
                    request += &line;
                    if line.trim().is_empty() {
                        break;
                    }
                }
                let mut body = vec![0; length];
                lines.read_exact(&mut body).unwrap();
                got.push(request + &String::from_utf8(body).unwrap());
                stream.write_all(answer.as_bytes()).unwrap();
                // An answer that says that more comes stays open until the end.
                open.push(stream);
            }
            got
        })
    }

    pub fn answer(status: &str, headers: &str, body: &str) -> String {
        format!("HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
    }

    #[test]
    fn a_request_sends_its_body_and_reads_the_answer() {
        let (url, server) = serve(vec![answer("201 Created", "X-Id: 7\r\n", "hi")]);
        let body = r#"{"text":"a \"b\" \\ é [1-9] {a,b} @file"}"#;
        let request = Request {
            url: &format!("{url}/x?a={{b}}"),
            headers: vec![("Authorization".into(), "Bearer \"t\"".into())],
            body: Some(body.into()),
            seconds: 5,
            ..Request::default()
        };
        let response = send(&request, &mut |_| false).unwrap();
        assert_eq!((response.status, response.header("x-id"), response.body.as_str()), (201, Some("7"), "hi"));
        let got = &server.join().unwrap()[0];
        assert!(got.starts_with("POST /x?a={b} ") && got.contains("Authorization: Bearer \"t\"\r\n") && got.ends_with(body), "{got}");
    }

    #[test]
    fn a_stream_ends_at_the_wanted_event() {
        // The server says that more comes, so only the wanted event ends the request.
        let events = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: 999\r\n\r\n: hello\n\ndata: one\n\nevent: x\ndata: two\ndata: 2\n\n";
        let (url, server) = serve(vec![events.into()]);
        let request = Request { url: &url, seconds: 5, ..Request::default() };
        assert_eq!(send(&request, &mut |event| event.starts_with("two")).unwrap().body, "two\n2");
        server.join().unwrap();
    }

    #[test]
    fn a_bad_address_or_header_is_refused() {
        let get = |url: &str, header: &str, public| {
            let headers = vec![("X".into(), header.into())];
            send(&Request { url, headers, seconds: 2, public, ..Request::default() }, &mut |_| false).unwrap_err().to_string()
        };
        assert!(get("http://example.com/", "", false).contains("https"));
        assert!(get("file:///etc/passwd", "", false).contains("http"));
        assert!(get("http://127.0.0.1:1/", "a\noutput = x", false).contains("not allowed"));
        assert!(get("http://127.0.0.1:1/", "a", true).contains("private network"));
        assert!(get("http://127.0.0.1:1/", "a", false).contains("connect"));
    }

    #[test]
    fn a_query_reads_as_it_was_written() {
        let pairs = [("code", "a b&c=é"), ("state", "x~1")];
        assert_eq!(query(&pairs), "code=a%20b%26c%3D%C3%A9&state=x~1");
        let read = read_query("code=a%20b%26c%3D%C3%A9&state=x~1&plus=a+b&bad=%zz%");
        assert_eq!(read[0].1, "a b&c=é");
        assert_eq!((read[2].1.as_str(), read[3].1.as_str()), ("a b", "%zz%"));
    }
}
