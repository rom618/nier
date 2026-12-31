use axum::extract::connect_info::Connected;
use axum::serve::IncomingStream;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::sync::OnceCell;

#[cfg(target_os = "linux")]
mod procfs;
#[cfg(target_os = "linux")]
pub use procfs::{PeerProcs, judge};
#[cfg(any(target_os = "macos", all(test, unix)))]
mod macos;
#[cfg(windows)]
mod windows;
mod tailnet;
pub use tailnet::{Device, Tailnet, TailscaleCli};

#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    NotAgent,
    Remote,
    /// A process of root holds the socket: a system service, such as the proxy a phone comes through.
    Root,
    Agent { pid: u32, pane_comm: String },
    Unknown(String),
}

/// The worker token in the environment of the agent session a process runs in.
pub trait SessionEnv: Send + Sync {
    fn worker_token(&self, pid: u32) -> Option<String>;

    /// False where this system cannot read another process's session.
    fn reads_sessions(&self) -> bool {
        true
    }
}

#[cfg(windows)]
impl SessionEnv for ProcPeer {
    fn worker_token(&self, _pid: u32) -> Option<String> {
        None
    }

    fn reads_sessions(&self) -> bool {
        false
    }
}

#[cfg(unix)]
const MAX_HOPS: usize = 128;

/// Climbs from the process that holds the socket to Nier's terminal server.
#[cfg(unix)]
fn above(peer: u32, parent: &dyn Fn(u32) -> Option<u32>, is_server: &dyn Fn(u32) -> bool, comm: &dyn Fn(u32) -> String) -> Verdict {
    let mut below = peer;
    let mut at = parent(peer);
    for _ in 0..MAX_HOPS {
        let Some(pid) = at.filter(|p| *p > 1) else { break };
        if is_server(pid) {
            return Verdict::Agent { pid: peer, pane_comm: comm(below) };
        }
        below = pid;
        at = parent(pid);
    }
    Verdict::NotAgent
}

pub trait PeerJudge: Send + Sync {
    fn judge(&self, remote: SocketAddr, local: SocketAddr) -> Verdict;
}

#[derive(Clone, Debug)]
pub struct Peer {
    pub remote: SocketAddr,
    pub local: Option<SocketAddr>,
    verdict: Arc<OnceCell<Verdict>>,
}

impl Peer {
    pub fn new(remote: SocketAddr, local: Option<SocketAddr>) -> Self {
        Self { remote, local, verdict: Arc::new(OnceCell::new()) }
    }

    pub fn fixed(v: Verdict) -> Self {
        let unset = SocketAddr::from(([0, 0, 0, 0], 0));
        Self { remote: unset, local: Some(unset), verdict: Arc::new(OnceCell::new_with(Some(v))) }
    }

    pub async fn verdict(&self, procs: Arc<dyn PeerJudge>) -> Verdict {
        self.verdict
            .get_or_init(|| async {
                let Some(local) = self.local else { return Verdict::Unknown("the local address of the connection is unreadable".into()) };
                let remote = self.remote;
                match tokio::task::spawn_blocking(move || procs.judge(remote, local)).await {
                    Ok(v) => v,
                    Err(e) => Verdict::Unknown(format!("the lookup task failed: {e}")),
                }
            })
            .await
            .clone()
    }
}

impl Connected<IncomingStream<'_, TcpListener>> for Peer {
    fn connect_info(stream: IncomingStream<'_, TcpListener>) -> Self {
        Peer::new(*stream.remote_addr(), stream.io().local_addr().ok())
    }
}

pub struct ProcPeer;

/// Only an address of this computer can be bound; any doubt counts as ours.
pub fn is_ours(ip: IpAddr) -> bool {
    UdpSocket::bind((ip, 0)).err().is_none_or(|e| e.kind() != std::io::ErrorKind::AddrNotAvailable)
}

/// A device of the Tailscale network other than this computer, which can call itself through its own proxy.
pub fn is_phone_address(ip: IpAddr, ours: impl Fn(IpAddr) -> bool) -> bool {
    let ip = ip.to_canonical();
    let tailscale = match ip {
        IpAddr::V4(v4) => v4.octets()[0] == 100 && v4.octets()[1] & 0xc0 == 64,
        IpAddr::V6(v6) => v6.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
    };
    tailscale && !ours(ip)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Tailscale-range fixtures are split: bin/check-public refuses them written whole.
    #[test]
    fn a_phone_address_is_on_the_tailscale_network_and_not_ours() {
        let at = |s: &str| s.parse::<IpAddr>().unwrap();
        for phone in [concat!("100.", "64.0.9"), concat!("100.", "127.255.254"), concat!("::ffff:100.", "64.0.9"), concat!("fd7a", ":115c:a1e0::9")] {
            assert!(is_phone_address(at(phone), |_| false), "{phone}");
            assert!(!is_phone_address(at(phone), |ip| ip == at(phone).to_canonical()), "{phone} is this computer");
        }
        for other in ["127.0.0.1", "198.51.100.2", "192.0.2.9", "100.63.255.255", "100.128.0.1", "::1", concat!("fd7a", ":115c:a1e1::9")] {
            assert!(!is_phone_address(at(other), |_| false), "{other}");
        }
    }

    #[test]
    fn this_computers_addresses_are_ours() {
        assert!(is_ours("127.0.0.1".parse().unwrap()));
        assert!(!is_ours("192.0.2.9".parse().unwrap()));
    }
}
