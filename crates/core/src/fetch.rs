//! Reads a public web page for a tracker, with the system's `curl`. A page address can come from a bot, so Crewdy
//! checks the address behind each name, also after each redirect, and refuses this computer and private networks.

use crate::{Result, platform};
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, ToSocketAddrs};
use std::process::Stdio;

const REDIRECTS: usize = 5;
const SECONDS: &str = "20";
const BYTES: &str = "3000000";
const UNPACKED: u64 = 12_000_000;
/// The text that goes to the bot.
const TEXT_LIMIT: usize = 12_000;

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_multicast()
        || ip.is_documentation()
        || a == 0
        || a >= 240
        || (a == 100 && (64..128).contains(&b))
        || (a == 192 && b == 0 && c == 0)
        || (a == 198 && (18..20).contains(&b)))
}

fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => is_public_v4(ip),
        // Only 2000::/3 is public. In it, 2002::/16 and 2001::/23 can carry an IPv4 address or a tunnel.
        IpAddr::V6(ip) => {
            let first = ip.segments()[0];
            let second = ip.segments()[1];
            (0x2000..0x4000).contains(&first) && first != 0x2002 && !(first == 0x2001 && (second < 0x200 || second == 0xdb8))
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Address {
    pub scheme: String,
    pub host: String,
    pub port: u16,
    pub path: String,
    /// The part after "#", which no server gets.
    pub fragment: String,
}

impl Address {
    pub fn parse(url: &str) -> Result<Self> {
        let (scheme, rest) = url.split_once("://").ok_or("Use a full web address")?;
        let scheme = scheme.to_lowercase();
        let usual = match scheme.as_str() {
            "https" => 443,
            "http" => 80,
            _ => return Err("Use an http or https address".into()),
        };
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (place, path) = rest.split_at(end);
        let (path, fragment) = path.split_once('#').unwrap_or((path, ""));
        let (host, port) = match place.rsplit_once(':') {
            Some((host, port)) if !port.ends_with(']') => (host, port.parse().map_err(|_| "This address has a bad port")?),
            _ => (place, usual),
        };
        let good = |c: char| c.is_ascii_alphanumeric() || ".-".contains(c);
        if host.is_empty() || !host.chars().all(good) || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err("Use a web address with a plain host name".into());
        }
        let path = if path.starts_with('/') { path.into() } else { format!("/{path}") };
        Ok(Self { scheme, host: host.to_lowercase(), port, path, fragment: fragment.into() })
    }

    fn url(&self) -> String {
        format!("{}://{}:{}{}", self.scheme, self.host, self.port, self.path)
    }

    /// True for this computer, by its usual names.
    pub fn is_local(&self) -> bool {
        ["localhost", "127.0.0.1"].contains(&self.host.as_str())
    }

    /// The scheme, the host, and the port, as in "https://example.com".
    pub fn origin(&self) -> String {
        let usual = if self.scheme == "https" { 443 } else { 80 };
        let port = if self.port == usual { String::new() } else { format!(":{}", self.port) };
        format!("{}://{}{port}", self.scheme, self.host)
    }

    /// The address that a redirect from this page goes to.
    fn follow(&self, location: &str) -> Result<Self> {
        if location.contains("://") {
            return Self::parse(location);
        }
        if let Some(rest) = location.strip_prefix("//") {
            return Self::parse(&format!("{}://{rest}", self.scheme));
        }
        let base = format!("{}://{}:{}", self.scheme, self.host, self.port);
        if location.starts_with('/') {
            return Self::parse(&(base + location));
        }
        let folder = self.path.split('?').next().unwrap_or("/").rsplit_once('/').map_or("", |(folder, _)| folder);
        Self::parse(&format!("{base}{folder}/{location}"))
    }

    /// The address of the server. Each answer must be public, so a name cannot hide a private one behind a public one.
    pub fn server(&self) -> Result<SocketAddr> {
        let all: Vec<SocketAddr> =
            (self.host.as_str(), self.port).to_socket_addrs().map_err(|_| format!("{} was not found", self.host))?.collect();
        if all.iter().any(|address| !is_public(address.ip())) {
            return Err("Crewdy does not open addresses on this computer or a private network here".into());
        }
        Ok(*all.first().ok_or("This site has no address")?)
    }
}

/// Checks a page address before a tracker saves it.
pub fn check(url: &str) -> Result<()> {
    Address::parse(url).map(drop)
}

/// Everything from a stream, and an error when it is longer than `limit`.
fn read(mut stream: impl Read, limit: u64) -> Result<Vec<u8>> {
    let mut all = Vec::new();
    stream.by_ref().take(limit + 1).read_to_end(&mut all)?;
    if all.len() as u64 > limit { Err("This page is too large".into()) } else { Ok(all) }
}

/// One request. Returns the status, the redirect target, and the body.
fn get(address: &Address) -> Result<(u16, String, String)> {
    let server = address.server()?;
    let ip = if server.is_ipv6() { format!("[{}]", server.ip()) } else { server.ip().to_string() };
    let mut curl = platform::command("curl")
        // -q ignores the person's own curl settings, which could add a proxy or a sign-in.
        .args(["-q", "--silent", "--show-error", "--compressed", "--globoff", "--noproxy", "*", "--proto", "=http,https"])
        .args(["--max-time", SECONDS, "--max-filesize", BYTES, "--user-agent", "Mozilla/5.0 (compatible; Crewdy)"])
        .args(["--resolve", &format!("{}:{}:{ip}", address.host, address.port)])
        .args(["--write-out", "\n%{http_code} %{redirect_url}", "--url", &address.url()])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("Crewdy could not start curl: {error}"))?;
    // --max-filesize counts the packed bytes, and a small file can unpack to a very large one.
    let body = read(curl.stdout.take().expect("stdout is a pipe"), UNPACKED);
    if body.is_err() {
        curl.kill()?;
    }
    let output = curl.wait_with_output()?;
    let body = body?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string().into());
    }
    let text = String::from_utf8_lossy(&body);
    let (body, end) = text.rsplit_once('\n').ok_or("The page gave no answer")?;
    let (status, location) = end.split_once(' ').unwrap_or((end, ""));
    Ok((status.parse()?, location.into(), body.into()))
}

/// The words of a page, with no tags, scripts, or styles.
fn words(html: &str) -> String {
    let (mut text, mut rest) = (String::new(), html);
    while let Some(start) = rest.find('<') {
        text.push_str(&rest[..start]);
        text.push(' ');
        let tag = &rest[start..];
        let name = tag.get(1..7).unwrap_or_default().to_ascii_lowercase();
        let end = if name.starts_with("script") {
            tag.find("</script").or_else(|| tag.find("</SCRIPT")).map(|at| at + 8)
        } else if name.starts_with("style") {
            tag.find("</style").or_else(|| tag.find("</STYLE")).map(|at| at + 7)
        } else if tag.starts_with("<!--") {
            tag.find("-->").map(|at| at + 2)
        } else {
            tag.find('>')
        };
        let Some(end) = end else {
            rest = "";
            break;
        };
        rest = tag[end..].trim_start_matches('>');
    }
    text.push_str(rest);
    let text = text.replace("&nbsp;", " ").replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&#39;", "'");
    text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(TEXT_LIMIT).collect()
}

/// The text of a public page.
pub fn page(url: &str) -> Result<String> {
    let mut address = Address::parse(url)?;
    for _ in 0..=REDIRECTS {
        let (status, location, body) = get(&address)?;
        match status {
            200..=299 => return Ok(words(&body)),
            300..=399 if !location.is_empty() => address = address.follow(&location)?,
            _ => return Err(format!("The page answered with error {status}").into()),
        }
    }
    Err("This page redirects too many times".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_addresses_are_refused() {
        for ip in [
            "127.0.0.1", "10.1.2.3", "192.168.0.1", "172.16.0.1", "169.254.169.254", "0.0.0.0", "100.64.0.1", "224.0.0.1",
            "255.255.255.255", "::1", "::", "fe80::1", "fc00::1", "::ffff:127.0.0.1", "64:ff9b::7f00:1", "2002:7f00:1::",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["1.1.1.1", "93.184.216.34", "2606:4700:4700::1111"] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
        for url in ["http://127.0.0.1:8080/x", "http://localhost/", "http://0x7f.1/", "http://2130706433/"] {
            assert!(Address::parse(url).and_then(|address| address.server()).is_err(), "{url}");
        }
    }

    #[test]
    fn a_body_that_is_too_long_stops() {
        assert_eq!(read(&b"abc"[..], 3).unwrap(), b"abc");
        assert!(read(std::io::repeat(b'a'), 1000).is_err());
    }

    #[test]
    fn an_address_reads_and_follows_a_redirect() {
        let page = Address::parse("https://Example.com/a/b?c=1#d").unwrap();
        assert_eq!(page.url(), "https://example.com:443/a/b?c=1");
        assert_eq!(page.follow("/x").unwrap().url(), "https://example.com:443/x");
        assert_eq!(page.follow("y").unwrap().url(), "https://example.com:443/a/y");
        assert!(page.follow("http://127.0.0.1/").unwrap().server().is_err());
        for url in ["file:///etc/passwd", "https://a@b.com/", "https://[::1]/", "https://", "https://a b.com", "example.com"] {
            assert!(Address::parse(url).is_err(), "{url}");
        }
    }

    #[test]
    fn a_page_reads_as_its_words() {
        let html = "<html><style>p{}</style><script>if (a<b) x()</script><p>Price:&nbsp;<b>$299</b></p><!-- no --><br>Now";
        assert_eq!(words(html), "Price: $299 Now");
        assert_eq!(words("a < b"), "a");
    }
}
