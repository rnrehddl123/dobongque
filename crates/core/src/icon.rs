//! 게임에 직접 올린 아이콘. 작은 PNG나 JPEG를 Base64로 적어 게임과 함께 저장하고 맞춘다.
//!
//! 게임마다 하나씩 모든 기기로 오가므로 위젯과 웹이 미리 작은 정사각형으로 줄여 올린다. 여기서는 그 약속을 지켰는지만 본다.

use crate::{Invalid, invalid};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use sha2::{Digest, Sha256};

/// 그림 파일의 크기
pub const MAX_BYTES: usize = 24 * 1024;
const MAX_SIDE: u32 = 512;
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

pub struct Icon {
    pub bytes: Vec<u8>,
    /// `image/png` 또는 `image/jpeg`
    pub kind: &'static str,
}

/// 파일 앞부분에 적힌 종류와 가로, 세로.
fn measure(bytes: &[u8]) -> Option<(&'static str, u32, u32)> {
    let half = |at: usize| bytes.get(at..at + 2).map(|two| u32::from(two[0]) << 8 | u32::from(two[1]));
    if bytes.starts_with(PNG) && bytes.get(12..16) == Some(b"IHDR") {
        let whole = |at: usize| Some(half(at)? << 16 | half(at + 2)?);
        return Some(("image/png", whole(16)?, whole(20)?));
    }
    if !bytes.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut at = 2;
    loop {
        // 조각마다 0xFF, 종류, 길이가 온다. 크기는 SOF 조각에 있고, 그림이 시작되는 SOS보다 앞이다.
        let marker = half(at)?;
        match marker {
            0xFFFF => at += 1,
            0xFFC4 | 0xFFC8 | 0xFFCC => at += 2 + half(at + 2)? as usize,
            0xFFC0..=0xFFCF => return Some(("image/jpeg", half(at + 7)?, half(at + 5)?)),
            0xFFDA | ..0xFF01 => return None,
            _ => at += 2 + half(at + 2)? as usize,
        }
    }
}

fn accept(bytes: Vec<u8>) -> Option<Icon> {
    let (kind, w, h) = measure(&bytes).filter(|_| bytes.len() <= MAX_BYTES)?;
    let fits = |side| (1..=MAX_SIDE).contains(&side);
    (fits(w) && fits(h)).then_some(Icon { bytes, kind })
}

/// 저장된 글자를 그림으로 되돌린다. 약속에 맞지 않으면 None.
pub fn read(text: &str) -> Option<Icon> {
    // 풀어 보기 전에 터무니없이 긴 것부터 거른다.
    if text.len() > MAX_BYTES.div_ceil(3) * 4 {
        return None;
    }
    accept(STANDARD.decode(text).ok()?)
}

fn wrong<T>() -> Result<T, Invalid> {
    invalid(trf!(
        "아이콘은 {}KB, {MAX_SIDE}×{MAX_SIDE}픽셀 이하의 PNG나 JPEG로 올리세요.",
        "Icons must be PNG or JPEG, up to {} KB and {MAX_SIDE}×{MAX_SIDE} pixels.",
        MAX_BYTES / 1024
    ))
}

pub fn check(text: &str) -> Result<(), Invalid> {
    if read(text).is_some() { Ok(()) } else { wrong() }
}

/// 그림 파일의 내용을 저장할 글자로 바꾼다.
pub fn write(bytes: Vec<u8>) -> Result<String, Invalid> {
    accept(bytes).map_or_else(wrong, |icon| Ok(STANDARD.encode(icon.bytes)))
}

/// 그림이 같은지 견줄 때 그림 대신 쓰는 짧은 값.
pub fn version(text: &str) -> String {
    Sha256::digest(text)[..8].iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// 크기만 적힌 PNG.
    pub fn png(w: u32, h: u32) -> Vec<u8> {
        [PNG, b"\0\0\0\x0dIHDR", &w.to_be_bytes(), &h.to_be_bytes(), b"\x08\x02\0\0\0"].concat()
    }

    fn jpeg(w: u16, h: u16) -> Vec<u8> {
        let (table, frame) = (b"\xFF\xC4\0\x04\0\0", b"\xFF\xFF\xC2\0\x0B\x08");
        [b"\xFF\xD8\xFF\xE0\0\x04ab", &table[..], frame, &h.to_be_bytes(), &w.to_be_bytes()].concat()
    }

    #[test]
    fn 작은_그림만_받는다() {
        for (bytes, kind) in [(png(128, 128), "image/png"), (jpeg(128, 96), "image/jpeg"), (png(512, 1), "image/png")] {
            let text = write(bytes.clone()).unwrap();
            let icon = read(&text).unwrap();
            assert_eq!((icon.bytes, icon.kind), (bytes, kind));
            assert!(check(&text).is_ok());
        }
        let long = [png(128, 128), vec![0; MAX_BYTES]].concat();
        let html = b"<svg xmlns='http://www.w3.org/2000/svg'/>".to_vec();
        let cut = jpeg(9, 9)[..12].to_vec();
        for bad in [png(513, 9), png(0, 9), jpeg(9, 600), long, html, cut, vec![], b"\xFF\xD8\xFF\xDA\0\x02".to_vec()] {
            assert!(check(&STANDARD.encode(&bad)).is_err() && write(bad).is_err());
        }
        assert!(check("그림").is_err() && check("").is_err() && check(&"A".repeat(40_000)).is_err());
    }

    #[test]
    fn 버전은_그림이_다르면_다르다() {
        let of = |w| version(&write(png(w, 128)).unwrap());
        assert!(of(1) == of(1) && of(1) != of(2) && of(1).len() == 16);
    }
}
