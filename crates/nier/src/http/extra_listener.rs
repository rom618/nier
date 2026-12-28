use axum::Router;
use std::time::Duration;

pub const RETRY: Duration = Duration::from_secs(60);

/// `addrs` is one address or several separated by commas, each bound and retried on its own.
pub fn spawn(addrs: String, router: Router) -> tokio::task::JoinHandle<()> {
    let all: Vec<_> = addrs.split(',').map(str::trim).filter(|a| !a.is_empty()).map(|a| serve(a.to_string(), router.clone())).collect();
    tokio::spawn(async move {
        futures_util::future::join_all(all).await;
    })
}

async fn serve(addr: String, router: Router) {
    loop {
        match tokio::net::TcpListener::bind(&addr).await {
            Ok(listener) => {
                tracing::info!(addr = %addr, "nier listening on the extra address");
                if let Err(e) = axum::serve(listener, router.clone().into_make_service_with_connect_info::<crate::services::peer::Peer>()).await {
                    tracing::warn!(addr = %addr, error = %e, "extra listener stopped");
                }
            }
            Err(e) => tracing::warn!(addr = %addr, error = %e, "extra listener could not bind, retrying"),
        }
        tokio::time::sleep(RETRY).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_busy_address_does_not_stop_the_caller_and_the_free_one_serves() {
        let taken = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let busy = taken.local_addr().unwrap().to_string();
        let handle = spawn(busy, Router::new());
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!handle.is_finished());
        handle.abort();

        let probe = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let free = probe.local_addr().unwrap().to_string();
        drop(probe);
        let handle = spawn(free.clone(), Router::new().route("/ping", axum::routing::get(|| async { "pong" })));
        let mut body = None;
        for _ in 0..50 {
            if let Ok(mut s) = tokio::net::TcpStream::connect(&free).await {
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                s.write_all(b"GET /ping HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\r\n").await.unwrap();
                let mut out = String::new();
                s.read_to_string(&mut out).await.unwrap();
                body = Some(out);
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        handle.abort();
        assert!(body.unwrap().ends_with("pong"));
    }
}
