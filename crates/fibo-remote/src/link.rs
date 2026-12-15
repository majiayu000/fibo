//! The pairing link a QR code carries:
//! `mooring://pair?v=2&relay=…&code=…&device=…&key=…&machine=…&name=…`.
//! `code` is the machine's, shared by its phones; `device` and `key` are this phone's own.
//! `alt=…`, repeatable, names more relays the machine is on; readers before 11-26 skip it.
use crate::secure::Code;

pub const VERSION: u32 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// The relay, as given: `https://relay.example.com`.
    pub relay: String,
    /// Other relays the same machine is on; the phone dials them all and keeps the first.
    pub alts: Vec<String>,
    pub code: Code,
    pub device: String,
    pub key: Code,
    /// The machine's id and name, for the phone to show before it connects.
    pub machine: String,
    pub name: String,
}

impl Link {
    pub fn parse(text: &str) -> Result<Self, String> {
        let query = text
            .trim()
            .strip_prefix("mooring://pair?")
            .ok_or("not a mooring://pair link")?;
        let field = |name: &str| {
            query
                .split('&')
                .find_map(|kv| kv.strip_prefix(name)?.strip_prefix('='))
                .map(unescape)
        };
        let version = field("v").and_then(|v| v.parse::<u32>().ok());
        if version != Some(VERSION) {
            return Err(format!("unsupported link version {version:?}"));
        }
        let code = |name: &str| {
            field(name)
                .and_then(|c| Code::parse(&c))
                .ok_or(format!("bad {name}"))
        };
        let relay = field("relay").ok_or("no relay")?;
        let alts = query
            .split('&')
            .filter_map(|kv| kv.strip_prefix("alt="))
            .map(unescape)
            .filter(|a| !a.is_empty() && *a != relay)
            .collect();
        Ok(Self {
            relay,
            alts,
            code: code("code")?,
            device: field("device")
                .filter(|d| !d.is_empty())
                .ok_or("no device")?,
            key: code("key")?,
            machine: field("machine").unwrap_or_default(),
            name: field("name").unwrap_or_default(),
        })
    }

    pub fn text(&self) -> String {
        let alts: String = self
            .alts
            .iter()
            .map(|a| format!("&alt={}", escape(a)))
            .collect();
        format!(
            "mooring://pair?v={VERSION}&relay={}{alts}&code={}&device={}&key={}&machine={}&name={}",
            escape(&self.relay),
            self.code.text(),
            escape(&self.device),
            self.key.text(),
            escape(&self.machine),
            escape(&self.name),
        )
    }

    /// `https://host` → `wss://host`; a bare host is taken as https.
    pub fn websocket_base(relay: &str) -> Result<String, String> {
        let bad = |value: &dyn std::fmt::Display| {
            bi_fmt!(
                "看不懂的中继地址 {value}",
                "Unrecognized relay address {value}"
            )
        };
        if relay.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return Err(bad(&relay.escape_debug()));
        }
        let (scheme, rest) = if let Some(rest) = relay.strip_prefix("https://") {
            ("wss://", rest)
        } else if let Some(rest) = relay.strip_prefix("http://") {
            ("ws://", rest)
        } else if let Some(rest) = relay.strip_prefix("wss://") {
            ("wss://", rest)
        } else if let Some(rest) = relay.strip_prefix("ws://") {
            ("ws://", rest)
        } else if !relay.contains("://") && !relay.is_empty() {
            ("wss://", relay)
        } else {
            return Err(bad(&relay));
        };
        let rest = rest.trim_end_matches('/');
        if rest.is_empty() || rest.contains('?') || rest.contains('#') {
            return Err(bad(&relay));
        }
        let authority = rest.split('/').next().unwrap_or("");
        let host_port = authority
            .rsplit_once('@')
            .map_or(authority, |(_, host)| host);
        let (host, port) = if let Some(after_open) = host_port.strip_prefix('[') {
            let Some((v6, after_close)) = after_open.split_once(']') else {
                return Err(bad(&relay));
            };
            let port = if after_close.is_empty() {
                None
            } else if let Some(port) = after_close.strip_prefix(':') {
                Some(port)
            } else {
                return Err(bad(&relay));
            };
            (v6, port)
        } else {
            match host_port.split_once(':') {
                Some((host, port)) => (host, Some(port)),
                None => (host_port, None),
            }
        };
        if host.is_empty() {
            return Err(bad(&relay));
        }
        if let Some(port) = port {
            if port.is_empty() || port.parse::<u16>().is_err() {
                return Err(bad(&relay));
            }
        }
        Ok(format!("{scheme}{rest}"))
    }

    /// Where this phone opens its WebSocket.
    pub fn url(&self) -> Result<String, String> {
        Ok(format!(
            "{}/c/{}{}?d={}",
            Self::websocket_base(&self.relay)?,
            self.code.token(),
            crate::wire::MOORING_PATH,
            escape(&self.device)
        ))
    }
}

pub fn escape(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

pub fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = b
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (b[i], hex) {
            (b'%', Some(byte)) => {
                out.push(byte);
                i += 3;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_round_trip_and_name_their_url() {
        let link = Link {
            relay: "https://relay.example.com".into(),
            alts: vec![],
            code: Code::generate().unwrap(),
            device: "a1b2c3d4e5f6".into(),
            key: Code::generate().unwrap(),
            machine: "m-1".into(),
            name: "Lin 的 Mac".into(),
        };
        let text = link.text();
        assert!(text.contains("relay=https%3A%2F%2Frelay.example.com"));
        assert_eq!(Link::parse(&text).unwrap(), link);
        let url = link.url().unwrap();
        assert!(url.starts_with("wss://relay.example.com/c/"));
        assert!(url.ends_with("/keepline?d=a1b2c3d4e5f6"));
        assert!(Link::parse(&text.replace("v=2", "v=1")).is_err());
        assert!(Link::parse("https://x").is_err());
    }

    #[test]
    fn more_relays_ride_along_and_older_readers_skip_them() {
        let link = Link {
            relay: "https://a.example.com".into(),
            alts: vec![
                "https://b.example.com".into(),
                "https://c.example.com".into(),
            ],
            code: Code::generate().unwrap(),
            device: "d1".into(),
            key: Code::generate().unwrap(),
            machine: "m".into(),
            name: "n".into(),
        };
        let text = link.text();
        assert_eq!(Link::parse(&text).unwrap(), link);
        // Read as a build before 11-26 did: by name, first match; `alt` is not `relay`.
        let relay = text
            .split('&')
            .find_map(|kv| kv.strip_prefix("relay")?.strip_prefix('='));
        assert_eq!(relay, Some("https%3A%2F%2Fa.example.com"));
        // The main relay named again as an alt is not dialed twice.
        let twice = text.replace(
            "&alt=https%3A%2F%2Fb",
            "&alt=https%3A%2F%2Fa.example.com&alt=https%3A%2F%2Fb",
        );
        assert_eq!(Link::parse(&twice).unwrap().alts.len(), 2);
    }

    #[test]
    fn relay_addresses_become_websocket_bases() {
        let base = Link::websocket_base;
        assert_eq!(
            base("https://r.example.com/").unwrap(),
            "wss://r.example.com"
        );
        assert_eq!(
            base("http://127.0.0.1:8787").unwrap(),
            "ws://127.0.0.1:8787"
        );
        assert_eq!(base("ws://h:1").unwrap(), "ws://h:1");
        assert_eq!(base("r.example.com").unwrap(), "wss://r.example.com");
        assert_eq!(base("https://[::1]:8787/").unwrap(), "wss://[::1]:8787");
        assert_eq!(base("http://[::1]").unwrap(), "ws://[::1]");
        assert_eq!(
            base("https://r.example.com/relay/").unwrap(),
            "wss://r.example.com/relay"
        );
        assert_eq!(
            base("r.example.com:8443").unwrap(),
            "wss://r.example.com:8443"
        );
        assert!(base("ftp://x").is_err());
        for bad in [
            "",
            "   ",
            "/",
            "https://",
            "http://",
            "wss://",
            "ws://",
            "https:///",
            "https:///path",
            "https://:8080",
            "https://user@",
            "https://[]",
            "https://[::1",
            "https://r.example.com:notaport",
            "https://r.example.com:65536",
            "https://r.example.com:",
            "https:",
            "https://r.example.com?q=1",
            "https://r.example.com#frag",
            "https://r.example.com\r\nX-Injected: 1",
            "https://r.example.com\n",
            "https://r.example.com\x00",
            "https://r.example.com\x1b[2J",
            "https://r.example.com\t",
            " https://r.example.com",
        ] {
            assert!(base(bad).is_err(), "expected error for {bad:?}");
        }
        assert_eq!(unescape(&escape("a b/é%")), "a b/é%");
        assert_eq!(unescape("%zz%4"), "%zz%4");
    }
}
