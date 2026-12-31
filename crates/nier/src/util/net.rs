use std::path::Path;

use crate::util::said::shown;

/// True when the machine has network hardware and none of it has a link. Virtual interfaces (VPN, bridges) stay up without one, so only those backed by a device count; without any (a container) the answer is false.
pub fn offline(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else { return false };
    let states: Vec<String> = entries.flatten().map(|e| e.path()).filter(|p| p.join("device").exists()).map(|p| std::fs::read_to_string(p.join("operstate")).unwrap_or_default().trim().to_string()).collect();
    !states.is_empty() && states.iter().all(|s| matches!(s.as_str(), "down" | "dormant" | "lowerlayerdown" | "notpresent"))
}

pub fn encode_query(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

pub const SECRET_IN_ADDRESS: &str = shown!("Leave any password, token or ?query out of the address: git's own sign-in is used instead");

/// Whether an address carries a password or a token, or a query that may be one; the user of an ssh address alone is neither.
pub fn holds_secret(address: &str) -> bool {
    let Some((scheme, rest)) = address.split_once("://") else { return false };
    if rest.contains('?') {
        return true;
    }
    // git reads the host after any number of slashes; a file address has none to find.
    let rest = if scheme.eq_ignore_ascii_case("file") { rest } else { rest.trim_start_matches('/') };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    match rest[..end].rsplit_once('@') {
        Some((user, _)) => !scheme.eq_ignore_ascii_case("ssh") || user.contains(':'),
        // A password holding a `/` cuts the address early: what stands for the port is then no number.
        None => rest[end..].contains('@') && rest[..end].rsplit_once(':').is_some_and(|(_, port)| !port.ends_with(']') && port.parse::<u16>().is_err()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interface(dir: &Path, name: &str, physical: bool, state: &str) {
        let i = dir.join(name);
        std::fs::create_dir_all(&i).unwrap();
        if physical {
            std::fs::create_dir_all(i.join("device")).unwrap();
        }
        std::fs::write(i.join("operstate"), format!("{state}\n")).unwrap();
    }

    #[test]
    fn a_machine_is_offline_when_no_hardware_interface_has_a_link() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!offline(&dir.path().join("none")));
        interface(dir.path(), "docker0", false, "down");
        assert!(!offline(dir.path()), "no hardware to judge by");
        interface(dir.path(), "wg0", false, "unknown");
        interface(dir.path(), "wlo1", true, "down");
        assert!(offline(dir.path()), "a VPN interface that is still up does not count");
        interface(dir.path(), "usb0", true, "unknown");
        assert!(!offline(dir.path()));
        std::fs::remove_dir_all(dir.path().join("usb0")).unwrap();
        interface(dir.path(), "wlo1", true, "up");
        assert!(!offline(dir.path()));
    }

    #[test]
    fn only_an_ssh_user_alone_may_be_written_in_an_address() {
        for (address, refused) in [
            ("https://me:s3cret@host/r.git", true),
            ("HTTPS://s3cret@host:8080/r.git", true),
            ("http://me:pa/ss@host/r.git", true),
            ("x::https://s3cret@host/r.git", true),
            ("ssh://me:s3cret@host/r.git", true),
            ("http:///me:s3cret@host/r.git", true),
            ("https://host/r.git?private_token=s3cret", true),
            ("file:///srv/rules.git", false),
            ("https://host:8080/group/@scope/r.git", false),
            ("https://[::1]/group/@scope", false),
            ("ssh://git@host/r.git", false),
            ("git@host:group/r.git", false),
            ("/home/sam/rules", false),
        ] {
            assert_eq!(holds_secret(address), refused, "{address}");
        }
    }
}
