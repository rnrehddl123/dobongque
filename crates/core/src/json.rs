//! 이전(.NET) 버전과 주고받는 JSON의 모양.

use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::{Serialize, Serializer};
use serde_json::ser::{CompactFormatter, Formatter, PrettyFormatter};
use std::io::{self, Write};

/// 항목의 순서와 중복을 그대로 간직하는 값. 모르는 항목이나 겹친 항목을 조용히 버리지 않고 거부할 때 쓴다.
#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Number(serde_json::Number),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    pub fn parse(text: &str) -> serde_json::Result<Self> {
        serde_json::from_str(text)
    }

    /// 32비트 정수로 적힌 숫자.
    pub fn as_i32(&self) -> Option<i32> {
        match self {
            Self::Number(n) => n.as_i64()?.try_into().ok(),
            _ => None,
        }
    }
}

impl Serialize for Json {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Null => serializer.serialize_unit(),
            Self::Bool(v) => serializer.serialize_bool(*v),
            Self::Number(v) => v.serialize(serializer),
            Self::String(v) => serializer.serialize_str(v),
            Self::Array(items) => serializer.collect_seq(items),
            Self::Object(fields) => serializer.collect_map(fields.iter().map(|(name, value)| (name, value))),
        }
    }
}

impl<'de> Deserialize<'de> for Json {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Any;
        impl<'de> Visitor<'de> for Any {
            type Value = Json;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("JSON")
            }
            fn visit_unit<E>(self) -> Result<Json, E> {
                Ok(Json::Null)
            }
            fn visit_bool<E>(self, v: bool) -> Result<Json, E> {
                Ok(Json::Bool(v))
            }
            fn visit_i64<E>(self, v: i64) -> Result<Json, E> {
                Ok(Json::Number(v.into()))
            }
            fn visit_u64<E>(self, v: u64) -> Result<Json, E> {
                Ok(Json::Number(v.into()))
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Json, E> {
                let number = serde_json::Number::from_f64(v).ok_or_else(|| E::custom("유한한 숫자가 아닙니다"))?;
                Ok(Json::Number(number))
            }
            fn visit_str<E>(self, v: &str) -> Result<Json, E> {
                Ok(Json::String(v.to_owned()))
            }
            fn visit_string<E>(self, v: String) -> Result<Json, E> {
                Ok(Json::String(v))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Json, A::Error> {
                let mut items = Vec::new();
                while let Some(item) = seq.next_element()? {
                    items.push(item);
                }
                Ok(Json::Array(items))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Json, A::Error> {
                let mut fields = Vec::new();
                while let Some(field) = map.next_entry()? {
                    fields.push(field);
                }
                Ok(Json::Object(fields))
            }
        }
        deserializer.deserialize_any(Any)
    }
}

/// 저장 파일의 모양: 두 칸 들여쓰기, CRLF, 한글은 그대로.
pub fn to_file_text<T: Serialize>(value: &T) -> String {
    write(value, File(PrettyFormatter::with_indent(b"  ")))
}

/// 동기화와 API의 모양: 한 줄, 이름은 소문자로 시작.
pub fn to_wire<T: Serialize>(value: &T) -> String {
    write(value, Wire { key: false, ascii: false })
}

/// `to_wire`와 같지만 한글 등을 \uXXXX로 적는다. PowerShell 5의 파이프는 시스템 코드 페이지를 쓸 수 있다.
pub fn to_ascii_wire<T: Serialize>(value: &T) -> String {
    write(value, Wire { key: false, ascii: true })
}

fn write<T: Serialize, F: Formatter>(value: &T, formatter: F) -> String {
    let mut out = Vec::new();
    let mut serializer = serde_json::Serializer::with_formatter(&mut out, formatter);
    value.serialize(&mut serializer).expect("메모리에 쓰는 JSON은 실패하지 않는다");
    String::from_utf8(out).expect("JSON은 UTF-8이다")
}

/// 줄 끝만 CRLF로 바꾼 들여쓰기.
struct File(PrettyFormatter<'static>);

/// 들여쓰기 서식이 쓰는 줄바꿈 앞에 CR을 끼운다. 문자열 안의 줄바꿈은 \n으로 이스케이프되어 여기로 오지 않는다.
struct Crlf<'a, W: ?Sized>(&'a mut W);

impl<W: ?Sized + Write> Write for Crlf<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        for (i, part) in bytes.split(|b| *b == b'\n').enumerate() {
            if i > 0 {
                self.0.write_all(b"\r\n")?;
            }
            self.0.write_all(part)?;
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl Formatter for File {
    fn begin_array<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.begin_array(w)
    }
    fn end_array<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.end_array(&mut Crlf(w))
    }
    fn begin_array_value<W: ?Sized + Write>(&mut self, w: &mut W, first: bool) -> io::Result<()> {
        self.0.begin_array_value(&mut Crlf(w), first)
    }
    fn end_array_value<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.end_array_value(w)
    }
    fn begin_object<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.begin_object(w)
    }
    fn end_object<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.end_object(&mut Crlf(w))
    }
    fn begin_object_key<W: ?Sized + Write>(&mut self, w: &mut W, first: bool) -> io::Result<()> {
        self.0.begin_object_key(&mut Crlf(w), first)
    }
    fn begin_object_value<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.begin_object_value(w)
    }
    fn end_object_value<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.end_object_value(w)
    }
}

struct Wire {
    key: bool,
    ascii: bool,
}

impl Formatter for Wire {
    fn begin_object_key<W: ?Sized + Write>(&mut self, w: &mut W, first: bool) -> io::Result<()> {
        self.key = true;
        CompactFormatter.begin_object_key(w, first)
    }

    fn end_object_key<W: ?Sized + Write>(&mut self, _: &mut W) -> io::Result<()> {
        self.key = false;
        Ok(())
    }

    fn write_string_fragment<W: ?Sized + Write>(&mut self, w: &mut W, mut text: &str) -> io::Result<()> {
        if std::mem::take(&mut self.key)
            && let Some(first) = text.bytes().next().filter(u8::is_ascii_uppercase)
        {
            w.write_all(&[first.to_ascii_lowercase()])?;
            text = &text[1..];
        }
        if !self.ascii || text.is_ascii() {
            return w.write_all(text.as_bytes());
        }
        let mut units = [0; 2];
        for c in text.chars() {
            if c.is_ascii() {
                w.write_all(&[c as u8])?;
            } else {
                for unit in c.encode_utf16(&mut units) {
                    write!(w, "\\u{unit:04X}")?;
                }
            }
        }
        Ok(())
    }
}

/// 소수부가 없는 좌표는 이전 버전처럼 정수로 적는다.
pub(crate) fn number<S: Serializer>(value: &Option<f64>, serializer: S) -> Result<S::Ok, S::Error> {
    match value {
        None => serializer.serialize_none(),
        Some(v) if v.fract() == 0.0 && v.abs() < 1e15 => serializer.serialize_i64(*v as i64),
        Some(v) => serializer.serialize_f64(*v),
    }
}

/// null도 빈 문자열로 읽는다.
pub(crate) fn text<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(deserializer)?.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Serialize)]
    #[serde(rename_all = "PascalCase")]
    struct Sample {
        name: &'static str,
        #[serde(serialize_with = "number")]
        left: Option<f64>,
        #[serde(serialize_with = "number")]
        top: Option<f64>,
        #[serde(serialize_with = "number")]
        none: Option<f64>,
        empty: [u8; 0],
        list: [u8; 2],
    }

    #[test]
    fn 이전_버전과_같은_모양으로_쓴다() {
        let sample =
            Sample { name: "한\n글\"<&+'", left: Some(-3.5), top: Some(20.0), none: None, empty: [], list: [1, 2] };
        assert_eq!(
            to_file_text(&sample),
            "{\r\n  \"Name\": \"한\\n글\\\"<&+'\",\r\n  \"Left\": -3.5,\r\n  \"Top\": 20,\r\n  \"None\": null,\r\n  \
             \"Empty\": [],\r\n  \"List\": [\r\n    1,\r\n    2\r\n  ]\r\n}"
        );
        assert_eq!(
            to_wire(&sample),
            r#"{"name":"한\n글\"<&+'","left":-3.5,"top":20,"none":null,"empty":[],"list":[1,2]}"#
        );
        assert_eq!(to_ascii_wire(&["한😀a"]), r#"["\uD55C\uD83D\uDE00a"]"#);
    }

    #[test]
    fn 중복과_순서를_간직한다() {
        let text = r#"{"b":1,"a":[true,null,"x"],"b":2.5}"#;
        let json = Json::parse(text).unwrap();
        assert_eq!(to_wire(&json), text);
        let Json::Object(fields) = json else { panic!() };
        assert_eq!(fields.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["b", "a", "b"]);
        assert_eq!(fields[0].1.as_i32(), Some(1));
        assert_eq!(fields[2].1.as_i32(), None);
        assert!(Json::parse(&"[".repeat(1000)).is_err());
    }
}
