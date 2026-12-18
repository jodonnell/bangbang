//! A small JSON reader for the game's own files: the frame stream's lines (`frame_stream`, read
//! back by `drops`) and the soak's flag file (`soak`). No dependencies. It reads standard JSON
//! (objects, arrays, strings with escapes, numbers, `true`, `false`, `null`) and keeps an object's
//! keys in their order. Not for untrusted or huge input: it nests by recursion, up to
//! [`MAX_DEPTH`] levels.

/// The deepest nesting read; deeper input is an error.
pub const MAX_DEPTH: usize = 32;

/// A JSON value.
#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    /// Key and value pairs in the order read.
    Obj(Vec<(String, Json)>),
}

impl Json {
    /// Reads `text` as one JSON value, surrounding whitespace allowed.
    ///
    /// # Errors
    /// What is wrong and where (a byte offset), for anything that is not exactly one JSON value.
    pub fn parse(text: &str) -> Result<Json, String> {
        let mut reader = Reader {
            bytes: text.as_bytes(),
            at: 0,
        };
        let value = reader.value(0)?;
        reader.space();
        if reader.at != reader.bytes.len() {
            return Err(format!("trailing text at byte {}", reader.at));
        }
        Ok(value)
    }

    /// The value at `key` of an object (the first, if repeated); `None` for a missing key or a
    /// value that is not an object.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(pairs) => pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// The number, if this is one.
    #[must_use]
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Json::Num(n) => Some(*n),
            _ => None,
        }
    }

    /// The number as an integer, if this is a whole number that fits an `i64`.
    #[must_use]
    pub fn as_i64(&self) -> Option<i64> {
        let n = self.as_f64()?;
        // Whole and within ±2^63, so the cast is exact.
        #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
        let whole = (n.fract() == 0.0 && n.abs() < 9.2e18).then_some(n as i64);
        whole
    }

    /// The string, if this is one.
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }

    /// The items, if this is an array.
    #[must_use]
    pub fn as_array(&self) -> Option<&[Json]> {
        match self {
            Json::Arr(items) => Some(items),
            _ => None,
        }
    }

    /// The flag, if this is `true` or `false`.
    #[must_use]
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Json::Bool(b) => Some(*b),
            _ => None,
        }
    }
}

/// Appends `s` to `out` as a JSON string, quotes included.
pub fn write_str(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 => {
                use std::fmt::Write as _;
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn space(&mut self) {
        while matches!(self.bytes.get(self.at), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn error<T>(&self, what: &str) -> Result<T, String> {
        Err(format!("{what} at byte {}", self.at))
    }

    fn value(&mut self, depth: usize) -> Result<Json, String> {
        if depth >= MAX_DEPTH {
            return self.error("nested too deep");
        }
        self.space();
        match self.bytes.get(self.at) {
            Some(b'{') => self.object(depth),
            Some(b'[') => self.array(depth),
            Some(b'"') => self.string().map(Json::Str),
            Some(b't') => self.word("true", Json::Bool(true)),
            Some(b'f') => self.word("false", Json::Bool(false)),
            Some(b'n') => self.word("null", Json::Null),
            Some(b'-' | b'0'..=b'9') => self.number(),
            Some(_) => self.error("unexpected character"),
            None => self.error("unexpected end"),
        }
    }

    fn word(&mut self, word: &str, value: Json) -> Result<Json, String> {
        if self.bytes[self.at..].starts_with(word.as_bytes()) {
            self.at += word.len();
            Ok(value)
        } else {
            self.error("unknown word")
        }
    }

    fn number(&mut self) -> Result<Json, String> {
        let start = self.at;
        while matches!(
            self.bytes.get(self.at),
            Some(b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')
        ) {
            self.at += 1;
        }
        let text = std::str::from_utf8(&self.bytes[start..self.at]).unwrap_or("");
        // Rust's float syntax is looser than JSON's in a few places ("1.", ".5", "+1"); refuse those.
        let digits_around_dot = text.split_once('.').is_none_or(|(a, b)| {
            a.ends_with(|c: char| c.is_ascii_digit()) && b.starts_with(|c: char| c.is_ascii_digit())
        });
        match text.parse::<f64>() {
            Ok(n) if n.is_finite() && !text.starts_with('+') && digits_around_dot => {
                Ok(Json::Num(n))
            }
            _ => {
                self.at = start;
                self.error("bad number")
            }
        }
    }

    fn string(&mut self) -> Result<String, String> {
        self.at += 1; // the opening quote
        let mut out = String::new();
        loop {
            let start = self.at;
            while !matches!(self.bytes.get(self.at), Some(b'"' | b'\\') | None) {
                if self.bytes[self.at] < 0x20 {
                    return self.error("control character in a string");
                }
                self.at += 1;
            }
            // Splits only at ASCII bytes, so each slice is valid UTF-8 (the input is a &str).
            out.push_str(std::str::from_utf8(&self.bytes[start..self.at]).unwrap_or(""));
            match self.bytes.get(self.at) {
                Some(b'"') => {
                    self.at += 1;
                    return Ok(out);
                }
                Some(b'\\') => {
                    self.at += 1;
                    let c = match self.bytes.get(self.at) {
                        Some(b'"') => '"',
                        Some(b'\\') => '\\',
                        Some(b'/') => '/',
                        Some(b'b') => '\u{8}',
                        Some(b'f') => '\u{c}',
                        Some(b'n') => '\n',
                        Some(b'r') => '\r',
                        Some(b't') => '\t',
                        Some(b'u') => {
                            let Some(hex) = self
                                .bytes
                                .get(self.at + 1..self.at + 5)
                                .filter(|h| h.iter().all(u8::is_ascii_hexdigit))
                            else {
                                return self.error("bad \\u escape");
                            };
                            let code = hex.iter().fold(0u32, |n, &d| {
                                n * 16 + char::from(d).to_digit(16).unwrap_or(0)
                            });
                            self.at += 4;
                            // Surrogate pairs are not joined: the game writes none.
                            char::from_u32(code).unwrap_or('\u{fffd}')
                        }
                        _ => return self.error("bad escape"),
                    };
                    self.at += 1;
                    out.push(c);
                }
                _ => return self.error("unterminated string"),
            }
        }
    }

    fn array(&mut self, depth: usize) -> Result<Json, String> {
        self.at += 1;
        let mut items = Vec::new();
        self.space();
        if self.bytes.get(self.at) == Some(&b']') {
            self.at += 1;
            return Ok(Json::Arr(items));
        }
        loop {
            items.push(self.value(depth + 1)?);
            self.space();
            match self.bytes.get(self.at) {
                Some(b',') => self.at += 1,
                Some(b']') => {
                    self.at += 1;
                    return Ok(Json::Arr(items));
                }
                _ => return self.error("expected , or ]"),
            }
        }
    }

    fn object(&mut self, depth: usize) -> Result<Json, String> {
        self.at += 1;
        let mut pairs = Vec::new();
        self.space();
        if self.bytes.get(self.at) == Some(&b'}') {
            self.at += 1;
            return Ok(Json::Obj(pairs));
        }
        loop {
            self.space();
            if self.bytes.get(self.at) != Some(&b'"') {
                return self.error("expected a key");
            }
            let key = self.string()?;
            self.space();
            if self.bytes.get(self.at) != Some(&b':') {
                return self.error("expected :");
            }
            self.at += 1;
            pairs.push((key, self.value(depth + 1)?));
            self.space();
            match self.bytes.get(self.at) {
                Some(b',') => self.at += 1,
                Some(b'}') => {
                    self.at += 1;
                    return Ok(Json::Obj(pairs));
                }
                _ => return self.error("expected , or }"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_stream_row() {
        let row = Json::parse(r#" {"f":12,"pd":-8333,"st":1,"x":[1, 2.5e1],"ok":true,"n":null} "#)
            .unwrap();
        assert_eq!(row.get("f").and_then(Json::as_i64), Some(12));
        assert_eq!(row.get("pd").and_then(Json::as_i64), Some(-8333));
        let x = row.get("x").and_then(Json::as_array).unwrap();
        assert_eq!(x, &[Json::Num(1.0), Json::Num(25.0)]);
        assert_eq!(row.get("ok").and_then(Json::as_bool), Some(true));
        assert_eq!(row.get("n"), Some(&Json::Null));
        assert_eq!(row.get("missing"), None);
    }

    #[test]
    fn reads_strings_with_escapes() {
        let s = Json::parse(r#""a\"b\\c\n\u0041\/""#).unwrap();
        assert_eq!(s.as_str(), Some("a\"b\\c\nA/"));
        assert_eq!(
            Json::parse(r#""Quest 3 – é""#).unwrap().as_str(),
            Some("Quest 3 – é")
        );
    }

    #[test]
    fn writes_strings_it_reads_back() {
        let mut out = String::new();
        write_str(&mut out, "a\"b\\c\nd\u{1}é");
        assert_eq!(out, r#""a\"b\\c\nd\u0001é""#);
        assert_eq!(
            Json::parse(&out).unwrap().as_str(),
            Some("a\"b\\c\nd\u{1}é")
        );
    }

    #[test]
    fn refuses_what_is_not_one_value() {
        for bad in [
            "",
            "{",
            "{\"a\":1",
            "{\"a\" 1}",
            "[1,]",
            "{\"a\":1}x",
            "tru",
            "1.",
            ".5",
            "+1",
            "\"open",
            "{1:2}",
            "[1 2]",
            "nan",
        ] {
            assert!(Json::parse(bad).is_err(), "accepted {bad:?}");
        }
        let deep = "[".repeat(MAX_DEPTH + 1) + &"]".repeat(MAX_DEPTH + 1);
        assert!(Json::parse(&deep).is_err(), "too deep");
    }

    #[test]
    fn refuses_a_cut_or_bad_unicode_escape() {
        for bad in [
            "\"\\u12",
            "{\"a\":\"\\u",
            "\"\\u00",
            "\"\\u+041\"",
            "\"\\u00g1\"",
            "\"\\u",
        ] {
            assert!(Json::parse(bad).is_err(), "accepted {bad:?}");
        }
        assert_eq!(Json::parse("\"\\u00e9\"").unwrap().as_str(), Some("é"));
    }

    /// Every prefix of every fixture line (a stream cut anywhere) parses or errs, never panics.
    #[test]
    fn every_cut_of_the_fixture_is_an_error_not_a_panic() {
        let fixture = include_str!("../../../tests/fixtures/drops_stream.jsonl");
        let extra = r#"{"s":"a\u00e9\"b\\c\n","n":[-1.5e3,true,null,{}]}"#;
        for line in fixture.lines().chain([extra]) {
            for end in 0..=line.len() {
                if line.is_char_boundary(end) {
                    let _ = Json::parse(&line[..end]);
                }
            }
            assert!(
                Json::parse(line).is_ok() || line.starts_with("{\"f\":115"),
                "{line}"
            );
        }
    }

    #[test]
    fn integers_only_when_whole() {
        assert_eq!(Json::Num(3.0).as_i64(), Some(3));
        assert_eq!(Json::Num(3.5).as_i64(), None);
        assert_eq!(Json::Num(1e30).as_i64(), None);
        assert_eq!(Json::Str("3".into()).as_i64(), None);
    }
}
