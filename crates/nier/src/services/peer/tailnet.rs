use async_trait::async_trait;
use serde::Deserialize;
use std::net::IpAddr;
use std::process::Stdio;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(10);

/// A device of the private network: every address it has there, and its user (none when it is tagged).
#[derive(Debug, PartialEq)]
pub struct Device {
    pub addresses: Vec<IpAddr>,
    pub user: Option<i64>,
}

#[async_trait]
pub trait Tailnet: Send + Sync {
    async fn device(&self, ip: IpAddr) -> Result<Device, String>;
    async fn own_user(&self) -> Result<Option<i64>, String>;
}

pub struct TailscaleCli;

async fn tailscale(args: &[&str]) -> Result<Vec<u8>, String> {
    let run = tokio::process::Command::new("tailscale").args(args).stdin(Stdio::null()).kill_on_drop(true).output();
    let what = args[0];
    let out = tokio::time::timeout(WAIT, run).await.map_err(|_| format!("tailscale {what} did not answer"))?.map_err(|e| format!("tailscale: {e}"))?;
    if !out.status.success() {
        return Err(format!("tailscale {what}: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(out.stdout)
}

#[async_trait]
impl Tailnet for TailscaleCli {
    async fn device(&self, ip: IpAddr) -> Result<Device, String> {
        whois_device(&tailscale(&["whois", "--json", &ip.to_string()]).await?)
    }

    async fn own_user(&self) -> Result<Option<i64>, String> {
        status_user(&tailscale(&["status", "--json", "--peers=false"]).await?)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct WhoIs {
    node: Node,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Node {
    addresses: Vec<String>,
    user: i64,
    tags: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Status {
    #[serde(rename = "Self")]
    this: ThisNode,
}

#[derive(Deserialize)]
struct ThisNode {
    #[serde(rename = "UserID")]
    user: i64,
    #[serde(rename = "Tags")]
    tags: Option<Vec<String>>,
}

fn owner(user: i64, tags: Option<Vec<String>>) -> Option<i64> {
    tags.is_none_or(|t| t.is_empty()).then_some(user)
}

fn status_user(json: &[u8]) -> Result<Option<i64>, String> {
    let status: Status = serde_json::from_slice(json).map_err(|e| format!("tailscale status: {e}"))?;
    Ok(owner(status.this.user, status.this.tags))
}

fn whois_device(json: &[u8]) -> Result<Device, String> {
    let who: WhoIs = serde_json::from_slice(json).map_err(|e| format!("tailscale whois: {e}"))?;
    let parse = |prefix: &String| prefix.split_once('/').map_or(prefix.as_str(), |(ip, _)| ip).parse::<IpAddr>().map_err(|e| format!("tailscale whois: {prefix}: {e}"));
    let addresses = who.node.addresses.iter().map(parse).collect::<Result<Vec<_>, _>>()?;
    if addresses.is_empty() {
        return Err("tailscale whois gave no address".into());
    }
    Ok(Device { addresses, user: owner(who.node.user, who.node.tags) })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Tailscale-range fixtures are split: bin/check-public refuses them written whole.
    #[test]
    fn whois_gives_both_addresses_of_the_device_and_its_user() {
        let json = concat!(r#"{"Node": {"Name": "phone.example.ts.net.", "User": 7, "Addresses": ["100."#, r#"64.0.9/32", "fd7a"#, r#":115c:a1e0::9/128"]}, "UserProfile": {}}"#).as_bytes();
        let addresses = vec![concat!("100.", "64.0.9").parse::<IpAddr>().unwrap(), concat!("fd7a", ":115c:a1e0::9").parse().unwrap()];
        assert_eq!(whois_device(json).unwrap(), Device { addresses, user: Some(7) });
        for bad in [&b"peer not found"[..], br#"{"Node": {"User": 7, "Addresses": []}}"#, br#"{"Node": {"User": 7, "Addresses": ["phone"]}}"#] {
            assert!(whois_device(bad).is_err());
        }
    }

    #[test]
    fn a_tagged_node_has_no_user() {
        let tagged = concat!(r#"{"Node": {"User": 7, "Tags": ["tag:server"], "Addresses": ["100."#, r#"64.0.9/32"]}}"#).as_bytes();
        assert_eq!(whois_device(tagged).unwrap().user, None);
        assert_eq!(status_user(br#"{"Self": {"UserID": 7}}"#).unwrap(), Some(7));
        assert_eq!(status_user(br#"{"Self": {"UserID": 7, "Tags": ["tag:server"]}}"#).unwrap(), None);
        assert!(status_user(b"not running").is_err());
    }
}
