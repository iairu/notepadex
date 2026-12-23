//! The invitation: one line of text that tells where the hub is and proves
//! that its holder was invited.

use crate::secure::Secret;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::net::{IpAddr, SocketAddr};

const PREFIX: &str = "notepadex-share:";
/// Follows the prefix when there is a relay. A NotepadEX that knows no
/// relays finds no invitation there, instead of one it reads wrongly.
const WITH_RELAY: &str = "2:";

/// The address of a relay, as `wss://host` or `ws://host`, maybe with a
/// port and a path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Relay(String);

impl Relay {
    /// Reads what somebody typed; without a scheme it is `wss`.
    pub fn parse(text: &str) -> Option<Relay> {
        let text = text.trim();
        let (scheme, rest) = text.split_once("://").unwrap_or(("wss", text));
        let scheme = match scheme.to_ascii_lowercase().as_str() {
            "wss" | "https" => "wss",
            "ws" | "http" => "ws",
            _ => return None,
        };
        let url = url::Url::parse(&format!("{scheme}://{rest}")).ok()?;
        let plain = url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none();
        let text = url.as_str().trim_end_matches('/');
        (plain && url.has_host() && text.len() <= 200).then(|| Relay(text.to_string()))
    }

    /// The address of one of its services.
    pub(crate) fn at(&self, path: &str) -> String {
        format!("{}/v1/{path}", self.0)
    }

    /// Its name for people.
    pub fn name(&self) -> &str {
        self.0.trim_start_matches("wss://")
    }
}

impl std::fmt::Display for Relay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Where to meet the hub at a relay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Meeting {
    pub relay: Relay,
    pub room: [u8; 16],
}

impl Meeting {
    /// The room that the hub's key opens there. The relay derives it in
    /// the same way (nex_relay::room_of), so that nobody who only knows
    /// the room can pass as the hub.
    pub fn new(relay: Relay, key: &[u8; 32]) -> Meeting {
        let mut h = Sha256::new();
        h.update(b"NotepadEX relay room\0");
        h.update(key);
        let hash = h.finalize();
        Meeting {
            relay,
            room: std::array::from_fn(|i| hash[i]),
        }
    }

    pub(crate) fn address(&self) -> String {
        let room: String = self.room.iter().map(|b| format!("{b:02x}")).collect();
        self.relay.at(&format!("join/{room}"))
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Invite {
    pub secret: Secret,
    /// Where the hub may be reached; all are tried at once.
    pub addresses: Vec<(IpAddr, u16)>,
    /// For those who reach none of the addresses.
    pub meeting: Option<Meeting>,
}

type Direct = (Secret, Vec<(IpAddr, u16)>);

impl std::fmt::Debug for Invite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Invite")
            .field("addresses", &self.addresses)
            .field("meeting", &self.meeting)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Display for Invite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let direct = (self.secret, &self.addresses);
        let (mark, bytes) = match &self.meeting {
            None => ("", crate::wire::encode(&direct)),
            Some(m) => (WITH_RELAY, crate::wire::encode(&(direct, m))),
        };
        write!(f, "{PREFIX}{mark}{}", URL_SAFE_NO_PAD.encode(bytes))
    }
}

impl Invite {
    /// Reads an invitation out of what somebody pasted, line breaks and
    /// words around it included.
    pub fn parse(text: &str) -> Option<Invite> {
        let rest = &text[text.find(PREFIX)? + PREFIX.len()..];
        // the line may be broken right after the prefix
        let (relay, rest) = match rest.trim_start().strip_prefix(WITH_RELAY) {
            Some(rest) => (true, rest),
            None => (false, rest),
        };
        // a mail program may have broken the line, or something was
        // written after it: the longest beginning that reads as one
        let mut code = String::new();
        let mut found = None;
        for word in rest.split_whitespace() {
            code.extend(
                word.chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_'),
            );
            if let Some(i) = Invite::read(&code, relay) {
                found = Some(i);
                break;
            }
            if code.len() > 4096 {
                break;
            }
        }
        found
    }

    fn read(code: &str, relay: bool) -> Option<Invite> {
        fn whole<T: for<'a> Deserialize<'a>>(bytes: &[u8]) -> Option<T> {
            let (value, rest) = postcard::take_from_bytes(bytes).ok()?;
            rest.is_empty().then_some(value)
        }
        let bytes = URL_SAFE_NO_PAD.decode(code).ok()?;
        let ((secret, addresses), meeting) = if relay {
            let (direct, m) = whole::<(Direct, Meeting)>(&bytes)?;
            // an address that would be written like this
            let relay = Relay::parse(&m.relay.0).filter(|r| *r == m.relay)?;
            (direct, Some(Meeting { relay, ..m }))
        } else {
            (whole::<Direct>(&bytes)?, None)
        };
        let somewhere = !addresses.is_empty() || meeting.is_some();
        (somewhere && addresses.len() <= 32).then_some(Invite {
            secret,
            addresses,
            meeting,
        })
    }

    pub fn sockets(&self) -> impl Iterator<Item = SocketAddr> + '_ {
        self.addresses.iter().map(|&(ip, port)| (ip, port).into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invitations_read_back() {
        let i = Invite {
            secret: [7; 16],
            addresses: vec![
                ("192.168.1.20".parse().unwrap(), 47831),
                ("2001:db8::1".parse().unwrap(), 47831),
            ],
            meeting: None,
        };
        let s = i.to_string();
        assert!(s.starts_with(PREFIX) && s.len() < 100, "{s}");
        assert_eq!(Invite::parse(&s), Some(i.clone()));
        let (a, b) = s.split_at(40);
        let mail = format!("Join me: {a}\r\n{b}\r\nSee you!");
        assert_eq!(Invite::parse(&mail), Some(i));
        assert_eq!(Invite::parse(&s[..s.len() - 4]), None);
        assert_eq!(Invite::parse("notepadex-share:"), None);
        assert_eq!(Invite::parse("https://example.com"), None);
    }

    #[test]
    fn invitations_with_a_relay_read_back() {
        let relay = Relay::parse("relay.example.com").unwrap();
        let mut i = Invite {
            secret: [7; 16],
            addresses: vec![("192.168.1.20".parse().unwrap(), 47831)],
            meeting: Some(Meeting::new(relay, &[9; 32])),
        };
        let s = i.to_string();
        assert!(s.len() < 160, "{s}");
        assert_eq!(Invite::parse(&s), Some(i.clone()));
        // wherever a mail program breaks the line
        for at in PREFIX.len()..s.len() {
            if at == PREFIX.len() + 1 {
                continue;
            }
            let (a, b) = s.split_at(at);
            assert_eq!(
                Invite::parse(&format!("{a}\r\n{b}\r\nBye")),
                Some(i.clone())
            );
            assert_eq!(Invite::parse(a), None);
        }
        // a NotepadEX without relays does not take it for its own
        assert_eq!(Invite::read("2", false), None);
        i.addresses.clear();
        assert_eq!(Invite::parse(&i.to_string()), Some(i));
    }

    #[test]
    fn relay_addresses() {
        for (typed, meant) in [
            ("relay.example.com", "wss://relay.example.com"),
            (" https://relay.example.com/ ", "wss://relay.example.com"),
            (
                "WSS://Relay.example.com:8443/nex/",
                "wss://relay.example.com:8443/nex",
            ),
            ("ws://127.0.0.1:47832", "ws://127.0.0.1:47832"),
        ] {
            assert_eq!(Relay::parse(typed).unwrap().to_string(), meant);
        }
        for bad in [
            "",
            "ftp://a.b",
            "wss://",
            "wss://a:b@c.d",
            "wss://a.b/?x=1",
            "a b",
        ] {
            assert_eq!(Relay::parse(bad), None, "{bad}");
        }
    }
}
