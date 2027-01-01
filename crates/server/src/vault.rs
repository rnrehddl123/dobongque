//! 데이터 폴더의 파일을 DQ_DATA_KEY로 암호화해 저장한다 (XChaCha20-Poly1305).
//!
//! 파일 이름도 함께 인증하므로 한 계정의 파일을 다른 계정 자리에 옮겨 놓으면 열리지 않고,
//! 내용이 한 바이트라도 바뀌면 읽기를 거부한다.

use crate::Broken;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use dobongque_core::ids::new_id;
use dobongque_core::json::to_wire;
use hmac::{Hmac, Mac};
use serde::Serialize;
use serde::de::DeserializeOwned;
use sha2::Sha256;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::PathBuf;

const FORMAT: &[u8] = b"HWE1";
const NONCE: usize = 24;

pub struct Vault {
    folder: PathBuf,
    master: [u8; 32],
}

impl Vault {
    /// `key`는 64자리 16진수다.
    pub fn open(folder: PathBuf, key: Option<&str>) -> Result<Self, Broken> {
        let master = key.and_then(parse_key).ok_or_else(|| {
            Broken("DQ_DATA_KEY에 64자리 16진수 키를 설정하세요. openssl rand -hex 32로 만들 수 있습니다.".into())
        })?;
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.recursive(true).create(&folder).map_err(|e| Broken(format!("데이터 폴더를 만들 수 없습니다. {e}")))?;
        Ok(Self { folder, master })
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.folder.join(name)
    }

    /// 용도마다 다른 키. 한 키가 드러나도 다른 키나 원래 키를 알 수 없다.
    /// "homework/"는 전의 프로그램 이름이지만 바꾸면 저장된 파일이 열리지 않는다.
    pub fn key(&self, purpose: &str) -> [u8; 32] {
        keyed_hash(&self.master, &["homework/", purpose])
    }

    fn cipher(&self) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new(&self.key("files").into())
    }

    /// 파일이 없으면 None. 키가 다르거나 손상된 파일은 빈 데이터로 취급하지 않고 오류로 알린다.
    pub fn load<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>, Broken> {
        let file = match fs::read(self.path(name)) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(Broken(format!("{name}을 읽을 수 없습니다. {e}"))),
        };
        let sealed = file
            .strip_prefix(FORMAT)
            .and_then(|rest| rest.split_at_checked(NONCE))
            .ok_or_else(|| Broken(format!("{name}은 이 서버가 저장한 파일이 아닙니다.")))?;
        let nonce = XNonce::try_from(sealed.0).expect("길이를 맞춰 잘랐다");
        let payload = Payload { msg: sealed.1, aad: name.as_bytes() };
        let plain = self
            .cipher()
            .decrypt(&nonce, payload)
            .map_err(|_| Broken(format!("{name}을 열 수 없습니다. DQ_DATA_KEY가 저장할 때와 같은지 확인하세요.")))?;
        serde_json::from_slice(&plain).map(Some).map_err(|e| Broken(format!("{name}의 내용이 잘못되었습니다. {e}")))
    }

    /// 옆에 새로 쓴 뒤 한 번에 바꾼다. 돌아왔을 때는 전원이 꺼져도 남는다.
    pub fn save<T: Serialize>(&self, name: &str, item: &T) -> Result<(), Broken> {
        let mut nonce = [0; NONCE];
        random(&mut nonce);
        let plain = to_wire(item);
        let payload = Payload { msg: plain.as_bytes(), aad: name.as_bytes() };
        let sealed = self.cipher().encrypt(&XNonce::from(nonce), payload).map_err(|_| Broken("암호화 실패".into()))?;
        let (path, temp) = (self.path(name), self.path(&format!("{name}.{}.tmp", new_id())));
        let write = || {
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            let mut file = options.open(&temp)?;
            for part in [FORMAT, &nonce, &sealed] {
                file.write_all(part)?;
            }
            file.sync_all()?;
            drop(file);
            fs::rename(&temp, &path)?;
            // 이름을 바꾼 기록도 디스크에 남긴다. Windows에는 폴더를 여는 방법이 따로 없다.
            #[cfg(unix)]
            fs::File::open(&self.folder)?.sync_all()?;
            Ok(())
        };
        write().map_err(|e: std::io::Error| {
            let _ = fs::remove_file(&temp);
            Broken(format!("{name}을 저장할 수 없습니다. {e}"))
        })
    }

    /// 없던 파일이면 아무것도 하지 않는다.
    pub fn delete(&self, name: &str) -> Result<(), Broken> {
        match fs::remove_file(self.path(name)) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(Broken(format!("{name}을 지울 수 없습니다. {e}"))),
            _ => Ok(()),
        }
    }
}

fn parse_key(text: &str) -> Option<[u8; 32]> {
    let mut key = [0; 32];
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    for (i, byte) in key.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(key)
}

pub fn keyed_hash(key: &[u8], parts: &[&str]) -> [u8; 32] {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("길이 제한이 없다");
    parts.iter().for_each(|part| mac.update(part.as_bytes()));
    mac.finalize().into_bytes().into()
}

pub fn random(bytes: &mut [u8]) {
    getrandom::fill(bytes).expect("운영체제 난수를 쓸 수 있어야 한다");
}
