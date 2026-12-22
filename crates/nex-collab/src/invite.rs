//! The invitation: one line of text that tells where the hub is and proves
//! that its holder was invited.

use crate::secure::Secret;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, SocketAddr};

const PREFIX: &str = "notepadex-share:";

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invite {
    pub secret: Secret,
    /// Where the hub may be reached; all are tried at once.
    pub addresses: Vec<(IpAddr, u16)>,
}

impl std::fmt::Debug for Invite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Invite")
            .field("addresses", &self.addresses)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Display for Invite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let bytes = crate::wire::encode(self);
        write!(f, "{PREFIX}{}", URL_SAFE_NO_PAD.encode(bytes))
    }
}

impl Invite {
    /// Reads an invitation out of what somebody pasted, line breaks and
    /// words around it included.
    pub fn parse(text: &str) -> Option<Invite> {
        let start = text.find(PREFIX)? + PREFIX.len();
        // a mail program may have broken the line, or something was
        // written after it: the longest beginning that reads as one
        let mut code = String::new();
        let mut found = None;
        for word in text[start..].split_whitespace() {
            code.extend(
                word.chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_'),
            );
            if let Some(i) = Invite::read(&code) {
                found = Some(i);
                break;
            }
            if code.len() > 4096 {
                break;
            }
        }
        found
    }

    fn read(code: &str) -> Option<Invite> {
        let bytes = URL_SAFE_NO_PAD.decode(code).ok()?;
        let (invite, rest) = postcard::take_from_bytes::<Invite>(&bytes).ok()?;
        (rest.is_empty() && !invite.addresses.is_empty() && invite.addresses.len() <= 32)
            .then_some(invite)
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
}
