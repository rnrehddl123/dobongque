//! 파일에 그대로 두면 안 되는 글자를 지금 Windows 사용자만 풀 수 있게 잠근다(DPAPI).
//!
//! 파일이 백업이나 공유 폴더로 새어 나가도 다른 PC나 사용자는 풀 수 없다. 같은 사용자로 도는 프로그램까지 막지는 못한다.

use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};

fn blob(bytes: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_ptr().cast_mut() }
}

/// `call`이 받아 온 메모리를 옮겨 담고 Windows에 돌려준다.
fn take(call: impl FnOnce(*mut CRYPT_INTEGER_BLOB) -> i32) -> Option<Vec<u8>> {
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    if call(&mut out) == 0 || out.pbData.is_null() {
        return None;
    }
    unsafe {
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData.cast());
        Some(bytes)
    }
}

/// 잠근 것을 16진수로 적는다.
pub fn seal(text: &str) -> Option<String> {
    let text = blob(text.as_bytes());
    let quiet = CRYPTPROTECT_UI_FORBIDDEN;
    let bytes = take(|out| unsafe { CryptProtectData(&text, null(), null(), null(), null(), quiet, out) })?;
    Some(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// 다른 PC나 사용자가 잠갔거나 망가진 것이면 None.
pub fn open(sealed: &str) -> Option<String> {
    let byte = |pair: &[u8]| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok();
    let bytes = sealed.as_bytes().chunks(2).map(byte).collect::<Option<Vec<u8>>>()?;
    let bytes = blob(&bytes);
    let quiet = CRYPTPROTECT_UI_FORBIDDEN;
    let text = take(|out| unsafe { CryptUnprotectData(&bytes, null_mut(), null(), null(), null(), quiet, out) })?;
    String::from_utf8(text).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 잠근_것은_그대로_풀리고_고치면_풀리지_않는다() {
        let sealed = seal("비밀 token").unwrap();
        assert!(sealed.bytes().all(|b| b.is_ascii_hexdigit()) && open(&sealed).as_deref() == Some("비밀 token"));
        let end = if sealed.ends_with('0') { "1" } else { "0" };
        let changed = format!("{}{end}", &sealed[..sealed.len() - 1]);
        for bad in ["", "0", "zz", "가", "00ff", &changed, &sealed[2..]] {
            assert_eq!(open(bad), None, "{bad}");
        }
    }
}
