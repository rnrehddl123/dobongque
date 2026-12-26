//! 숙제에 남기는 노트와 그 안에 적은 링크.

use crate::address::Address;

/// 노트의 최대 길이 (UTF-16 단위, 웹 입력 칸과 같은 셈)
pub const MAX_NOTE: usize = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Link<'a> {
    pub url: &'a str,
    pub youtube: bool,
}

/// 저장하는 모양: 앞뒤 빈칸과 줄바꿈 말고 다른 제어 문자를 뺀다. 남는 것이 없으면 None.
pub fn clean(note: &str) -> Option<String> {
    let note: String = note.replace("\r\n", "\n").chars().filter(|c| *c == '\n' || !c.is_control()).collect();
    Some(note.trim().to_owned()).filter(|note| !note.is_empty())
}

/// 글에 섞어 적은 웹 주소. 빈칸, 따옴표, 꺾쇠에서 끝나고 뒤에 붙은 문장 부호는 뺀다 (웹의 noteLinks와 같은 규칙).
pub fn links(note: &str) -> Vec<Link<'_>> {
    let mut found: Vec<Link> = Vec::new();
    let mut rest = note;
    while let Some(start) = next_scheme(rest) {
        rest = &rest[start..];
        let end = rest.find(|c: char| c.is_whitespace() || c.is_control() || "<>\"".contains(c)).unwrap_or(rest.len());
        let (text, after) = rest.split_at(end);
        rest = after;
        // 유튜브 주소에는 한글이 없으므로 "https://youtu.be/abc를 보기"처럼 붙여 적어도 알아본다.
        let latin = &text[..text.find(|c: char| !c.is_ascii()).unwrap_or(text.len())];
        let youtube = is_youtube(latin);
        let url = trim_end(if youtube { latin } else { text });
        if Address::link(url).is_some() && found.iter().all(|link| link.url != url) {
            found.push(Link { url, youtube });
        }
    }
    found
}

/// 영상 링크 칸이 없을 때 노트에 적은 것을 나눈다: 유튜브 주소만 있는 첫 줄을 빼고 나머지를 노트로 남긴다.
/// 글에 섞어 적은 주소는 그대로 둔다 (웹의 splitVideo와 같은 규칙).
pub fn split_video(note: &str) -> (Option<&str>, String) {
    let alone = |line: &&str| links(line).first().is_some_and(|link| link.youtube && link.url == line.trim());
    let Some(at) = note.lines().position(|line| alone(&line)) else { return (None, note.to_owned()) };
    let rest: Vec<_> = note.lines().enumerate().filter(|(i, _)| *i != at).map(|(_, line)| line).collect();
    (note.lines().nth(at).map(str::trim), rest.join("\n").trim().to_owned())
}

fn next_scheme(text: &str) -> Option<usize> {
    let starts = |i: &usize| {
        let head = |scheme: &str| text.get(*i..i + scheme.len()).is_some_and(|t| t.eq_ignore_ascii_case(scheme));
        head("https://") || head("http://")
    };
    text.char_indices().map(|(i, _)| i).find(starts)
}

/// 문장 끝의 부호와, 여는 짝이 없는 닫는 괄호를 뺀다.
fn trim_end(mut url: &str) -> &str {
    while let Some(last) = url.chars().last() {
        let extra = match last {
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '…' | '。' | '、' => true,
            ')' => !url.contains('('),
            ']' => !url.contains('['),
            _ => false,
        };
        if !extra {
            break;
        }
        url = &url[..url.len() - last.len_utf8()];
    }
    url
}

fn is_youtube(url: &str) -> bool {
    let Some(host) = Address::link(url).map(|address| address.host.to_ascii_lowercase()) else { return false };
    ["youtube.com", "youtu.be"]
        .iter()
        .any(|site| host.strip_suffix(site).is_some_and(|sub| sub.is_empty() || sub.ends_with('.')))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 노트를_다듬는다() {
        assert_eq!(clean(" 첫 줄\r\n\u{0}둘째 줄\n ").as_deref(), Some("첫 줄\n둘째 줄"));
        assert_eq!((clean(""), clean(" \n ")), (None, None));
    }

    /// 웹의 `splitVideo`도 같은 표로 맞춘다.
    #[test]
    fn 노트에서_영상_링크를_나눈다() {
        for (note, video, rest) in [
            ("https://youtu.be/a", Some("https://youtu.be/a"), ""),
            ("2페이즈 주의\n https://youtu.be/a \n회피", Some("https://youtu.be/a"), "2페이즈 주의\n회피"),
            ("https://youtu.be/a\nhttps://youtu.be/b", Some("https://youtu.be/a"), "https://youtu.be/b"),
            ("공략 https://youtu.be/a 참고", None, "공략 https://youtu.be/a 참고"),
            ("https://a.b/c", None, "https://a.b/c"),
            ("", None, ""),
        ] {
            assert_eq!(split_video(note), (video, rest.to_owned()), "{note}");
        }
    }

    /// 웹의 `noteLinks`도 같은 표로 맞춘다.
    #[test]
    fn 글에서_링크를_찾는다() {
        assert!(links("https://youtube.com@example.org/ https://user:pass@host/").is_empty());
        let found = |text| links(text).into_iter().map(|link| (link.url, link.youtube)).collect::<Vec<_>>();
        for (text, url, youtube) in [
            ("https://www.youtube.com/watch?v=abc&t=30s", "https://www.youtube.com/watch?v=abc&t=30s", true),
            ("공략 https://youtu.be/a-B_1?si=x 참고", "https://youtu.be/a-B_1?si=x", true),
            ("https://youtu.be/abc를 보기", "https://youtu.be/abc", true),
            ("(https://m.youtube.com/shorts/abc)", "https://m.youtube.com/shorts/abc", true),
            ("HTTPS://YouTube.com/@name.", "HTTPS://YouTube.com/@name", true),
            ("https://notyoutube.com/a", "https://notyoutube.com/a", false),
            ("https://youtube.com.example.com/a", "https://youtube.com.example.com/a", false),
            ("https://a.b/위키_(게임), 보기", "https://a.b/위키_(게임)", false),
            ("[http://a.b/c]", "http://a.b/c", false),
        ] {
            assert_eq!(found(text), [(url, youtube)], "{text}");
        }
        assert_eq!(
            found("https://a.b/1\nhttps://youtu.be/2 https://a.b/1"),
            [("https://a.b/1", false), ("https://youtu.be/2", true)],
            "같은 주소는 한 번만"
        );
        for text in ["", "주소 없음", "javascript://a", "http://", "https:// a", "ftp://a.b/c", "youtu.be/abc"] {
            assert!(links(text).is_empty(), "{text}");
        }
    }
}
