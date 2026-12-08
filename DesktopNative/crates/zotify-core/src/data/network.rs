//! Whether the server can be tried at all right now: no network, or Tailscale off for a
//! Tailscale address, fail at once instead of waiting for timeouts.

use std::collections::HashMap;
use std::ffi::CStr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::data::error::AppError;

#[derive(Clone, Copy)]
struct NetworkView {
    tailscale: bool,
    other: bool,
}

/// The network doesn't change often; looking it up costs a little, so it's kept briefly.
static CHECKED: Mutex<Option<(Instant, NetworkView)>> = Mutex::new(None);

/// Why the server at [host] can't be reached from this computer right now, or None if it can
/// be tried: no network at all, or Tailscale off for a Tailscale address.
pub fn network_problem(host: &str) -> Option<AppError> {
    let view = network_view();
    if is_tailnet_host(host) && !view.tailscale {
        return Some(AppError::TailscaleOff);
    }
    // Tailscale can stay up with no Wi-Fi or cable under it; requests would only time out.
    if !view.other {
        return Some(AppError::Offline);
    }
    None
}

fn network_view() -> NetworkView {
    let now = Instant::now();
    if let Ok(checked) = CHECKED.lock()
        && let Some((at, view)) = *checked
        && now.duration_since(at) < Duration::from_secs(2)
    {
        return view;
    }
    // Can't tell: let the request try.
    let view = look_up().unwrap_or(NetworkView { tailscale: true, other: true });
    if let Ok(mut checked) = CHECKED.lock() {
        *checked = Some((now, view));
    }
    view
}

/// One interface's addresses, as Java's NetworkInterface lists them.
#[derive(Default)]
struct Interface {
    up: bool,
    loopback: bool,
    v4: Vec<[u8; 4]>,
    /// Addresses that are neither link-local nor loopback (IPv4 or IPv6).
    routable: bool,
}

fn look_up() -> Option<NetworkView> {
    let mut interfaces: HashMap<String, Interface> = HashMap::new();
    for_each_address(|name, flags, address| {
        let entry = interfaces.entry(name.to_string()).or_default();
        // NetworkInterface.isUp: up and running (an unplugged cable's interface isn't).
        let up_and_running = (libc::IFF_UP | libc::IFF_RUNNING) as u32;
        entry.up = flags & up_and_running == up_and_running;
        entry.loopback = flags & (libc::IFF_LOOPBACK as u32) != 0;
        match address {
            Address::V4(bytes) => {
                entry.v4.push(bytes);
                let link_local = bytes[0] == 169 && bytes[1] == 254;
                let loopback = bytes[0] == 127;
                if !link_local && !loopback {
                    entry.routable = true;
                }
            }
            Address::V6(bytes) => {
                let link_local = bytes[0] == 0xfe && (bytes[1] & 0xc0) == 0x80;
                let loopback = bytes[..15].iter().all(|b| *b == 0) && bytes[15] == 1;
                if !link_local && !loopback {
                    entry.routable = true;
                }
            }
        }
    })?;
    let mut tailscale = false;
    let mut other = false;
    for (name, nic) in &interfaces {
        if !nic.up || nic.loopback || is_virtual_bridge(name) {
            continue;
        }
        if nic.v4.iter().any(|a| a[0] == 100 && (64..=127).contains(&a[1])) {
            tailscale = true;
        } else if nic.routable {
            other = true;
        }
    }
    Some(NetworkView { tailscale, other })
}

/// Container and VM bridges are "up" even with no way out, so they don't count as a connection.
fn is_virtual_bridge(name: &str) -> bool {
    ["docker", "br-", "veth", "virbr", "vmnet", "lxc", "podman"].iter().any(|prefix| name.starts_with(prefix))
}

/// Tailscale addresses live in 100.64.0.0/10; MagicDNS names end in .ts.net.
pub fn is_tailnet_host(host: &str) -> bool {
    if host.ends_with(".ts.net") {
        return true;
    }
    let parts: Vec<i64> = host.split('.').filter_map(|p| p.parse::<i64>().ok()).collect();
    parts.len() == 4 && parts[0] == 100 && (64..=127).contains(&parts[1])
}

pub enum Address {
    V4([u8; 4]),
    V6([u8; 16]),
}

/// Calls [f] with each interface address (name, flags, address). None if the list can't be read.
pub fn for_each_address(mut f: impl FnMut(&str, u32, Address)) -> Option<()> {
    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs fills `list` with a linked list we free below with freeifaddrs.
    if unsafe { libc::getifaddrs(&mut list) } != 0 {
        return None;
    }
    let mut cursor = list;
    while !cursor.is_null() {
        // SAFETY: cursor is a valid node of the list getifaddrs returned (not yet freed).
        let entry = unsafe { &*cursor };
        cursor = entry.ifa_next;
        if entry.ifa_addr.is_null() || entry.ifa_name.is_null() {
            continue;
        }
        // SAFETY: ifa_name is a NUL-terminated string owned by the list.
        let name = unsafe { CStr::from_ptr(entry.ifa_name) }.to_string_lossy();
        // SAFETY: ifa_addr is non-null and points at a sockaddr whose family says its real type.
        let family = unsafe { (*entry.ifa_addr).sa_family } as i32;
        match family {
            libc::AF_INET => {
                // SAFETY: family AF_INET means the address is a sockaddr_in.
                let sin = unsafe { &*(entry.ifa_addr as *const libc::sockaddr_in) };
                f(&name, entry.ifa_flags, Address::V4(sin.sin_addr.s_addr.to_ne_bytes()));
            }
            libc::AF_INET6 => {
                // SAFETY: family AF_INET6 means the address is a sockaddr_in6.
                let sin6 = unsafe { &*(entry.ifa_addr as *const libc::sockaddr_in6) };
                f(&name, entry.ifa_flags, Address::V6(sin6.sin6_addr.s6_addr));
            }
            _ => {}
        }
    }
    // SAFETY: list came from getifaddrs and is freed exactly once.
    unsafe { libc::freeifaddrs(list) };
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tailnet_hosts() {
        assert!(is_tailnet_host("100.64.0.1"));
        assert!(is_tailnet_host("100.127.255.255"));
        assert!(!is_tailnet_host("100.128.0.1"));
        assert!(!is_tailnet_host("100.63.0.1"));
        assert!(is_tailnet_host("box.tail1234.ts.net"));
        assert!(!is_tailnet_host("192.168.1.2"));
        assert!(!is_tailnet_host("example.com"));
    }

    #[test]
    fn reads_interfaces() {
        let mut count = 0;
        assert!(for_each_address(|_, _, _| count += 1).is_some());
        assert!(count > 0);
    }
}
