use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

/// Only `http://127.0.0.1:<port>/path`. Success is a response with status < 400 within 2 s.
pub fn check(url: &str) -> bool {
    probe(url).unwrap_or(false)
}

fn probe(url: &str) -> Option<bool> {
    let rest = url.strip_prefix("http://127.0.0.1:")?;
    let (port, path) = rest.split_once('/').unwrap_or((rest, ""));
    let addr = SocketAddr::from(([127, 0, 0, 1], port.parse().ok()?));
    let t = Duration::from_secs(2);
    let mut s = TcpStream::connect_timeout(&addr, t).ok()?;
    s.set_read_timeout(Some(t)).ok()?;
    s.set_write_timeout(Some(t)).ok()?;
    write!(s, "GET /{path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").ok()?;
    let mut buf = [0u8; 16];
    s.read_exact(&mut buf[..12]).ok()?;
    let code: u16 = std::str::from_utf8(&buf[9..12]).ok()?.parse().ok()?;
    Some(code < 400)
}
