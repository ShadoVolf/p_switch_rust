//! HTTP-абстракция ядра: транспорт с подменой в тестах.
//!
//! Репозиторий держит нулевые зависимости, поэтому ядро знает про HTTP
//! только через трейт [`HttpTransport`] (аналог `httpx.MockTransport` в
//! Python-оригинале). Прод-реализация — WinHTTP в
//! [`win::http`](crate::win::http) (только Windows); в тестах transport
//! подменяется фейком, поэтому клиенты проверки и AI платформонезависимы.

use std::collections::BTreeMap;

/// HTTP-метод.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
}

impl Method {
    /// Имя метода (для WinHTTP).
    pub fn as_str(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
        }
    }
}

/// Заголовки запроса/ответа (регистр имён не важен).
#[derive(Clone, Debug, Default)]
pub struct Headers {
    pairs: BTreeMap<String, String>,
}

impl Headers {
    pub fn new() -> Self {
        Self::default()
    }

    /// Добавить заголовок.
    pub fn insert(&mut self, name: impl Into<String>, value: impl Into<String>) {
        self.pairs.insert(name.into().to_lowercase(), value.into());
    }

    /// Значение заголовка по имени (lowercase).
    pub fn get(&self, name: &str) -> Option<&str> {
        self.pairs.get(&name.to_lowercase()).map(String::as_str)
    }

    /// Все пары (имена в lowercase).
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.pairs.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }
}

/// HTTP-запрос.
#[derive(Clone, Debug)]
pub struct Request {
    pub method: Method,
    /// Полный URL (`https://host/path?query`).
    pub url: String,
    pub headers: Headers,
    /// Тело (для POST).
    pub body: Option<Vec<u8>>,
}

impl Request {
    /// GET-запрос.
    pub fn get(url: impl Into<String>) -> Self {
        Self {
            method: Method::Get,
            url: url.into(),
            headers: Headers::new(),
            body: None,
        }
    }

    /// POST-запрос с телом.
    pub fn post(url: impl Into<String>, body: Vec<u8>) -> Self {
        Self {
            method: Method::Post,
            url: url.into(),
            headers: Headers::new(),
            body: Some(body),
        }
    }

    /// Заголовок (цепочка).
    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.insert(name, value);
        self
    }
}

/// HTTP-ответ.
#[derive(Clone, Debug)]
pub struct Response {
    /// 200, 404, ...
    pub status: u16,
    pub headers: Headers,
    pub body: Vec<u8>,
}

impl Response {
    /// Успешный ли статус (2xx).
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// Тело как UTF-8 строка (потерянные байты — U+FFFD).
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// Транспорт: выполняет запрос (WinHTTP в проде, фейк в тестах).
pub trait HttpTransport: Send + Sync {
    fn send(&self, request: &Request) -> Result<Response, HttpError>;
}

/// Ошибка транспорта (сеть, таймаут, DNS...).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpError(pub String);

impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for HttpError {}

/// Транспорт, всегда отвечающий ошибкой (вне Windows / отключённая сеть).
pub struct UnavailableTransport;

impl HttpTransport for UnavailableTransport {
    fn send(&self, _request: &Request) -> Result<Response, HttpError> {
        Err(HttpError(
            "HTTP-транспорт недоступен (только Windows)".into(),
        ))
    }
}

/// Процентное кодирование значения query-параметра (`application/x-www-form-` +
/// `urlencoded` с пробелом как `+`).
pub fn form_urlencode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        match *byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char);
            }
            b' ' => out.push('+'),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form_urlencode_basics() {
        assert_eq!(form_urlencode("abc"), "abc");
        assert_eq!(form_urlencode("a b"), "a+b");
        assert_eq!(
            form_urlencode("привет"),
            "%D0%BF%D1%80%D0%B8%D0%B2%D0%B5%D1%82"
        );
        assert_eq!(form_urlencode("a=b&c"), "a%3Db%26c");
    }

    #[test]
    fn headers_case_insensitive() {
        let mut headers = Headers::new();
        headers.insert("Content-Type", "application/json");
        assert_eq!(headers.get("content-type"), Some("application/json"));
        assert_eq!(headers.get("CONTENT-TYPE"), Some("application/json"));
        assert_eq!(headers.get("missing"), None);
    }

    #[test]
    fn response_helpers() {
        let response = Response {
            status: 200,
            headers: Headers::new(),
            body: b"ok".to_vec(),
        };
        assert!(response.is_success());
        assert_eq!(response.text(), "ok");
        let response = Response {
            status: 500,
            headers: Headers::new(),
            body: Vec::new(),
        };
        assert!(!response.is_success());
    }

    #[test]
    fn request_builder() {
        let request =
            Request::post("http://x/y", b"{}".to_vec()).header("Authorization", "Bearer k");
        assert_eq!(request.method, Method::Post);
        assert_eq!(request.headers.get("authorization"), Some("Bearer k"));
        assert_eq!(request.body.as_deref(), Some(b"{}".as_slice()));
    }
}
