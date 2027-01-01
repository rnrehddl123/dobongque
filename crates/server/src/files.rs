//! 실행 파일에 넣어 둔 웹 화면.

use crate::api::{Reply, compress, reply};
use dobongque_core::ids::hex;
use http_body_util::Full;
use hyper::body::Bytes;
use hyper::header::{CACHE_CONTROL, CONTENT_ENCODING, CONTENT_TYPE, ETAG, HeaderMap, HeaderValue, IF_NONE_MATCH, VARY};
use hyper::{Response, StatusCode};
use sha2::{Digest, Sha256};

macro_rules! web {
    ($($path:literal $kind:literal),+ $(,)?) => {
        [$(($path, $kind, include_bytes!(concat!("../../../web/", $path)).as_slice())),+]
    };
}

const WEB: [(&str, &str, &[u8]); 9] = web![
    "index.html" "text/html; charset=utf-8",
    "app.js" "text/javascript; charset=utf-8",
    "sw.js" "text/javascript; charset=utf-8",
    "theme.js" "text/javascript; charset=utf-8",
    "style.css" "text/css; charset=utf-8",
    "manifest.webmanifest" "application/manifest+json",
    "app-192.png" "image/png",
    "app-512.png" "image/png",
    "app-maskable.png" "image/png",
];

struct File {
    path: &'static str,
    kind: HeaderValue,
    cache: HeaderValue,
    etag: HeaderValue,
    body: Bytes,
    gzip: Option<Bytes>,
}

pub struct Files(Vec<File>);

impl Files {
    pub fn new() -> Self {
        let file = |(path, kind, body): (&'static str, &'static str, &'static [u8])| {
            let image = kind.starts_with("image/");
            // 업데이트한 뒤 휴대폰이 새 HTML에 옛 스크립트를 섞어 쓰지 않도록 매번 확인하게 한다. 그대로면 304로 끝난다.
            let cache = if image { "public, max-age=86400" } else { "no-cache" };
            let etag = format!("W/\"{}\"", hex(&Sha256::digest(body)[..12]));
            File {
                path,
                kind: HeaderValue::from_static(kind),
                cache: HeaderValue::from_static(cache),
                etag: HeaderValue::from_str(&etag).expect("16진수다"),
                gzip: (!image).then(|| compress(body).into()),
                body: Bytes::from_static(body),
            }
        };
        Self(WEB.into_iter().map(file).collect())
    }

    /// `path`는 맨 앞의 /를 뺀 주소다.
    pub fn get(&self, path: &str, headers: &HeaderMap, gzip: bool) -> Reply {
        let path = if path.is_empty() { "index.html" } else { path };
        let Some(file) = self.0.iter().find(|f| f.path == path) else {
            return reply(StatusCode::NOT_FOUND, "text/plain; charset=utf-8", "없는 주소입니다.");
        };
        let known = headers.get_all(IF_NONE_MATCH).iter().filter_map(|v| v.to_str().ok());
        let same = known.flat_map(|v| v.split(',')).any(|tag| {
            let strip = |tag: &str| tag.trim().trim_start_matches("W/").to_owned();
            tag.trim() == "*" || file.etag.to_str().is_ok_and(|own| strip(own) == strip(tag))
        });
        let packed = file.gzip.as_ref().filter(|_| gzip && !same);
        let body = if same { Bytes::new() } else { packed.unwrap_or(&file.body).clone() };
        let mut response = Response::new(Full::new(body));
        if same {
            *response.status_mut() = StatusCode::NOT_MODIFIED;
        }
        let headers = response.headers_mut();
        headers.insert(ETAG, file.etag.clone());
        headers.insert(CACHE_CONTROL, file.cache.clone());
        if !same {
            headers.insert(CONTENT_TYPE, file.kind.clone());
        }
        if file.gzip.is_some() {
            headers.insert(VARY, HeaderValue::from_static("Accept-Encoding"));
        }
        if packed.is_some() {
            headers.insert(CONTENT_ENCODING, HeaderValue::from_static("gzip"));
        }
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 웹_폴더의_파일을_빠짐없이_넣는다() {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../web");
        let mut count = 0;
        for entry in std::fs::read_dir(root).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            assert!(WEB.iter().any(|(path, ..)| *path == name), "{name}이 WEB에 없다");
            count += 1;
        }
        assert_eq!(count, WEB.len());
    }
}
