//! LAN discovery: Managers with LAN on announce `_basalt-manager._tcp` over mDNS. This lists what answers in a
//! short browse; pairing still takes the code the box shows, which proves the certificate. Mirrors
//! `app/src/main/discover.ts`.

use std::collections::HashMap;
use std::net::IpAddr;

use mdns_sd::{ServiceDaemon, ServiceEvent};

use crate::model::FoundManager;

const SERVICE: &str = "_basalt-manager._tcp.local.";
const BROWSE_MS: u64 = 2500;

/// A private address (RFC 1918 or IPv6 unique local); discovery never offers anything else.
pub fn private_address(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            a == 10 || (a == 172 && (16..=31).contains(&b)) || (a == 192 && b == 168)
        }
        IpAddr::V6(v6) => {
            let seg = v6.segments()[0];
            (0xfc00..=0xfdff).contains(&seg)
        }
    }
}

/// One announcement's addresses as a pairing target: its first private IPv4, else its first private IPv6.
pub fn pick_host(addrs: &[IpAddr]) -> Option<String> {
    let privates: Vec<&IpAddr> = addrs.iter().filter(|a| private_address(a)).collect();
    let v4 = privates.iter().find(|a| matches!(a, IpAddr::V4(_)));
    let first = v4.or(privates.first())?;
    Some(match first {
        IpAddr::V4(v4) => format!("{v4}"),
        IpAddr::V6(v6) => format!("{v6}"),
    })
}

/// The display name from a service fullname: everything before `._basalt-manager`.
fn service_name(fullname: &str) -> String {
    fullname.split("._basalt-manager").next().unwrap_or(fullname).to_string()
}

/// Browse the network for `ms` and answer each Manager once, by fingerprint. Blocking; call off the UI thread.
pub fn discover(ms: u64) -> Vec<FoundManager> {
    if let Ok(found) = std::env::var("BASALT_E2E_FOUND") {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&found) {
            return v
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|m| {
                            Some(FoundManager {
                                name: m["name"].as_str()?.to_string(),
                                host: m["host"].as_str()?.to_string(),
                                port: m["port"].as_u64()? as u16,
                                fingerprint: m["fingerprint"].as_str()?.to_string(),
                                version: m["version"].as_str().unwrap_or_default().to_string(),
                                gpus: m["gpus"]
                                    .as_array()
                                    .map(|g| g.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
                                    .unwrap_or_default(),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
        }
    }
    let daemon = match ServiceDaemon::new() {
        Ok(d) => d,
        Err(_) => return Vec::new(),
    };
    let receiver = match daemon.browse(SERVICE) {
        Ok(r) => r,
        Err(_) => return Vec::new(),
    };
    let mut found: HashMap<String, FoundManager> = HashMap::new();
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(ms);
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            break;
        }
        match receiver.recv_timeout(left) {
            Ok(ServiceEvent::ServiceResolved(resolved)) => {
                let Some(fp) = resolved.get_property_val_str("fp").map(|s| s.to_string()) else { continue };
                let addrs: Vec<IpAddr> = resolved.get_addresses().iter().map(|a| a.to_ip_addr()).collect();
                let Some(host) = pick_host(&addrs) else { continue };
                let gpus = resolved
                    .get_property_val_str("gpus")
                    .map(|g| g.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
                    .unwrap_or_default();
                found.insert(
                    fp.clone(),
                    FoundManager {
                        name: service_name(resolved.get_fullname()),
                        host,
                        port: resolved.get_port(),
                        fingerprint: fp,
                        version: resolved.get_property_val_str("v").unwrap_or_default().to_string(),
                        gpus,
                    },
                );
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    let _ = daemon.shutdown();
    let mut out: Vec<FoundManager> = found.into_values().collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Browse for the usual short while.
pub fn discover_default() -> Vec<FoundManager> {
    discover(BROWSE_MS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    #[test]
    fn private_addresses_only() {
        assert!(private_address(&"192.168.1.5".parse::<Ipv4Addr>().unwrap().into()));
        assert!(private_address(&"10.0.0.2".parse::<Ipv4Addr>().unwrap().into()));
        assert!(!private_address(&"8.8.8.8".parse::<Ipv4Addr>().unwrap().into()));
        assert!(private_address(&"fd00::1".parse::<Ipv6Addr>().unwrap().into()));
        assert!(!private_address(&"2001:db8::1".parse::<Ipv6Addr>().unwrap().into()));
    }

    #[test]
    fn picks_first_private_v4() {
        let addrs = vec![
            "8.8.8.8".parse::<IpAddr>().unwrap(),
            "fd00::1".parse::<IpAddr>().unwrap(),
            "192.168.0.9".parse::<IpAddr>().unwrap(),
        ];
        assert_eq!(pick_host(&addrs).as_deref(), Some("192.168.0.9"));
    }
}
