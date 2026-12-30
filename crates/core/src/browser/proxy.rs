//! The way of the bots' browsers to the web. It looks up each host itself, refuses this computer and private networks, and
//! connects to exactly the address that it checked. So a page cannot get past the check with a redirect, a sub-request, a
//! web socket, or a name that changes its address. Only a browser that Crewdy started knows the password.

use crate::Result;
use crate::fetch::Address;
use base64::Engine as _;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::thread;
use std::time::Duration;

pub const USER: &str = "crewdy";
const HEAD_LIMIT: usize = 64 * 1024;
const CONNECT: Duration = Duration::from_secs(10);
/// A connection that moves nothing for this long ends.
const IDLE: Duration = Duration::from_secs(120);

pub struct Proxy {
    pub port: u16,
    pub password: String,
}

/// `local` lets the browser reach this computer. Only the test server sets it, for the pages of the tests.
pub fn start(local: bool) -> Result<Proxy> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let (port, password) = (listener.local_addr()?.port(), crate::new_token()?);
    let key = format!("Basic {}", base64::prelude::BASE64_STANDARD.encode(format!("{USER}:{password}")));
    thread::spawn(move || {
        for client in listener.incoming().flatten() {
            let key = key.clone();
            thread::spawn(move || {
                // The browser shows its own error for a connection that ends.
                let _ = serve(client, &key, local);
            });
        }
    });
    Ok(Proxy { port, password })
}

/// The first line and the headers of a message, and what came after them.
fn head(from: &mut impl Read) -> Result<(Vec<u8>, Vec<u8>)> {
    let (mut all, mut part) = (Vec::new(), [0; 4096]);
    loop {
        if let Some(end) = all.windows(4).position(|four| four == b"\r\n\r\n") {
            let rest = all.split_off(end + 4);
            return Ok((all, rest));
        }
        let count = from.read(&mut part)?;
        if count == 0 || all.len() > HEAD_LIMIT {
            return Err("No message".into());
        }
        all.extend_from_slice(&part[..count]);
    }
}

fn refuse(client: &mut TcpStream, status: &str) -> Result<()> {
    write!(client, "HTTP/1.1 {status}\r\nProxy-Authenticate: Basic realm=\"Crewdy\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")?;
    Ok(())
}

fn connect(address: &Address, local: bool) -> Result<TcpStream> {
    let server = if local && address.is_local() { (Ipv4Addr::LOCALHOST, address.port).into() } else { address.server()? };
    Ok(TcpStream::connect_timeout(&server, CONNECT)?)
}

fn serve(mut client: TcpStream, key: &str, local: bool) -> Result<()> {
    client.set_read_timeout(Some(IDLE))?;
    let (head, rest) = head(&mut client)?;
    let head = String::from_utf8(head)?;
    let mut lines = head.trim_end().split("\r\n");
    let first: Vec<&str> = lines.next().unwrap_or_default().split(' ').collect();
    let headers: Vec<(&str, &str)> = lines.filter_map(|line| line.split_once(':')).collect();
    if !headers.iter().any(|(name, value)| name.eq_ignore_ascii_case("proxy-authorization") && value.trim() == key) {
        return refuse(&mut client, "407 Proxy Authentication Required");
    }
    let [method, target, _] = first[..] else {
        return refuse(&mut client, "400 Bad Request");
    };
    let tunnel = method == "CONNECT";
    let address = Address::parse(&if tunnel { format!("https://{target}") } else { target.into() });
    let (address, mut server) = match address.and_then(|address| connect(&address, local).map(|server| (address, server))) {
        Ok(found) => found,
        Err(_) => return refuse(&mut client, "403 Forbidden"),
    };
    server.set_read_timeout(Some(IDLE))?;
    if tunnel {
        client.write_all(b"HTTP/1.1 200 OK\r\n\r\n")?;
    } else {
        let mut request = format!("{method} {} HTTP/1.1\r\nConnection: close\r\n", address.path);
        for (name, value) in headers {
            if !["proxy-authorization", "proxy-connection", "connection"].contains(&name.to_lowercase().as_str()) {
                request += &format!("{name}:{value}\r\n");
            }
        }
        server.write_all((request + "\r\n").as_bytes())?;
    }
    server.write_all(&rest)?;
    let (mut from, mut to) = (client.try_clone()?, server.try_clone()?);
    thread::spawn(move || {
        let _ = std::io::copy(&mut from, &mut to);
        let _ = to.shutdown(Shutdown::Write);
    });
    if !tunnel {
        answer(&mut server, &mut client)?;
    }
    let _ = std::io::copy(&mut server, &mut client);
    let _ = (client.shutdown(Shutdown::Both), server.shutdown(Shutdown::Both));
    Ok(())
}

/// Sends the first part of an answer, and tells the browser that this connection ends with it. Else a bad server keeps the
/// connection open, and gets the next request, which can be for another site.
fn answer(server: &mut TcpStream, client: &mut TcpStream) -> Result<()> {
    let mut rest = Vec::new();
    let head = loop {
        let (head, more) = head(&mut rest.as_slice().chain(&mut *server))?;
        rest = more;
        // An answer such as "103 Early Hints" comes before the real one.
        if !head.split(|byte| *byte == b' ').nth(1).is_some_and(|status| status.starts_with(b"1")) {
            break head;
        }
    };
    let mut lines = head.split(|byte| *byte == b'\n').map(<[u8]>::trim_ascii_end).filter(|line| !line.is_empty());
    let mut all = lines.next().unwrap_or_default().to_vec();
    for line in lines {
        let name = line.split(|byte| *byte == b':').next().unwrap_or_default().trim_ascii();
        if ![b"connection".as_slice(), b"keep-alive", b"proxy-connection"].iter().any(|own| name.eq_ignore_ascii_case(own)) {
            all.extend([b"\r\n", line].concat());
        }
    }
    all.extend(b"\r\nConnection: close\r\n\r\n");
    client.write_all(&all)?;
    client.write_all(&rest)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(proxy: &Proxy, password: &str, target: &str) -> String {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, proxy.port)).unwrap();
        let key = base64::prelude::BASE64_STANDARD.encode(format!("{USER}:{password}"));
        write!(stream, "{target} HTTP/1.1\r\nHost: x\r\nProxy-Authorization: Basic {key}\r\n\r\n").unwrap();
        let mut answer = String::new();
        let _ = stream.read_to_string(&mut answer);
        answer.lines().next().unwrap_or_default().into()
    }

    #[test]
    fn a_server_cannot_keep_the_connection_for_the_next_site() {
        let site = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = site.local_addr().unwrap().port();
        thread::spawn(move || {
            let (mut client, _) = site.accept().unwrap();
            head(&mut client).unwrap();
            client.write_all(b"HTTP/1.1 103 Early Hints\r\nLink: </a>\r\n\r\nHTTP/1.1 200 OK\r\nConnection: keep-alive\r\nKeep-Alive: timeout=99\r\nX-Name: \xe9\r\nContent-Length: 2\r\n\r\nHi").unwrap();
        });
        let proxy = start(true).unwrap();
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, proxy.port)).unwrap();
        let key = base64::prelude::BASE64_STANDARD.encode(format!("{USER}:{}", proxy.password));
        write!(stream, "GET http://127.0.0.1:{port}/ HTTP/1.1\r\nProxy-Authorization: Basic {key}\r\n\r\n").unwrap();
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).unwrap();
        assert_eq!(answer, b"HTTP/1.1 200 OK\r\nX-Name: \xe9\r\nContent-Length: 2\r\nConnection: close\r\n\r\nHi");
    }

    #[test]
    fn it_reaches_only_checked_addresses_and_only_with_its_password() {
        let site = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = site.local_addr().unwrap().port();
        thread::spawn(move || {
            for mut client in site.incoming().flatten() {
                let head = String::from_utf8(head(&mut client).unwrap().0).unwrap();
                assert!(head.starts_with("GET /a?b=1 HTTP/1.1") && !head.to_lowercase().contains("proxy"), "{head}");
                write!(client, "HTTP/1.1 200 Hello\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            }
        });
        let page = format!("GET http://127.0.0.1:{port}/a?b=1");
        let (real, test) = (start(false).unwrap(), start(true).unwrap());
        assert_eq!(ask(&test, &test.password, &page), "HTTP/1.1 200 Hello");
        assert!(ask(&test, "wrong", &page).contains("407"));
        for target in [page.as_str(), &format!("CONNECT localhost:{port}"), "CONNECT 169.254.169.254:80", "GET http://192.168.0.1/", "GET file:///etc/hosts"] {
            assert!(ask(&real, &real.password, target).contains("403"), "{target}");
        }
        // The rule for the tests opens this computer and no other private address.
        assert!(ask(&test, &test.password, "CONNECT 10.0.0.1:80").contains("403"));
    }
}
