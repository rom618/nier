use super::{PeerJudge, ProcPeer, Verdict};
use std::net::SocketAddr;

impl PeerJudge for ProcPeer {
    fn judge(&self, _remote: SocketAddr, _local: SocketAddr) -> Verdict {
        Verdict::Unknown("not built yet on macOS".into())
    }
}
