//! The browser's only way to anything that is not this computer: a proxy of Nier's, which refuses and keeps the names.
use crate::util::text::clip_chars;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const HEAD_MAX: usize = 8192;
const NAME_MAX: usize = 200;
const NAMED_MAX: usize = 50;
const WAIT: Duration = Duration::from_secs(5);
const ANSWER: &str = "HTTP/1.1 403 Forbidden\r\nContent-Type: text/plain\r\nContent-Length: 49\r\nConnection: close\r\n\r\nRefused: only this computer can be reached here.\n";

#[derive(Default)]
struct Names {
    kept: Vec<String>,
    more: bool,
}

/// What the browser asked outside this computer, each address once.
#[derive(Clone, Default)]
pub struct Refused(Arc<Mutex<Names>>);

impl Refused {
    fn add(&self, name: String) {
        let Ok(mut names) = self.0.lock() else { return };
        if names.kept.contains(&name) {
            return;
        }
        if names.kept.len() < NAMED_MAX {
            names.kept.push(name);
        } else {
            names.more = true;
        }
    }

    /// The addresses, and whether there were more than are kept.
    pub fn names(&self) -> (Vec<String>, bool) {
        self.0.lock().map(|names| (names.kept.clone(), names.more)).unwrap_or_default()
    }
}

pub struct Guard {
    pub port: u16,
    pub refused: Refused,
    serve: tokio::task::JoinHandle<()>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.serve.abort();
    }
}

/// `host:port` of a tunnel, the origin of anything else.
fn name_of(head: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(head);
    let mut words = text.lines().next()?.split_whitespace();
    let (method, target) = (words.next()?, words.next()?);
    let origin = || reqwest::Url::parse(target).ok().map(|url| url.origin().ascii_serialization());
    let name = if method == "CONNECT" { None } else { origin() };
    Some(clip_chars(&name.unwrap_or_else(|| target.to_string()), NAME_MAX))
}

async fn refuse(mut stream: TcpStream, refused: Refused) {
    let mut head = Vec::new();
    let read = async {
        let mut part = [0u8; 1024];
        while head.len() < HEAD_MAX && !head.windows(4).any(|w| w == b"\r\n\r\n") {
            match stream.read(&mut part).await {
                Ok(0) | Err(_) => break,
                Ok(n) => head.extend_from_slice(&part[..n]),
            }
        }
    };
    let _ = tokio::time::timeout(WAIT, read).await;
    let Some(name) = name_of(&head) else { return };
    refused.add(name);
    if stream.write_all(ANSWER.as_bytes()).await.is_ok() {
        let _ = stream.shutdown().await;
    }
}

impl Guard {
    pub fn start() -> std::io::Result<Self> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        let listener = TcpListener::from_std(listener)?;
        let port = listener.local_addr()?.port();
        let refused = Refused::default();
        let kept = refused.clone();
        let serve = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(refuse(stream, kept.clone()));
            }
        });
        Ok(Self { port, refused, serve })
    }

    /// `<-loopback>` drops Chromium's own exceptions to the proxy (link-local among them); WebRTC does not use it and has its own switch.
    pub fn flags(&self) -> String {
        format!(
            "--proxy-server=http://127.0.0.1:{} --proxy-bypass-list='<-loopback>;localhost;*.localhost;127.0.0.1;[::1]' --host-resolver-rules='MAP * ~NOTFOUND, EXCLUDE localhost, EXCLUDE *.localhost, EXCLUDE 127.0.0.1, EXCLUDE ::1' --force-webrtc-ip-handling-policy=disable_non_proxied_udp",
            self.port
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tunnel_is_named_by_its_host_and_port_and_a_request_by_its_origin() {
        assert_eq!(name_of(b"CONNECT outside.example:443 HTTP/1.1\r\n\r\n").unwrap(), "outside.example:443");
        assert_eq!(name_of(b"GET http://203.0.113.5:8080/a?b=c HTTP/1.1\r\n\r\n").unwrap(), "http://203.0.113.5:8080");
        assert_eq!(name_of(b""), None);
        assert!(ANSWER.ends_with("here.\n") && ANSWER.split("\r\n\r\n").nth(1).unwrap().len() == 49);
    }
}
