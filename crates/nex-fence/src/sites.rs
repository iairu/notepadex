//! Which sites a program may connect to, as the user writes them.

use std::net::{IpAddr, Ipv6Addr};

/// `host` as it is compared: small letters, no dot at the end, an address
/// without brackets, and one name for this computer.
pub(crate) fn plain_host(host: &str) -> String {
    let host = host.trim().trim_start_matches('[').trim_end_matches(']');
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host.ends_with(".localhost") {
        return "localhost".into();
    }
    match host.parse::<IpAddr>() {
        Ok(ip) if is_here(ip) => "localhost".into(),
        Ok(ip) => ip.to_canonical().to_string(),
        Err(_) => host,
    }
}

/// Whether `ip` is this computer.
pub(crate) fn is_here(ip: IpAddr) -> bool {
    let ip = ip.to_canonical();
    ip.is_loopback() || ip.is_unspecified()
}

/// `host:port`, where an address of version 6 has brackets.
pub(crate) fn split_port(text: &str) -> Option<(&str, u16)> {
    let (host, port) = text.rsplit_once(':')?;
    let bare = host.contains(':') && !(host.starts_with('[') && host.ends_with(']'));
    if host.is_empty() || bare || !port.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((host, port.parse().ok()?))
}

/// A site as it is kept: `example.com`, `*.example.com`, `example.com:8080`.
/// An address copied from a browser loses the rest. `None` for no site.
pub fn site(text: &str) -> Option<String> {
    let text = text.trim();
    let text = text.split_once("://").map_or(text, |(_, rest)| rest);
    let text = text.split(['/', '?', '#']).next()?;
    let text = text.rsplit('@').next()?;
    let (host, port) = match split_port(text) {
        Some((h, p)) => (h, Some(p)),
        None => (text, None),
    };
    let (wild, host) = match host.strip_prefix("*.") {
        Some(h) => ("*.", h),
        None => ("", host),
    };
    let host = plain_host(host);
    let v6 = host.parse::<Ipv6Addr>().is_ok();
    let fine = |c: char| c.is_alphanumeric() || "-_.".contains(c);
    if host.is_empty() || !(v6 || host.chars().all(fine)) {
        return None;
    }
    let host = if v6 { format!("[{host}]") } else { host };
    Some(match port {
        Some(p) => format!("{wild}{host}:{p}"),
        None => format!("{wild}{host}"),
    })
}

/// Whether `site` ([`site`]) is this computer.
pub(crate) fn names_here(site: &str) -> bool {
    plain_host(split_port(site).map_or(site, |(h, _)| h)) == "localhost"
}

/// Whether `site` ([`site`]) stands for this host and port.
fn fits(site: &str, host: &str, port: u16) -> bool {
    let (name, only) = match split_port(site) {
        Some((h, p)) => (h, Some(p)),
        None => (site, None),
    };
    if only.is_some_and(|p| p != port) {
        return false;
    }
    match name.strip_prefix("*.") {
        Some(name) => {
            host == name
                || host
                    .strip_suffix(name)
                    .is_some_and(|rest| rest.ends_with('.'))
        }
        None => plain_host(name) == host,
    }
}

pub(crate) fn allowed(sites: &[String], host: &str, port: u16) -> bool {
    let host = plain_host(host);
    sites.iter().any(|s| fits(s, &host, port))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sites_as_written() {
        let s = |t| site(t).unwrap_or_default();
        assert_eq!(s(" https://API.Example.com/v1?x "), "api.example.com");
        assert_eq!(s("http://me:pw@example.com:8080/"), "example.com:8080");
        assert_eq!(s("*.example.com"), "*.example.com");
        assert_eq!(s("127.0.0.1:3000"), "localhost:3000");
        assert_eq!(s("[2001:db8::1]:80"), "[2001:db8::1]:80");
        assert_eq!(s("2001:db8::1"), "[2001:db8::1]");
        for none in ["", "a b", "*", "exa*mple.com", "https://"] {
            assert_eq!(site(none), None, "{none}");
        }
    }

    #[test]
    fn what_is_allowed() {
        let sites: Vec<String> = ["api.example.com", "*.test.org", "db.net:5432"]
            .map(String::from)
            .into();
        let ok = |h, p| allowed(&sites, h, p);
        assert!(ok("API.example.com.", 443));
        assert!(!ok("example.com", 443));
        assert!(!ok("api.example.com.evil.net", 443));
        assert!(ok("a.b.test.org", 443) && ok("test.org", 80));
        assert!(!ok("eviltest.org", 443));
        assert!(ok("db.net", 5432) && !ok("db.net", 443));
        assert!(!ok("127.0.0.1", 80));
        let here = ["localhost".to_string()];
        assert!(allowed(&here, "[::1]", 80) && allowed(&here, "127.0.0.2", 1));
        assert!(allowed(&["[2001:db8::1]".into()], "[2001:DB8::1]", 80));
        assert!(!allowed(&[], "example.com", 443));
    }
}
