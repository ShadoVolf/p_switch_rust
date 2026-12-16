//! Минимальный JSON: разбор и сериализация без внешних зависимостей.
//!
//! Нужен трём потребителям: настройки (`settings.rs`), ответы онлайн-сервисов
//! проверки орфографии (`spellcheck.rs`) и OpenAI-совместимых серверов
//! (`ai.rs`). Поддерживается строгое подмножество JSON (RFC 8259): объекты,
//! массивы, строки (с `\uXXXX`-эскейпами и суррогатными парами), числа,
//! `true`/`false`/`null`. Числа хранятся как `f64` — частоты и коды ответов
//! помещаются точно.

use std::collections::BTreeMap;
use std::fmt;

/// JSON-значение.
#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Json>),
    /// Объект с сохранением порядка ключей (важно для стабильных тестов).
    Object(Vec<(String, Json)>),
}

/// Ошибка разбора JSON (позиция — смещение в байтах).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JsonError {
    pub message: String,
    pub offset: usize,
}

impl fmt::Display for JsonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "JSON: {} (позиция {})", self.message, self.offset)
    }
}

impl std::error::Error for JsonError {}

impl Json {
    /// Разобрать JSON-текст.
    pub fn parse(text: &str) -> Result<Json, JsonError> {
        let mut p = Parser {
            bytes: text.as_bytes(),
            pos: 0,
        };
        p.skip_ws();
        let value = p.parse_value(0)?;
        p.skip_ws();
        if p.pos != p.bytes.len() {
            return Err(p.err("лишние данные после значения"));
        }
        Ok(value)
    }

    /// Значение по ключу объекта (первое вхождение).
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(pairs) => pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// Строковое значение по ключу.
    pub fn get_str(&self, key: &str) -> Option<&str> {
        match self.get(key) {
            Some(Json::String(s)) => Some(s.as_str()),
            _ => None,
        }
    }

    /// Числовое значение по ключу (приведение к `usize`).
    pub fn get_usize(&self, key: &str) -> Option<usize> {
        match self.get(key) {
            Some(Json::Number(n)) if *n >= 0.0 && n.fract() == 0.0 => Some(*n as usize),
            _ => None,
        }
    }

    /// Числовое значение по ключу как `f64`.
    pub fn get_f64(&self, key: &str) -> Option<f64> {
        match self.get(key) {
            Some(Json::Number(n)) => Some(*n),
            _ => None,
        }
    }

    /// Булево значение по ключу.
    pub fn get_bool(&self, key: &str) -> Option<bool> {
        match self.get(key) {
            Some(Json::Bool(b)) => Some(*b),
            _ => None,
        }
    }

    /// Массив по ключу.
    pub fn get_array(&self, key: &str) -> Option<&[Json]> {
        match self.get(key) {
            Some(Json::Array(items)) => Some(items.as_slice()),
            _ => None,
        }
    }

    /// Объект по ключу.
    pub fn get_object(&self, key: &str) -> Option<&[(String, Json)]> {
        match self.get(key) {
            Some(Json::Object(pairs)) => Some(pairs.as_slice()),
            _ => None,
        }
    }

    /// Строка как строка.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    /// Число как `f64`.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Json::Number(n) => Some(*n),
            _ => None,
        }
    }

    /// Число как `usize` (только неотрицательное целое).
    pub fn as_usize(&self) -> Option<usize> {
        match self {
            Json::Number(n) if *n >= 0.0 && n.fract() == 0.0 => Some(*n as usize),
            _ => None,
        }
    }

    /// Булево значение.
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Json::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// Массив.
    pub fn as_array(&self) -> Option<&[Json]> {
        match self {
            Json::Array(items) => Some(items.as_slice()),
            _ => None,
        }
    }

    /// Сериализовать в компактный JSON-текст.
    pub fn to_json_string(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }

    /// Сериализовать с отступами (настройки в файле читаемы).
    pub fn to_json_string_pretty(&self) -> String {
        let mut out = String::new();
        self.write_pretty(&mut out, 0);
        out.push('\n');
        out
    }

    fn write(&self, out: &mut String) {
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(true) => out.push_str("true"),
            Json::Bool(false) => out.push_str("false"),
            Json::Number(n) => write_number(*n, out),
            Json::String(s) => write_json_string(s, out),
            Json::Array(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    item.write(out);
                }
                out.push(']');
            }
            Json::Object(pairs) => {
                out.push('{');
                for (i, (key, value)) in pairs.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write_json_string(key, out);
                    out.push(':');
                    value.write(out);
                }
                out.push('}');
            }
        }
    }

    fn write_pretty(&self, out: &mut String, indent: usize) {
        match self {
            Json::Array(items) if !items.is_empty() => {
                out.push_str("[\n");
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push_str(",\n");
                    }
                    push_indent(out, indent + 1);
                    item.write_pretty(out, indent + 1);
                }
                out.push('\n');
                push_indent(out, indent);
                out.push(']');
            }
            Json::Object(pairs) if !pairs.is_empty() => {
                out.push_str("{\n");
                for (i, (key, value)) in pairs.iter().enumerate() {
                    if i > 0 {
                        out.push_str(",\n");
                    }
                    push_indent(out, indent + 1);
                    write_json_string(key, out);
                    out.push_str(": ");
                    value.write_pretty(out, indent + 1);
                }
                out.push('\n');
                push_indent(out, indent);
                out.push('}');
            }
            other => other.write(out),
        }
    }
}

fn push_indent(out: &mut String, indent: usize) {
    for _ in 0..indent {
        out.push_str("  ");
    }
}

fn write_number(n: f64, out: &mut String) {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        // целое — без десятичной точки (частоты, коды ответов)
        out.push_str(&format!("{}", n as i64));
    } else {
        out.push_str(&format!("{n}"));
    }
}

fn write_json_string(s: &str, out: &mut String) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Собрать объект из пар «ключ → значение» (порядок сохраняется).
pub fn json_object(pairs: Vec<(impl Into<String>, Json)>) -> Json {
    Json::Object(pairs.into_iter().map(|(k, v)| (k.into(), v)).collect())
}

/// Значение-строка.
pub fn js(s: impl Into<String>) -> Json {
    Json::String(s.into())
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

/// Максимум глубины вложенности: защита от «billion laughs»-подобных данных.
const MAX_DEPTH: usize = 64;

impl Parser<'_> {
    fn err(&self, message: &str) -> JsonError {
        JsonError {
            message: message.to_string(),
            offset: self.pos,
        }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len()
            && matches!(self.bytes[self.pos], b' ' | b'\t' | b'\n' | b'\r')
        {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn expect(&mut self, byte: u8) -> Result<(), JsonError> {
        if self.peek() == Some(byte) {
            self.pos += 1;
            Ok(())
        } else {
            Err(self.err(&format!("ожидался {:?}", byte as char)))
        }
    }

    fn parse_value(&mut self, depth: usize) -> Result<Json, JsonError> {
        if depth > MAX_DEPTH {
            return Err(self.err("слишком большая вложенность"));
        }
        match self.peek() {
            None => Err(self.err("неожиданный конец данных")),
            Some(b'{') => self.parse_object(depth),
            Some(b'[') => self.parse_array(depth),
            Some(b'"') => Ok(Json::String(self.parse_string()?)),
            Some(b't') => self.parse_literal("true", Json::Bool(true)),
            Some(b'f') => self.parse_literal("false", Json::Bool(false)),
            Some(b'n') => self.parse_literal("null", Json::Null),
            Some(c) if c == b'-' || c.is_ascii_digit() => self.parse_number(),
            Some(c) => Err(self.err(&format!("неожиданный символ {:?}", c as char))),
        }
    }

    fn parse_literal(&mut self, text: &str, value: Json) -> Result<Json, JsonError> {
        if self.bytes[self.pos..].starts_with(text.as_bytes()) {
            self.pos += text.len();
            Ok(value)
        } else {
            Err(self.err(&format!("ожидалось {text}")))
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<Json, JsonError> {
        self.expect(b'{')?;
        let mut pairs = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(Json::Object(pairs));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            self.expect(b':')?;
            self.skip_ws();
            let value = self.parse_value(depth + 1)?;
            pairs.push((key, value));
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(Json::Object(pairs));
                }
                _ => return Err(self.err("ожидалась , или }")),
            }
        }
    }

    fn parse_array(&mut self, depth: usize) -> Result<Json, JsonError> {
        self.expect(b'[')?;
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(Json::Array(items));
        }
        loop {
            self.skip_ws();
            items.push(self.parse_value(depth + 1)?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b']') => {
                    self.pos += 1;
                    return Ok(Json::Array(items));
                }
                _ => return Err(self.err("ожидалась , или ]")),
            }
        }
    }

    fn parse_string(&mut self) -> Result<String, JsonError> {
        self.expect(b'"')?;
        let mut out = String::new();
        loop {
            let Some(c) = self.peek() else {
                return Err(self.err("незакрытая строка"));
            };
            self.pos += 1;
            match c {
                b'"' => return Ok(out),
                b'\\' => {
                    let Some(esc) = self.peek() else {
                        return Err(self.err("незакрытый эскейп"));
                    };
                    self.pos += 1;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{08}'),
                        b'f' => out.push('\u{0C}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let first = self.parse_hex4()?;
                            // суррогатная пара: высокая + низкая половины
                            let ch = if (0xD800..0xDC00).contains(&first) {
                                if self.bytes[self.pos..].starts_with(b"\\u") {
                                    self.pos += 2;
                                    let second = self.parse_hex4()?;
                                    if (0xDC00..0xE000).contains(&second) {
                                        let code =
                                            0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00);
                                        char::from_u32(code).unwrap_or('\u{FFFD}')
                                    } else {
                                        '\u{FFFD}'
                                    }
                                } else {
                                    '\u{FFFD}'
                                }
                            } else {
                                char::from_u32(first).unwrap_or('\u{FFFD}')
                            };
                            out.push(ch);
                        }
                        other => {
                            return Err(
                                self.err(&format!("неизвестный эскейп \\{}", other as char))
                            );
                        }
                    }
                }
                // управляющие символы вне строк запрещены стандартом
                c if c < 0x20 => return Err(self.err("управляющий символ в строке")),
                c if c < 0x80 => out.push(c as char),
                // многобайтовый UTF-8: копируем целиком
                c if c < 0xF8 => {
                    let len = match c {
                        0xC0..=0xDF => 2,
                        0xE0..=0xEF => 3,
                        _ => 4,
                    };
                    let start = self.pos - 1;
                    let end = start + len;
                    if end > self.bytes.len() {
                        return Err(self.err("обрезанный UTF-8"));
                    }
                    match std::str::from_utf8(&self.bytes[start..end]) {
                        Ok(s) => {
                            out.push_str(s);
                            self.pos = end;
                        }
                        Err(_) => return Err(self.err("битый UTF-8")),
                    }
                }
                _ => return Err(self.err("битый UTF-8")),
            }
        }
    }

    fn parse_hex4(&mut self) -> Result<u32, JsonError> {
        if self.pos + 4 > self.bytes.len() {
            return Err(self.err("обрезанный \\uXXXX"));
        }
        let hex = &self.bytes[self.pos..self.pos + 4];
        let mut value = 0u32;
        for &b in hex {
            let digit = match b {
                b'0'..=b'9' => b - b'0',
                b'a'..=b'f' => b - b'a' + 10,
                b'A'..=b'F' => b - b'A' + 10,
                _ => return Err(self.err("не-шестнадцатеричное в \\uXXXX")),
            };
            value = value * 16 + u32::from(digit);
        }
        self.pos += 4;
        Ok(value)
    }

    fn parse_number(&mut self) -> Result<Json, JsonError> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        while self
            .peek()
            .is_some_and(|c| c.is_ascii_digit() || matches!(c, b'.' | b'e' | b'E' | b'+' | b'-'))
        {
            self.pos += 1;
        }
        let text = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| self.err("битое число"))?;
        text.parse::<f64>()
            .map(Json::Number)
            .map_err(|_| self.err(&format!("неверное число {text:?}")))
    }
}

/// Простой билдер объекта для сериализации (в порядке вставки).
#[derive(Debug, Default)]
pub struct JsonObjectBuilder {
    pairs: Vec<(String, Json)>,
}

impl JsonObjectBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Добавить пару «ключ → значение».
    pub fn push(mut self, key: impl Into<String>, value: Json) -> Self {
        self.pairs.push((key.into(), value));
        self
    }

    /// Готовый объект.
    pub fn build(self) -> Json {
        Json::Object(self.pairs)
    }
}

/// Ключи отсортированы — для сравнения объектов в тестах.
pub fn object_sorted(pairs: &[(String, Json)]) -> BTreeMap<&str, &Json> {
    pairs.iter().map(|(k, v)| (k.as_str(), v)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_scalars() {
        assert_eq!(Json::parse("null").unwrap(), Json::Null);
        assert_eq!(Json::parse("true").unwrap(), Json::Bool(true));
        assert_eq!(Json::parse(" 42 ").unwrap(), Json::Number(42.0));
        assert_eq!(Json::parse("-2.5").unwrap(), Json::Number(-2.5));
        assert_eq!(Json::parse("1e3").unwrap(), Json::Number(1000.0));
        assert_eq!(
            Json::parse("\"привет\"").unwrap(),
            Json::String("привет".into())
        );
    }

    #[test]
    fn parse_structures() {
        let v = Json::parse(r#"{"a": [1, 2, {"b": "c"}], "d": null}"#).unwrap();
        assert_eq!(v.get_usize("a"), None);
        assert_eq!(v.get_array("a").map(<[Json]>::len), Some(3));
        assert_eq!(
            v.get_array("a").and_then(|a| a.first()),
            Some(&Json::Number(1.0))
        );
        assert_eq!(v.get("d"), Some(&Json::Null));
    }

    #[test]
    fn parse_escapes() {
        let v = Json::parse(r#""a\nb\t\"c\\d\/e""#).unwrap();
        assert_eq!(v.as_str(), Some("a\nb\t\"c\\d/e"));
        let v = Json::parse(r#""é""#).unwrap(); // \u00e9
        assert_eq!(v.as_str(), Some("é"));
        // суррогатная пара U+1F44D
        let v = Json::parse(r#""\ud83d\udc4d""#).unwrap();
        assert_eq!(v.as_str(), Some("\u{1F44D}"));
    }

    #[test]
    fn parse_errors() {
        assert!(Json::parse("").is_err());
        assert!(Json::parse("{").is_err());
        assert!(Json::parse("[1,]").is_err());
        assert!(Json::parse("\"abc").is_err());
        assert!(Json::parse("1 2").is_err());
        assert!(Json::parse("nul").is_err());
    }

    #[test]
    fn deep_nesting_bounded() {
        let text = "[".repeat(100) + &"]".repeat(100);
        assert!(Json::parse(&text).is_err());
        let text = "[".repeat(10) + &"]".repeat(10);
        assert!(Json::parse(&text).is_ok());
    }

    #[test]
    fn serialize_roundtrip() {
        let v = json_object(vec![
            ("имя", js("тест")),
            ("число", Json::Number(7.0)),
            ("список", Json::Array(vec![Json::Bool(true), Json::Null])),
        ]);
        let text = v.to_json_string();
        let back = Json::parse(&text).unwrap();
        assert_eq!(back, v);
        assert_eq!(back.get_str("имя"), Some("тест"));
        assert_eq!(back.get_usize("число"), Some(7));
    }

    #[test]
    fn pretty_output_is_valid() {
        let v = json_object(vec![
            ("a", Json::Number(1.0)),
            ("b", Json::Array(vec![Json::Number(2.0), Json::Number(3.0)])),
        ]);
        let pretty = v.to_json_string_pretty();
        assert!(pretty.contains('\n'));
        assert_eq!(Json::parse(pretty.trim()).unwrap(), v);
    }

    #[test]
    fn builder_and_sorted() {
        let v = JsonObjectBuilder::new()
            .push("b", Json::Number(2.0))
            .push("a", Json::Number(1.0))
            .build();
        let pairs = match &v {
            Json::Object(pairs) => pairs.clone(),
            _ => unreachable!(),
        };
        let sorted = object_sorted(&pairs);
        assert_eq!(sorted["a"], &Json::Number(1.0));
        assert_eq!(sorted["b"], &Json::Number(2.0));
    }
}
