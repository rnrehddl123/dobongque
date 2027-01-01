//! 구독용으로 공개된 목록에서 리딤코드를 한 시간마다 모은다.
//!
//! 여기에는 읽는 방법만 둔다. 읽을 주소는 서버를 띄우는 사람이 데이터 폴더의 `sources.json`에 적고, 그 파일이 없으면
//! 아무 데도 접속하지 않는다. 적은 주소를 읽기만 하며 계정이나 숙제에 대한 것은 보내지 않는다. 받지 못하면 전에 모은
//! 것을 그대로 둔다. 형식과 주소를 고르는 기준은 docs/SOURCES.md에 있다.

use crate::fields::Fields;
use crate::shelf::Shelf;
use crate::state::Korean;
use crate::vault::Vault;
use crate::worker::{Quit, Worker, outgoing};
use crate::{Broken, lock};
use dobongque_core::address::Address;
use dobongque_core::codes::{RedeemCode, is_code};
use dobongque_core::json::Json;
use dobongque_core::store::decode;
use dobongque_core::time::{HOUR, parse_time};
use dobongque_core::{DateTime, Invalid};
use serde::{Deserialize, Serialize};
use std::io::ErrorKind;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use ureq::config::ConfigBuilder;
use ureq::http::Uri;
use ureq::typestate::AgentScope;

pub const FILE: &str = "sources.json";
const EVERY: Duration = Duration::from_secs(60 * 60);
/// 한 곳을 읽는 데 쓰는 시간
const LIMIT: Duration = Duration::from_secs(20);
const MAX_REPLY: u64 = 2 * 1024 * 1024;
/// 한 곳에서 받는 개수. 목록이 이상해져도 화면이 넘치지 않게 한다.
const MAX_FOUND: usize = 50;
const MAX_REWARDS: usize = 300;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sources {
    codes: Vec<Source>,
}

/// 리딤코드를 읽을 곳 하나.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    /// 코드를 붙일 템플릿의 ID
    preset: String,
    format: Format,
    url: String,
    /// 주소에서 뽑은 이름. 주소에는 받는 사람의 토큰이 들어 있을 수 있어 화면에는 이것만 보인다.
    #[serde(skip)]
    site: String,
}

/// 목록의 형식. 새 형식은 여기에 이름을 더하고 `Format::read`에서 읽는다.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Format {
    Rss,
    Json,
}

/// 파일이 없으면 비어 있다. 잘못 적은 것을 조용히 넘기면 왜 모이지 않는지 알 수 없으므로 서버를 켤 때 알린다.
fn load(vault: &Vault) -> Result<Vec<Source>, Broken> {
    match std::fs::read(vault.path(FILE)) {
        Ok(bytes) => parse(&bytes).map_err(|e| Broken(format!("{FILE}을 확인하세요. {e}"))),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(Broken(format!("{FILE}을 읽을 수 없습니다. {e}"))),
    }
}

fn parse(bytes: &[u8]) -> Result<Vec<Source>, String> {
    let text = decode(bytes).map_err(|e| e.to_string())?;
    let mut sources = serde_json::from_str::<Sources>(&text).map_err(|e| e.to_string())?.codes;
    for i in 0..sources.len() {
        let Source { preset, url, .. } = &sources[i];
        let address = Address::link(url).filter(|address| address.https && url.parse::<Uri>().is_ok());
        let site = address.ok_or_else(|| format!("'{preset}'의 url에는 https 주소를 적으세요."))?.host;
        if sources[..i].iter().any(|other| other.preset == *preset) {
            return Err(format!("'{preset}'이 두 번 있습니다. 템플릿 하나에 한 곳만 적으세요."));
        }
        sources[i].site = site;
    }
    Ok(sources)
}

/// 한 곳을 마지막으로 읽은 결과. 서버를 켠 뒤의 것만 기억한다.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    preset: String,
    site: String,
    /// 마지막으로 제대로 읽었을 때의 코드 수
    count: Option<usize>,
    checked_at: Option<Korean>,
    succeeded_at: Option<Korean>,
    /// 마지막으로 읽었을 때 실패한 까닭. 성공했으면 null
    error: Option<String>,
}

impl Status {
    fn new(source: &Source) -> Self {
        let (preset, site) = (source.preset.clone(), source.site.clone());
        Self { preset, site, count: None, checked_at: None, succeeded_at: None, error: None }
    }

    fn note(&mut self, result: &Result<usize, Broken>, now: DateTime) {
        self.checked_at = Some(Korean(now));
        match result {
            Ok(count) => {
                (self.count, self.succeeded_at, self.error) = (Some(*count), Some(Korean(now)), None);
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }
}

pub struct Collector {
    shelf: Arc<Shelf>,
    sources: Vec<Source>,
    /// `sources`와 순서가 같다.
    status: Mutex<Vec<Status>>,
}

impl Collector {
    /// 더는 읽지 않는 곳에서 모은 코드는 여기서 지운다.
    pub fn open(vault: &Vault, shelf: Arc<Shelf>) -> Result<Self, Broken> {
        let sources = load(vault)?;
        shelf.keep_found(|preset| sources.iter().any(|source| source.preset == preset))?;
        let status = Mutex::new(sources.iter().map(Status::new).collect());
        Ok(Self { shelf, sources, status })
    }

    /// 읽을 곳이 없으면 None.
    pub fn start(self: Arc<Self>) -> Option<Worker> {
        if self.sources.is_empty() {
            return None;
        }
        Worker::spawn("codes", EVERY, move |quit| self.collect(quit))
            .inspect_err(|e| eprintln!("리딤코드를 모을 수 없습니다. {e}"))
            .ok()
    }

    pub fn status(&self) -> Vec<Status> {
        lock(&self.status).clone()
    }

    fn collect(&self, quit: &Quit) {
        let agent = ureq::Agent::new_with_config(config().build());
        for (i, source) in self.sources.iter().enumerate() {
            if quit.asked() {
                return;
            }
            let result = self.read(source, |url| fetch(&agent, url));
            if let Err(e) = &result {
                eprintln!("{}의 리딤코드를 모으지 못했습니다. {e}", source.preset);
            }
            lock(&self.status)[i].note(&result, DateTime::now_in_korea());
        }
    }

    /// 한 곳을 읽어 저장하고 코드의 수를 돌려준다.
    fn read(&self, source: &Source, fetch: impl Fn(&str) -> Result<String, Broken>) -> Result<usize, Broken> {
        let broken = |e: Invalid| Broken(e.0);
        // 붙일 템플릿이 없으면 받지 않는다.
        self.shelf.current().find(&source.preset).map_err(broken)?;
        let (list, now) = (source.format.read(&fetch(&source.url)?).map_err(broken)?, DateTime::now_in_korea());
        let mut codes: Vec<RedeemCode> = Vec::new();
        for code in list.into_iter().filter(|code| code.is_open(now)) {
            if codes.len() < MAX_FOUND && codes.iter().all(|other| other.code != code.code) {
                codes.push(RedeemCode { source: Some(source.site.clone()), ..code });
            }
        }
        let count = codes.len();
        self.shelf.put_found(&source.preset, codes).map(|()| count)
    }
}

fn config() -> ConfigBuilder<AgentScope> {
    outgoing(LIMIT)
}

fn fetch(agent: &ureq::Agent, url: &str) -> Result<String, Broken> {
    let failed = |e| {
        Broken(match e {
            ureq::Error::StatusCode(status) => format!("목록 대신 {status} 응답을 받았습니다."),
            ureq::Error::Timeout(_) => "제때 답하지 않았습니다.".into(),
            ureq::Error::HostNotFound => "주소를 인터넷에서 찾을 수 없습니다.".into(),
            ureq::Error::BodyExceedsLimit(_) => "목록이 너무 큽니다.".into(),
            other => format!("연결할 수 없습니다. {other}"),
        })
    };
    let mut reply = agent.get(url).call().map_err(failed)?;
    // 다른 주소로 보내는 답은 따라가지 않으므로 여기로 온다.
    let status = reply.status().as_u16();
    if status != 200 {
        return Err(failed(ureq::Error::StatusCode(status)));
    }
    reply.body_mut().with_config().limit(MAX_REPLY).read_to_string().map_err(failed)
}

impl Format {
    /// 하나라도 읽지 못하면 전부 실패로 본다. 다른 페이지나 잘린 응답을 코드가 없는 목록으로 보면 있던 코드가 사라진다.
    fn read(self, text: &str) -> Result<Vec<RedeemCode>, Invalid> {
        match self {
            Self::Rss => read_rss(text).ok_or_else(|| Invalid("목록의 형식이 다릅니다.".into())),
            // 관리자가 코드를 적을 때와 같은 항목을 받는다.
            Self::Json => {
                let list = Json::parse(text).map_err(|_| Invalid("JSON 형식을 확인하세요.".into()))?;
                Fields::new(list, &["codes"])?.codes()
            }
        }
    }
}

/// 항목의 guid가 `code:게임:코드`인 RSS 2.0. 분류가 `Unverified`면 미확인이고, 설명이
/// `Rewards: 보상. Source: 출처. Expires Jan 31, 2027, 15:59 UTC.` 모양이면 보상과 기한도 읽는다.
fn read_rss(text: &str) -> Option<Vec<RedeemCode>> {
    if !text.contains("<rss") || !text.trim_end().ends_with("</rss>") {
        return None;
    }
    let items = text.split("<item>").skip(1).map(|item| {
        let item = item.split_once("</item>")?.0;
        let code = tag(item, "guid")?.strip_prefix("code:")?.split_once(':')?.1.to_owned();
        let about = tag(item, "description").unwrap_or_default();
        let rewards = about.strip_prefix("Rewards: ").and_then(|rest| rest.split(". Source:").next());
        // 게임 이름 같은 다른 분류가 앞에 있을 수 있다.
        let mut kinds = item.match_indices("<category").filter_map(|(at, _)| tag(&item[at..], "category"));
        Some(RedeemCode {
            code,
            rewards: rewards.unwrap_or_default().trim().chars().take(MAX_REWARDS).collect(),
            verified: !kinds.any(|kind| kind == "Unverified"),
            added_at: None,
            expires_at: expiry(&about),
            url: None,
            source: None,
        })
    });
    let codes: Vec<_> = items.collect::<Option<_>>()?;
    Some(codes.into_iter().filter(|code| is_code(&code.code)).collect())
}

/// `Expires Jan 31, 2027, 15:59 UTC.`의 때. 다른 모양이면 기한을 모르는 것으로 둔다.
fn expiry(about: &str) -> Option<DateTime> {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let mut words = about.rsplit_once("Expires ")?.1.split([' ', ',']).filter(|word| !word.is_empty());
    let mut next = || words.next();
    let (month, day, year, time, zone) = (next()?, next()?, next()?, next()?, next()?);
    let month = MONTHS.iter().position(|name| *name == month)? as u32 + 1;
    let date = DateTime::from_ymd(year.parse().ok()?, month, day.parse().ok()?)?;
    (zone.trim_end_matches('.') == "UTC").then_some(date.plus(parse_time(time)? + 9 * HOUR))
}

fn tag(item: &str, name: &str) -> Option<String> {
    let rest = &item[item.find(&format!("<{name}"))?..];
    let body = &rest[rest.find('>')? + 1..];
    let body = body[..body.find(&format!("</{name}>"))?].trim();
    // CDATA 안의 글은 적힌 그대로다.
    let raw = body.strip_prefix("<![CDATA[").and_then(|body| body.strip_suffix("]]>"));
    Some(raw.map_or_else(|| unescape(body), |raw| raw.trim().to_owned()))
}

/// `&amp;`와 `&#39;`, `&#x27;`을 글자로 바꾼다. 모르는 것은 그대로 둔다.
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out += &rest[..at];
        rest = &rest[at..];
        let found = rest.split_once(';').and_then(|(name, after)| {
            let c = match &name[1..] {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => ' ',
                name => {
                    let number = name.strip_prefix('#')?;
                    let hex = number.strip_prefix(['x', 'X']);
                    char::from_u32(hex.map_or_else(|| number.parse(), |hex| u32::from_str_radix(hex, 16)).ok()?)?
                }
            };
            Some((c, after))
        });
        match found {
            Some((c, after)) => {
                out.push(c);
                rest = after;
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;
    use dobongque_core::ids::new_id;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn names(codes: &[RedeemCode]) -> Vec<&str> {
        codes.iter().map(|code| code.code.as_str()).collect()
    }

    fn feed(items: &str) -> String {
        format!("<?xml version=\"1.0\"?><rss version=\"2.0\"><channel>{items}</channel></rss>\n")
    }

    fn item(code: &str, kind: &str, about: &str) -> String {
        format!(
            "<item>\n<title>{code}: x</title><guid isPermaLink=\"false\">code:harbor:{code}</guid>{kind}\
             <description>{about}</description></item>"
        )
    }

    #[test]
    fn 읽을_곳을_확인한다() {
        let source = |preset: &str, format: &str, url: &str| {
            format!(r#"{{"preset":"{preset}","format":"{format}","url":"{url}"}}"#)
        };
        let read = |list: &[String]| parse(format!(r#"{{"codes":[{}]}}"#, list.join(",")).as_bytes());
        let good = source("harbor", "rss", "https://Example.com:8443/harbor.xml?key=secret");
        let sources = read(&[good.clone(), source("galaxy", "json", "https://example.com/galaxy.json")]).unwrap();
        assert_eq!(
            sources.iter().map(|source| source.site.as_str()).collect::<Vec<_>>(),
            ["Example.com", "example.com"]
        );
        assert!(!dobongque_core::json::to_wire(&Status::new(&sources[0])).contains("secret"), "주소의 토큰은 감춘다");
        assert!(read(&[]).unwrap().is_empty());
        // Windows PowerShell이 붙이는 표시(BOM)도 읽는다.
        assert_eq!(parse(format!("\u{FEFF}{{\"codes\":[{good}]}}").as_bytes()).unwrap().len(), 1);
        for (list, message) in [
            (vec![source("harbor", "rss", "http://example.com/a.xml")], "'harbor'의 url"),
            (vec![source("harbor", "rss", "https://user:pw@example.com/a.xml")], "'harbor'의 url"),
            (vec![source("harbor", "rss", "https://example.com/a b.xml")], "'harbor'의 url"),
            (vec![source("harbor", "html", "https://example.com/a")], "html"),
            (vec![good.clone(), good.clone()], "두 번"),
            (vec![r#"{"preset":"harbor","url":"https://example.com/a"}"#.into()], "format"),
            (vec![good.replace("preset", "game")], "game"),
        ] {
            let error = read(&list).unwrap_err();
            assert!(error.contains(message) && !error.contains("pw"), "{error}");
        }
        assert!(parse(b"{}").is_err() && parse(br#"{"codes":[],"events":[]}"#).is_err() && parse(b"").is_err());
    }

    #[test]
    fn 다른_주소로_보내도_따라가지_않는다() {
        let (outside, inside) = (TcpListener::bind("127.0.0.1:0").unwrap(), TcpListener::bind("127.0.0.1:0").unwrap());
        let url = format!("http://{}/feed.xml", outside.local_addr().unwrap());
        let target = format!("http://{}/admin", inside.local_addr().unwrap());
        let answers = [format!("302 Found\r\nLocation: {target}"), "404 Not Found".into(), "200 OK".into()];
        let server = std::thread::spawn(move || {
            for answer in answers {
                let mut stream = outside.accept().unwrap().0;
                let _ = stream.read(&mut [0; 4096]).unwrap();
                let reply = format!("HTTP/1.1 {answer}\r\nConnection: close\r\nContent-Length: 6\r\n\r\n<rss/>");
                stream.write_all(reply.as_bytes()).unwrap();
            }
        });
        // 시험용 서버에는 인증서가 없으므로 HTTPS만 받는 설정만 끈다.
        let agent = ureq::Agent::new_with_config(config().https_only(false).build());
        for status in ["302", "404"] {
            assert_eq!(fetch(&agent, &url).unwrap_err().0, format!("목록 대신 {status} 응답을 받았습니다."));
        }
        assert_eq!(fetch(&agent, &url).unwrap(), "<rss/>");
        server.join().unwrap();
        inside.set_nonblocking(true).unwrap();
        assert!(inside.accept().is_err(), "내부 주소에 접속했다");
        let strict = ureq::Agent::new_with_config(config().build());
        assert!(fetch(&strict, &target).is_err() && inside.accept().is_err(), "HTTPS가 아니면 읽지 않는다");
    }

    #[test]
    fn 구독용_RSS를_읽는다() {
        let doubted = "<category>Unverified</category>";
        let one =
            item("BLACKBIRD", doubted, "Rewards: Sailor&apos;s Hat &#215;1. Source: List. No expiry date announced.");
        let two = item("GIFT", "", "Rewards: Gem ×150. Source: Official. Expires Jan 31, 2027, 15:59 UTC.");
        let bare = item("BARE", "<category>Verified</category>", "<![CDATA[A &amp; B]]>");
        let mixed = item("MIXED", &format!("<category domain=\"x\">Harbor</category>{doubted}"), "");
        assert!(!read_rss(&feed(&mixed)).unwrap()[0].verified, "분류가 여럿이어도 미확인을 찾는다");
        let codes = read_rss(&feed(&(one + &two + &bare + &item("A B", "", "")))).unwrap();
        assert_eq!(names(&codes), ["BLACKBIRD", "GIFT", "BARE"], "코드가 될 수 없는 것은 뺀다");
        assert_eq!(
            (codes[0].rewards.as_str(), codes[0].verified, codes[0].expires_at),
            ("Sailor's Hat ×1", false, None)
        );
        let ends = DateTime::day(2027, 2, 1).plus(parse_time("0:59").unwrap());
        assert_eq!((codes[1].rewards.as_str(), codes[1].verified, codes[1].expires_at), ("Gem ×150", true, Some(ends)));
        assert_eq!((codes[2].rewards.as_str(), codes[2].verified), ("", true));
        let long = read_rss(&feed(&item("LONG", "", &format!("Rewards: {}. Source: x", "가".repeat(400))))).unwrap();
        dobongque_core::codes::check(&long).unwrap();
        assert!(read_rss(&feed("")).unwrap().is_empty(), "코드가 없는 것은 오류가 아니다");
        for broken in [
            "",
            "<html></html>",
            "<rss><channel><item>",
            &feed("<item><guid>other</guid></item>"),
            &feed("<item><title>x</title></item>"),
            &feed("<item><guid>code:harbor:A</guid>"),
        ] {
            assert!(read_rss(broken).is_none(), "{broken}");
        }
        for odd in ["Expires soon.", "Expires Jan 32, 2027, 15:59 UTC.", "Expires Jan 31, 2027, 15:59 PST.", "Expires "]
        {
            assert_eq!(expiry(odd), None, "{odd}");
        }
        assert_eq!(
            unescape("&lt;a&gt; &#x27;b&#39; &amp;lt; &nope; & &#xD800; c;"),
            "<a> 'b' &lt; &nope; & &#xD800; c;"
        );
    }

    #[test]
    fn 직접_관리하는_JSON을_읽는다() {
        let text = r#"{"codes":[{"code":"GIFT2026","rewards":"젬 ×100","expires":"2026-12-31"},
            {"code":"RUMOR","verified":false,"url":"https://example.com/redeem"}]}"#;
        let codes = Format::Json.read(text).unwrap();
        assert_eq!(names(&codes), ["GIFT2026", "RUMOR"]);
        assert_eq!(codes[0].expires_at, Some(DateTime::day(2027, 1, 1)), "적은 날까지 쓸 수 있다");
        assert!(codes[0].verified && !codes[1].verified && codes[1].url.is_some());
        assert!(Format::Json.read(r#"{"codes":[]}"#).unwrap().is_empty());
        for broken in [
            "<html>",
            "[]",
            "{}",
            r#"{"codes":{}}"#,
            r#"{"codes":[{"code":"A B"}]}"#,
            r#"{"codes":[{"code":"A","status":"OK"}]}"#,
            r#"{"codes":[],"next":1}"#,
        ] {
            assert!(Format::Json.read(broken).is_err(), "{broken}");
        }
    }

    #[test]
    fn 실패하면_전에_모은_것을_두고_뺀_곳의_것은_지운다() {
        let folder = std::env::temp_dir().join(format!("dobongque-collect-{}", new_id()));
        let vault = Arc::new(Vault::open(folder.clone(), Some(&(new_id() + &new_id()))).unwrap());
        let write = |list: &str| std::fs::write(vault.path(FILE), format!(r#"{{"codes":[{list}]}}"#)).unwrap();
        let source = |preset: &str| {
            format!(r#"{{"preset":"{preset}","format":"rss","url":"https://example.com/{preset}.xml"}}"#)
        };
        let open = || {
            let shelf = Arc::new(Shelf::open(vault.clone()).unwrap());
            Collector::open(&vault, shelf).unwrap()
        };
        let shown = |collector: &Collector| {
            collector
                .shelf
                .current()
                .find("harbor")
                .unwrap()
                .codes
                .iter()
                .map(|code| code.code.clone())
                .collect::<Vec<_>>()
        };
        assert!(Arc::new(open()).start().is_none(), "파일이 없으면 모으지 않는다");

        write(&[source("harbor"), source("none")].join(","));
        let collector = open();
        let answer = |text: String| move |_: &str| Ok(text.clone());
        let ended = item("OLD", "", "Expires Jan 1, 2020, 00:00 UTC.");
        let list = feed(&(item("A", "", "") + &item("B", "", "") + &item("A", "", "") + &ended));
        assert_eq!(collector.read(&collector.sources[0], answer(list)).unwrap(), 2, "지난 것과 겹친 것은 세지 않는다");
        assert_eq!(shown(&collector), ["A", "B"]);
        let first = collector.shelf.current().find("harbor").unwrap().codes[0].clone();
        assert!(first.source.as_deref() == Some("example.com") && first.added_at.is_some());
        for result in [
            collector.read(&collector.sources[0], |_| Err(Broken("끊김".into()))),
            collector.read(&collector.sources[0], answer("<html></html>".into())),
        ] {
            assert!(result.is_err() && shown(&collector) == ["A", "B"]);
        }
        let missing = collector.read(&collector.sources[1], |_| panic!("템플릿이 없으면 받지 않는다"));
        assert!(missing.unwrap_err().0.contains("'none'"));
        let many: String = (0..MAX_FOUND + 5).map(|i| item(&format!("C{i}"), "", "")).collect();
        assert_eq!(collector.read(&collector.sources[0], answer(feed(&many))).unwrap(), MAX_FOUND);

        // 다시 켜도 남아 있고, 목록에서 뺀 뒤 켜면 사라진다.
        assert_eq!(shown(&open()).len(), MAX_FOUND);
        write(&source("galaxy"));
        assert!(shown(&open()).is_empty());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn 읽은_곳마다_마지막_결과를_기억한다() {
        let source =
            &parse(br#"{"codes":[{"preset":"harbor","format":"rss","url":"https://example.com/a"}]}"#).unwrap()[0];
        let mut status = Status::new(source);
        let text = |status: &Status| dobongque_core::json::to_wire(status);
        let blank =
            r#"{"preset":"harbor","site":"example.com","count":null,"checkedAt":null,"succeededAt":null,"error":null}"#;
        assert_eq!(text(&status), blank);
        let (first, later) = (DateTime::day(2026, 12, 1), DateTime::day(2026, 12, 2));
        status.note(&Ok(3), first);
        status.note(&Err(Broken("끊김".into())), later);
        let last = r#""count":3,"checkedAt":"2026-12-02T00:00:00+09:00","succeededAt":"2026-12-01T00:00:00+09:00","error":"끊김"}"#;
        assert!(text(&status).ends_with(last), "{}", text(&status));
        status.note(&Ok(0), later);
        assert!(status.error.is_none() && status.count == Some(0));
    }
}
