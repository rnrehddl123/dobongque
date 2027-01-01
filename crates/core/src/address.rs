//! 서버와 출처의 웹 주소. 비밀번호와 토큰이 암호화되지 않은 채 인터넷으로 나가지 않게 한다.

use std::net::{IpAddr, Ipv6Addr, ToSocketAddrs};

#[derive(Clone, Debug, PartialEq)]
pub struct Address {
    pub https: bool,
    /// 대괄호를 뺀 IPv6 주소, IPv4 주소 또는 이름.
    pub host: String,
    pub port: u16,
    /// `/`로 시작하거나 비어 있는 나머지 전부.
    pub path: String,
    pub has_user: bool,
}

impl Address {
    /// http 또는 https 주소만 받는다. 줄바꿈 같은 제어 문자가 끼어 있으면 주소로 보지 않는다.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.contains(char::is_control) {
            return None;
        }
        let (scheme, rest) = text.split_once("://")?;
        let https = scheme.eq_ignore_ascii_case("https");
        if !https && !scheme.eq_ignore_ascii_case("http") {
            return None;
        }
        let (authority, path) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
        let (user, target) = authority.rsplit_once('@').map_or((None, authority), |(u, t)| (Some(u), t));
        let (host, port) = match target.strip_prefix('[') {
            Some(v6) => {
                let (ip, tail) = v6.split_once(']')?;
                ip.parse::<Ipv6Addr>().ok()?;
                (ip, if tail.is_empty() { "" } else { tail.strip_prefix(':')? })
            }
            None => target.split_once(':').unwrap_or((target, "")),
        };
        let named = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ':');
        if host.is_empty() || !host.chars().all(named) || !port.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let default = if https { 443 } else { 80 };
        Some(Self {
            https,
            host: host.to_owned(),
            port: if port.is_empty() { default } else { port.parse().ok()? },
            path: path.to_owned(),
            has_user: user.is_some(),
        })
    }

    /// 사용자가 누르는 링크에는 계정 정보나 역슬래시를 허용하지 않는다.
    /// 이전 파일을 읽는 것과 브라우저로 여는 것을 구분한다.
    pub fn link(text: &str) -> Option<Self> {
        if text.contains('\\') || text.contains(char::is_control) {
            return None;
        }
        Self::parse(text).filter(|address| !address.has_user && address.port != 0)
    }

    /// 비밀번호를 보내도 되는 주소인지. 이름으로 적은 http 주소는 실제 IP를 찾아 확인한다.
    pub fn is_safe(&self) -> std::io::Result<bool> {
        if self.https {
            return Ok(true);
        }
        let mut addresses = (self.host.as_str(), self.port).to_socket_addrs()?.peekable();
        Ok(addresses.peek().is_some() && addresses.all(|a| is_private(a.ip())))
    }
}

/// 같은 PC, 공유기 안, VPN(100.64.0.0/10은 Tailscale 등이 쓴다)의 주소인지.
pub fn is_private(address: IpAddr) -> bool {
    match address.to_canonical() {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            ip.is_loopback() || ip.is_private() || ip.is_link_local() || a == 100 && (64..128).contains(&b)
        }
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unicast_link_local() || ip.is_unique_local(),
    }
}

/// 주소만 적었으면 앞부분을 채운다. 사설망 IP와 점이 없는 이름은 http, 나머지는 https다.
pub fn complete(text: &str) -> String {
    let text = text.trim();
    if text.is_empty() || text.contains("://") {
        return text.to_owned();
    }
    let Some(address) = Address::parse(&format!("http://{text}")) else { return text.to_owned() };
    let local = match address.host.parse::<IpAddr>() {
        Ok(ip) => is_private(ip),
        Err(_) => !address.host.contains('.'),
    };
    format!("{}://{text}", if local { "http" } else { "https" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 웹_주소만_받는다() {
        let a = Address::parse(" https://Example.com:8443/a?b#c ").unwrap();
        assert_eq!((a.https, a.host.as_str(), a.port, a.path.as_str()), (true, "Example.com", 8443, "/a?b#c"));
        let v6 = Address::parse("http://[fd00::1]:8080").unwrap();
        assert_eq!((v6.host.as_str(), v6.port), ("fd00::1", 8080));
        assert!(Address::parse("http://사이트.한국/경로 하나").is_some());
        assert!(Address::parse("http://user:pw@host/").unwrap().has_user);
        assert!(Address::link("https://example.com/path@name?a=b").is_some());
        for text in ["https://example.com@host/", "https://example.com:0", "https://host/\r", r"https://host\path"] {
            assert!(Address::link(text).is_none(), "{text}");
        }
        for text in [
            "",
            "example.com",
            "file:///C:/x",
            "javascript://x",
            "http://",
            "http:///x",
            "http://a b/",
            "http://a:b/",
            "http://a:70000/",
            "http://[::1",
            "http://[zz]/",
            "http://a\nb/",
            "http://a/b\r\nX: y",
            "http://a/\u{0}",
        ] {
            assert_eq!(Address::parse(text), None, "{text}");
        }
    }

    #[test]
    fn 사설망_주소를_가린다() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.1.100",
            "169.254.1.1",
            "100.64.0.1",
            "100.127.255.255",
            "::1",
            "fe80::1",
            "fd12::1",
            "::ffff:192.168.0.1",
        ] {
            assert!(is_private(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "8.8.8.8",
            "172.32.0.1",
            "172.15.0.1",
            "100.63.0.1",
            "100.128.0.1",
            "192.169.0.1",
            "2001:db8::1",
            "::ffff:8.8.8.8",
        ] {
            assert!(!is_private(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn 주소의_앞부분을_채운다() {
        for (text, expected) in [
            ("192.168.1.100:8080", "http://192.168.1.100:8080"),
            ("homeserver:8080", "http://homeserver:8080"),
            ("[fd00::1]:80", "http://[fd00::1]:80"),
            ("home.example.com", "https://home.example.com"),
            ("8.8.8.8", "https://8.8.8.8"),
            (" http://a.b ", "http://a.b"),
            ("", ""),
            ("a b", "a b"),
        ] {
            assert_eq!(complete(text), expected);
        }
        assert!(Address::parse("https://8.8.8.8").unwrap().is_safe().unwrap());
        assert!(!Address::parse("http://8.8.8.8").unwrap().is_safe().unwrap());
        assert!(Address::parse("http://127.0.0.1").unwrap().is_safe().unwrap());
        assert!(Address::parse("http://[::1]:5").unwrap().is_safe().unwrap());
    }
}
