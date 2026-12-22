//! How others reach this computer: its addresses, and the router asked to
//! let people on the internet in.

use igd_next::{PortMappingProtocol, SearchOptions};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::mpsc;
use std::time::Duration;

/// Where people on the internet can join.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Internet {
    /// Not asked for.
    #[default]
    Off,
    /// The router is being asked.
    Asking,
    /// The router passes this address on to the hub.
    Open(SocketAddr),
    /// It does not, and why.
    Closed(String),
}

/// The addresses of this computer that others may reach, local networks
/// and VPNs first.
pub fn local_addresses() -> Vec<IpAddr> {
    let mut found: Vec<IpAddr> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .map(|i| i.ip())
        .filter(|ip| match ip {
            IpAddr::V4(a) => !a.is_loopback() && !a.is_link_local() && !a.is_unspecified(),
            // no link-local ones: they need the name of the network card
            IpAddr::V6(a) => {
                !a.is_loopback() && !a.is_unspecified() && (a.segments()[0] & 0xffc0) != 0xfe80
            }
        })
        .collect();
    found.sort_by_key(|ip| ip.is_ipv6());
    found.dedup();
    // one computer can have many temporary IPv6 addresses
    found.truncate(8);
    if found.is_empty() {
        found.push(Ipv4Addr::LOCALHOST.into());
    }
    found
}

/// Whether an address is one of the whole internet.
fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            let [x, y, ..] = a.octets();
            // 100.64/10: one address shared by many customers
            let shared = x == 100 && (64..128).contains(&y);
            !(a.is_private()
                || a.is_loopback()
                || a.is_link_local()
                || a.is_unspecified()
                || shared)
        }
        IpAddr::V6(a) => !a.is_loopback() && !a.is_unspecified() && !a.is_unique_local(),
    }
}

/// The port opened on the router; dropping it closes the port.
pub struct Opening {
    _stop: mpsc::Sender<()>,
}

/// How long the router keeps the port open when NotepadEX does not ask
/// again (it was killed, say), in seconds.
const LEASE: u32 = 3600;

/// Asks the router in the background to pass `port` on; `tell` gets what
/// comes of it.
pub fn open(port: u16, tell: impl Fn(Internet) + Send + 'static) -> Opening {
    let (stop, stopped) = mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("collab-router".into())
        .spawn(move || {
            let (gateway, outside) = match ask(port) {
                Ok(found) => found,
                Err(why) => return tell(Internet::Closed(why)),
            };
            tell(Internet::Open(outside));
            while let Err(mpsc::RecvTimeoutError::Timeout) =
                stopped.recv_timeout(Duration::from_secs(u64::from(LEASE) / 2))
            {
                if let Some(local) = facing(gateway.addr, port) {
                    let _ = gateway.add_port(
                        PortMappingProtocol::TCP,
                        outside.port(),
                        local,
                        LEASE,
                        "NotepadEX",
                    );
                }
            }
            let _ = gateway.remove_port(PortMappingProtocol::TCP, outside.port());
        });
    Opening { _stop: stop }
}

/// This computer's address on the router's side.
fn facing(router: SocketAddr, port: u16) -> Option<SocketAddr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect(router).ok()?;
    Some(SocketAddr::new(s.local_addr().ok()?.ip(), port))
}

fn ask(port: u16) -> Result<(igd_next::Gateway, SocketAddr), String> {
    let mut options = SearchOptions::default();
    options.timeout = Some(Duration::from_secs(5));
    let gateway = igd_next::search_gateway(options)
        .map_err(|_| "the router does not open ports by itself (UPnP is off)".to_string())?;
    let ip = gateway
        .get_external_ip()
        .map_err(|e| format!("the router does not tell its address: {e}"))?;
    if !is_public(ip) {
        return Err(
            "the internet provider shares one address between several customers".to_string(),
        );
    }
    let local = facing(gateway.addr, port).ok_or("the router cannot be reached")?;
    let outside = match gateway.add_port(PortMappingProtocol::TCP, port, local, LEASE, "NotepadEX")
    {
        Ok(()) => port,
        Err(_) => gateway
            .add_any_port(PortMappingProtocol::TCP, local, LEASE, "NotepadEX")
            .map_err(|e| format!("the router refused to open a port: {e}"))?,
    };
    Ok((gateway, SocketAddr::new(ip, outside)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_addresses() {
        for (ip, public) in [
            ("93.184.216.34", true),
            ("192.168.1.1", false),
            ("100.72.0.1", false),
            ("100.128.0.1", true),
            ("2001:db8::1", true),
            ("fd00::1", false),
        ] {
            assert_eq!(is_public(ip.parse().unwrap()), public, "{ip}");
        }
        assert!(!local_addresses().is_empty());
    }
}
