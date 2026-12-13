//! LAN discovery: with LAN on, the Manager announces itself over mDNS/DNS-SD on its private addresses, so the app
//! lists it under "On the network". The record carries the certificate fingerprint; pairing still takes the code.
use std::net::IpAddr;

use mdns_sd::{IfKind, ServiceDaemon, ServiceInfo};

pub const SERVICE: &str = "_basalt-manager._tcp.local.";

/// The DNS-SD record: instance `name`, the given addresses only, TXT `fp` (certificate SHA-256) and `v` (version).
pub fn record(name: &str, addrs: &[IpAddr], port: u16, fingerprint: &str) -> Result<ServiceInfo, String> {
    let host = format!("{}.local.", host_label(name));
    let txt = [("fp", fingerprint), ("v", env!("CARGO_PKG_VERSION"))];
    ServiceInfo::new(SERVICE, name, &host, addrs, port, &txt[..]).map_err(|e| e.to_string())
}

/// `name` as one DNS label: letters, digits and hyphens.
fn host_label(name: &str) -> String {
    let label: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .chars()
        .take(63)
        .collect();
    if label.is_empty() {
        "basalt-manager".into()
    } else {
        label
    }
}

/// Announce on `addrs` only (never loopback or public interfaces). Dropping the daemon's last handle does not stop
/// it; the caller keeps it for the life of the process.
pub fn announce(name: &str, addrs: &[IpAddr], port: u16, fingerprint: &str) -> Result<ServiceDaemon, String> {
    let daemon = ServiceDaemon::new().map_err(|e| format!("mDNS: {e}"))?;
    daemon.disable_interface(IfKind::All).map_err(|e| format!("mDNS: {e}"))?;
    for ip in addrs {
        daemon.enable_interface(IfKind::Addr(*ip)).map_err(|e| format!("mDNS: {e}"))?;
    }
    daemon.register(record(name, addrs, port, fingerprint)?).map_err(|e| format!("mDNS: {e}"))?;
    Ok(daemon)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_record_names_the_box_its_key_and_only_the_given_addresses() {
        let ip: IpAddr = "192.168.1.40".parse().unwrap();
        let r = record("GPU box (lab's)", &[ip], 7443, "ab12").unwrap();
        assert_eq!(r.get_fullname(), "GPU box (lab's)._basalt-manager._tcp.local.");
        assert_eq!(r.get_hostname(), "gpu-box--lab-s.local.");
        assert_eq!(r.get_port(), 7443);
        assert_eq!(r.get_property_val_str("fp"), Some("ab12"));
        assert_eq!(r.get_property_val_str("v"), Some(env!("CARGO_PKG_VERSION")));
        assert_eq!(
            r.get_addresses_v4().into_iter().copied().collect::<Vec<_>>(),
            vec!["192.168.1.40".parse::<std::net::Ipv4Addr>().unwrap()]
        );
    }

    #[test]
    fn host_labels_are_dns_safe() {
        assert_eq!(host_label("forge"), "forge");
        assert_eq!(host_label("..."), "basalt-manager");
        assert_eq!(host_label(&"a".repeat(80)).len(), 63);
    }
}
