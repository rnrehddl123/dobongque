//! 위젯의 버전. 서버에 올려 둔 것이 지금 것보다 새것인지 견준다.

use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version([u32; 3]);

impl Version {
    /// `2.1.0`처럼 숫자 셋을 점으로 이은 것만 받는다.
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.').map(|part| {
            let plain = !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
            plain.then(|| part.parse().ok()).flatten()
        });
        let version = [parts.next()??, parts.next()??, parts.next()??];
        parts.next().is_none().then_some(Self(version))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let [major, minor, patch] = self.0;
        write!(f, "{major}.{minor}.{patch}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 버전을_숫자로_견준다() {
        let version = |text| Version::parse(text).unwrap();
        assert!(version("2.10.0") > version("2.9.9") && version("3.0.0") > version("2.99.99"));
        assert!(version("2.1.0") == version("2.1.0") && version("2.1.0").to_string() == "2.1.0");
        for text in ["", "2", "2.1", "2.1.0.0", "2.1.x", "v2.1.0", "2.+1.0", "2..0", " 2.1.0", "2.1.99999999999"] {
            assert_eq!(Version::parse(text), None, "{text}");
        }
        assert!(Version::parse(env!("CARGO_PKG_VERSION")).is_some(), "이 저장소의 버전도 이 모양이어야 한다");
    }
}
