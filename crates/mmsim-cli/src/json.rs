//! Pure-Rust RFC 8259 JSON value representation, compact serializer, and parser.

use std::fmt::Write;

/// Structured JSON value preserved in insertion order for deterministic agent output.
#[derive(Clone, Debug, PartialEq)]
pub enum JsonValue {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Array(Vec<JsonValue>),
    Object(Vec<(String, JsonValue)>),
}

/// Convenience builder for ordered JSON objects.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct JsonObject {
    fields: Vec<(String, JsonValue)>,
}

impl JsonObject {
    pub fn new() -> Self {
        Self { fields: Vec::new() }
    }

    pub fn field(mut self, key: impl Into<String>, value: impl Into<JsonValue>) -> Self {
        self.push(key, value);
        self
    }

    pub fn push(&mut self, key: impl Into<String>, value: impl Into<JsonValue>) {
        let key = key.into();
        let value = value.into();
        if let Some(existing) = self.fields.iter_mut().find(|(k, _)| k == &key) {
            existing.1 = value;
        } else {
            self.fields.push((key, value));
        }
    }

    pub fn into_value(self) -> JsonValue {
        JsonValue::Object(self.fields)
    }
}

impl From<JsonObject> for JsonValue {
    fn from(obj: JsonObject) -> Self {
        obj.into_value()
    }
}

impl From<bool> for JsonValue {
    fn from(v: bool) -> Self {
        JsonValue::Bool(v)
    }
}

impl From<i64> for JsonValue {
    fn from(v: i64) -> Self {
        JsonValue::Int(v)
    }
}

impl From<i32> for JsonValue {
    fn from(v: i32) -> Self {
        JsonValue::Int(i64::from(v))
    }
}

impl From<u32> for JsonValue {
    fn from(v: u32) -> Self {
        JsonValue::Int(i64::from(v))
    }
}

impl From<usize> for JsonValue {
    fn from(v: usize) -> Self {
        match i64::try_from(v) {
            Ok(i) => JsonValue::Int(i),
            Err(_) => JsonValue::Float(v as f64),
        }
    }
}

impl From<u64> for JsonValue {
    fn from(v: u64) -> Self {
        match i64::try_from(v) {
            Ok(i) => JsonValue::Int(i),
            Err(_) => JsonValue::Float(v as f64),
        }
    }
}

impl From<f64> for JsonValue {
    fn from(v: f64) -> Self {
        JsonValue::Float(v)
    }
}

impl From<f32> for JsonValue {
    fn from(v: f32) -> Self {
        JsonValue::Float(f64::from(v))
    }
}

impl From<&str> for JsonValue {
    fn from(v: &str) -> Self {
        JsonValue::Str(v.to_owned())
    }
}

impl From<String> for JsonValue {
    fn from(v: String) -> Self {
        JsonValue::Str(v)
    }
}

impl<T: Into<JsonValue>> From<Vec<T>> for JsonValue {
    fn from(items: Vec<T>) -> Self {
        JsonValue::Array(items.into_iter().map(Into::into).collect())
    }
}

impl<T: Into<JsonValue>> From<Option<T>> for JsonValue {
    fn from(opt: Option<T>) -> Self {
        match opt {
            Some(v) => v.into(),
            None => JsonValue::Null,
        }
    }
}

impl JsonValue {
    pub fn obj(fields: Vec<(impl Into<String>, JsonValue)>) -> Self {
        JsonValue::Object(fields.into_iter().map(|(k, v)| (k.into(), v)).collect())
    }

    pub fn push_field(&mut self, key: impl Into<String>, value: impl Into<JsonValue>) {
        if let JsonValue::Object(fields) = self {
            let key = key.into();
            let value = value.into();
            if let Some(existing) = fields.iter_mut().find(|(k, _)| k == &key) {
                existing.1 = value;
            } else {
                fields.push((key, value));
            }
        }
    }

    pub fn get(&self, key: &str) -> Option<&JsonValue> {
        match self {
            JsonValue::Object(fields) => fields.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn as_obj(&self) -> Option<&[(String, JsonValue)]> {
        match self {
            JsonValue::Object(fields) => Some(fields),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[JsonValue]> {
        match self {
            JsonValue::Array(items) => Some(items),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            JsonValue::Int(i) => Some(*i as f64),
            JsonValue::Float(f) if f.is_finite() => Some(*f),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            JsonValue::Int(i) => Some(*i),
            JsonValue::Float(f) if f.is_finite() && f.fract() == 0.0 => {
                if *f >= (i64::MIN as f64) && *f <= (i64::MAX as f64) {
                    Some(*f as i64)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        self.as_i64().and_then(|v| u64::try_from(v).ok())
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            JsonValue::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            JsonValue::Str(s) => Some(s),
            _ => None,
        }
    }

    /// Serializes this value into a single-line compact RFC 8259 JSON string.
    pub fn to_compact_string(&self) -> String {
        let mut out = String::with_capacity(256);
        self.write_compact(&mut out);
        out
    }

    fn write_compact(&self, out: &mut String) {
        match self {
            JsonValue::Null => out.push_str("null"),
            JsonValue::Bool(true) => out.push_str("true"),
            JsonValue::Bool(false) => out.push_str("false"),
            JsonValue::Int(i) => {
                let _ = write!(out, "{i}");
            }
            JsonValue::Float(f) => {
                if !f.is_finite() {
                    out.push_str("null");
                } else if *f == 0.0 {
                    // Normalize -0.0 to 0
                    out.push('0');
                } else {
                    let s = format!("{f}");
                    out.push_str(&s);
                }
            }
            JsonValue::Str(s) => write_escaped_str(s, out),
            JsonValue::Array(items) => {
                out.push('[');
                for (idx, item) in items.iter().enumerate() {
                    if idx > 0 {
                        out.push(',');
                    }
                    item.write_compact(out);
                }
                out.push(']');
            }
            JsonValue::Object(fields) => {
                out.push('{');
                for (idx, (k, v)) in fields.iter().enumerate() {
                    if idx > 0 {
                        out.push(',');
                    }
                    write_escaped_str(k, out);
                    out.push(':');
                    v.write_compact(out);
                }
                out.push('}');
            }
        }
    }
}

fn write_escaped_str(s: &str, out: &mut String) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Parses an RFC 8259 JSON text into a `JsonValue`.
pub fn parse_json(input: &str) -> Result<JsonValue, String> {
    let mut parser = Parser { bytes: input.as_bytes(), pos: 0 };
    parser.skip_ws();
    if parser.pos >= parser.bytes.len() {
        return Err("empty JSON input".to_owned());
    }
    let val = parser.parse_value()?;
    parser.skip_ws();
    if parser.pos < parser.bytes.len() {
        return Err(format!(
            "unexpected trailing token at byte offset {}",
            parser.pos
        ));
    }
    Ok(val)
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while let Some(b) = self.peek() {
            if matches!(b, b' ' | b'\t' | b'\n' | b'\r') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn expect_byte(&mut self, expected: u8) -> Result<(), String> {
        match self.peek() {
            Some(b) if b == expected => {
                self.pos += 1;
                Ok(())
            }
            Some(b) => Err(format!(
                "expected '{}' at byte offset {}, found '{}'",
                expected as char, self.pos, b as char
            )),
            None => Err(format!(
                "expected '{}' at byte offset {}, reached EOF",
                expected as char, self.pos
            )),
        }
    }

    fn parse_value(&mut self) -> Result<JsonValue, String> {
        self.skip_ws();
        let b = self
            .peek()
            .ok_or_else(|| format!("unexpected EOF at byte offset {}", self.pos))?;
        match b {
            b'{' => self.parse_object(),
            b'[' => self.parse_array(),
            b'"' => self.parse_string().map(JsonValue::Str),
            b't' => self.parse_literal(b"true", JsonValue::Bool(true)),
            b'f' => self.parse_literal(b"false", JsonValue::Bool(false)),
            b'n' => self.parse_literal(b"null", JsonValue::Null),
            b'-' | b'0'..=b'9' => self.parse_number(),
            other => Err(format!(
                "unexpected byte '{}' (0x{:02x}) at byte offset {}",
                other as char, other, self.pos
            )),
        }
    }

    fn parse_literal(&mut self, lit: &[u8], val: JsonValue) -> Result<JsonValue, String> {
        let start = self.pos;
        if self.bytes[start..].starts_with(lit) {
            self.pos += lit.len();
            Ok(val)
        } else {
            Err(format!("invalid literal at byte offset {start}"))
        }
    }

    fn parse_object(&mut self) -> Result<JsonValue, String> {
        self.expect_byte(b'{')?;
        self.skip_ws();
        let mut fields = Vec::new();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JsonValue::Object(fields));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err(format!(
                    "expected object key string at byte offset {}",
                    self.pos
                ));
            }
            let key = self.parse_string()?;
            self.skip_ws();
            self.expect_byte(b':')?;
            let value = self.parse_value()?;
            if let Some(existing) = fields.iter_mut().find(|(k, _): &&mut (String, JsonValue)| k == &key) {
                existing.1 = value;
            } else {
                fields.push((key, value));
            }
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b'}') => {
                    self.pos += 1;
                    break;
                }
                Some(other) => {
                    return Err(format!(
                        "expected ',' or '}}' in object at byte offset {}, found '{}'",
                        self.pos, other as char
                    ));
                }
                None => return Err(format!("unterminated object at byte offset {}", self.pos)),
            }
        }
        Ok(JsonValue::Object(fields))
    }

    fn parse_array(&mut self) -> Result<JsonValue, String> {
        self.expect_byte(b'[')?;
        self.skip_ws();
        let mut items = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JsonValue::Array(items));
        }
        loop {
            let value = self.parse_value()?;
            items.push(value);
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b']') => {
                    self.pos += 1;
                    break;
                }
                Some(other) => {
                    return Err(format!(
                        "expected ',' or ']' in array at byte offset {}, found '{}'",
                        self.pos, other as char
                    ));
                }
                None => return Err(format!("unterminated array at byte offset {}", self.pos)),
            }
        }
        Ok(JsonValue::Array(items))
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.expect_byte(b'"')?;
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            match b {
                b'"' => {
                    self.pos += 1;
                    return Ok(out);
                }
                b'\\' => {
                    self.pos += 1;
                    let esc = self
                        .peek()
                        .ok_or_else(|| format!("unterminated escape at byte offset {}", self.pos))?;
                    self.pos += 1;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{0008}'),
                        b'f' => out.push('\u{000C}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let code1 = self.parse_hex4()?;
                            if (0xD800..=0xDBFF).contains(&code1) {
                                // UTF-16 high surrogate must be followed by \uXXXX low surrogate
                                if self.bytes.get(self.pos..self.pos + 2) != Some(b"\\u") {
                                    return Err(format!(
                                        "unpaired high surrogate \\u{:04x} at byte offset {}",
                                        code1, self.pos
                                    ));
                                }
                                self.pos += 2;
                                let code2 = self.parse_hex4()?;
                                if !(0xDC00..=0xDFFF).contains(&code2) {
                                    return Err(format!(
                                        "invalid low surrogate \\u{:04x} at byte offset {}",
                                        code2, self.pos
                                    ));
                                }
                                let combined = 0x10000
                                    + (((u32::from(code1) - 0xD800) << 10)
                                        | (u32::from(code2) - 0xDC00));
                                let ch = char::from_u32(combined).ok_or_else(|| {
                                    format!("invalid unicode scalar 0x{combined:x}")
                                })?;
                                out.push(ch);
                            } else if (0xDC00..=0xDFFF).contains(&code1) {
                                return Err(format!(
                                    "unexpected low surrogate \\u{:04x} at byte offset {}",
                                    code1, self.pos
                                ));
                            } else {
                                let ch = char::from_u32(u32::from(code1)).ok_or_else(|| {
                                    format!("invalid unicode code unit 0x{code1:04x}")
                                })?;
                                out.push(ch);
                            }
                        }
                        other => {
                            return Err(format!(
                                "invalid string escape '\\{}' at byte offset {}",
                                other as char,
                                self.pos - 1
                            ));
                        }
                    }
                }
                0x00..=0x1F => {
                    return Err(format!(
                        "unescaped control character 0x{:02x} in string at byte offset {}",
                        b, self.pos
                    ));
                }
                _ => {
                    // Decode UTF-8 scalar cleanly from the original str slice
                    let rest = std::str::from_utf8(&self.bytes[self.pos..]).map_err(|_| {
                        format!("invalid UTF-8 sequence in string at byte offset {}", self.pos)
                    })?;
                    let ch = rest.chars().next().ok_or_else(|| {
                        format!("unexpected EOF in string at byte offset {}", self.pos)
                    })?;
                    out.push(ch);
                    self.pos += ch.len_utf8();
                }
            }
        }
        Err(format!("unterminated string at byte offset {}", self.pos))
    }

    fn parse_hex4(&mut self) -> Result<u16, String> {
        if self.pos + 4 > self.bytes.len() {
            return Err(format!(
                "incomplete \\uXXXX escape at byte offset {}",
                self.pos
            ));
        }
        let hex_str = std::str::from_utf8(&self.bytes[self.pos..self.pos + 4]).map_err(|_| {
            format!("invalid hex escape at byte offset {}", self.pos)
        })?;
        let val = u16::from_str_radix(hex_str, 16).map_err(|_| {
            format!("invalid hex digits '{hex_str}' at byte offset {}", self.pos)
        })?;
        self.pos += 4;
        Ok(val)
    }

    fn parse_number(&mut self) -> Result<JsonValue, String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
                if matches!(self.peek(), Some(b'0'..=b'9')) {
                    return Err(format!(
                        "leading zeros not allowed in JSON number at byte offset {start}"
                    ));
                }
            }
            Some(b'1'..=b'9') => {
                self.pos += 1;
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(format!("invalid JSON number at byte offset {start}")),
        }

        let mut is_float = false;
        if self.peek() == Some(b'.') {
            is_float = true;
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(format!(
                    "expected digit after decimal point at byte offset {}",
                    self.pos
                ));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }

        if matches!(self.peek(), Some(b'e' | b'E')) {
            is_float = true;
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(format!(
                    "expected digit in exponent at byte offset {}",
                    self.pos
                ));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }

        let slice = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| format!("invalid UTF-8 in number at byte offset {start}"))?;

        if !is_float
            && let Ok(i) = slice.parse::<i64>()
        {
            return Ok(JsonValue::Int(i));
        }

        let f: f64 = slice
            .parse()
            .map_err(|_| format!("invalid float '{slice}' at byte offset {start}"))?;
        if !f.is_finite() {
            return Err(format!(
                "non-finite JSON number '{slice}' at byte offset {start}"
            ));
        }
        Ok(JsonValue::Float(f))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_escapes() {
        let obj = JsonObject::new()
            .field("ok", true)
            .field("count", 42_i64)
            .field("neg_zero", -0.0_f64)
            .field("non_finite", f64::NAN)
            .field("text", "line1\n\"quoted\"\\slash\t\u{0007}")
            .field("arr", vec![JsonValue::Int(1), JsonValue::Float(2.5), JsonValue::Null])
            .into_value();

        let serialized = obj.to_compact_string();
        assert!(!serialized.contains('\n'));
        assert!(!serialized.contains("NaN"));
        assert!(serialized.contains("\"neg_zero\":0"));
        assert!(serialized.contains("\"non_finite\":null"));

        let parsed = parse_json(&serialized).expect("must re-parse cleanly");
        assert_eq!(parsed.get("ok").and_then(JsonValue::as_bool), Some(true));
        assert_eq!(parsed.get("count").and_then(JsonValue::as_i64), Some(42));
        assert_eq!(
            parsed.get("text").and_then(JsonValue::as_str),
            Some("line1\n\"quoted\"\\slash\t\u{0007}")
        );
        assert_eq!(parsed.get("non_finite"), Some(&JsonValue::Null));
    }

    #[test]
    fn surrogate_pair_and_unicode() {
        let parsed = parse_json(r#"{"emoji":"\uD83D\uDE00","kr":"고무줄"}"#).unwrap();
        assert_eq!(parsed.get("emoji").and_then(JsonValue::as_str), Some("😀"));
        assert_eq!(parsed.get("kr").and_then(JsonValue::as_str), Some("고무줄"));
    }

    #[test]
    fn rejects_invalid_json() {
        assert!(parse_json("").is_err());
        assert!(parse_json("   ").is_err());
        assert!(parse_json("{\"a\":1} trailing").is_err());
        assert!(parse_json("{\"a\":01}").is_err());
        assert!(parse_json("{\"a\":NaN}").is_err());
        assert!(parse_json("[1, 2,]").is_err());
        assert!(parse_json("{\"a\":\"\u{0001}\"}").is_err());
    }
}
