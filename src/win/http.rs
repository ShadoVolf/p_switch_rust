//! HTTP-транспорт на WinHTTP (прод-реализация
//! [`HttpTransport`](crate::core::http::HttpTransport)).
//!
//! Только Windows. Схема простая: сессия → соединение → запрос → чтение
//! тела по частям. HTTPS поддерживается нативно; прокси берётся системный
//! (`WINHTTP_ACCESS_TYPE_DEFAULT_PROXY`).

use crate::core::http::HttpError;
#[cfg(windows)]
use crate::core::http::{Headers, HttpTransport, Request, Response};

/// Транспорт WinHTTP (только Windows; вне Windows все запросы — ошибка).
#[cfg(windows)]
pub struct WinHttpTransport;

#[cfg(windows)]
impl WinHttpTransport {
    pub fn new() -> Self {
        Self
    }
}

#[cfg(windows)]
impl Default for WinHttpTransport {
    fn default() -> Self {
        Self::new()
    }
}

/// Разобрать URL на (scheme, host, port, path-with-query).
#[cfg_attr(not(windows), allow(dead_code))]
fn parse_url(url: &str) -> Result<(bool, String, u16, String), HttpError> {
    let (scheme, rest) = url
        .split_once("://")
        .ok_or_else(|| HttpError(format!("неверный URL: {url}")))?;
    let secure = match scheme {
        "https" => true,
        "http" => false,
        other => return Err(HttpError(format!("неподдерживаемая схема: {other}"))),
    };
    let (authority, path) = match rest.split_once('/') {
        Some((a, p)) => (a, format!("/{p}")),
        None => (rest, "/".to_string()),
    };
    // убрать userinfo, если есть
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    let default_port = if secure { 443u16 } else { 80u16 };
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (h.to_string(), p.parse::<u16>().unwrap_or(default_port)),
        None => (authority.to_string(), default_port),
    };
    if host.is_empty() {
        return Err(HttpError("пустой хост в URL".into()));
    }
    Ok((secure, host, port, path))
}

#[cfg(windows)]
fn to_utf16(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
impl HttpTransport for WinHttpTransport {
    fn send(&self, request: &Request) -> Result<Response, HttpError> {
        let (secure, host, port, path) = parse_url(&request.url)?;

        unsafe {
            // 1) сессия
            let session = crate::win::ffi::WinHttpOpen(
                to_utf16("pswitcher").as_ptr(),
                crate::win::ffi::WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                std::ptr::null(),
                std::ptr::null(),
                0,
            );
            if session.is_null() {
                return Err(HttpError("WinHttpOpen failed".into()));
            }
            let result = send_request(session, secure, &host, port, &path, request);
            crate::win::ffi::WinHttpCloseHandle(session);
            result
        }
    }
}

/// Одна попытка запроса при открытой сессии (безопасная обёртка над unsafe).
#[cfg(windows)]
unsafe fn send_request(
    session: crate::win::ffi::HINTERNET,
    secure: bool,
    host: &str,
    port: u16,
    path: &str,
    request: &Request,
) -> Result<Response, HttpError> {
    use crate::win::ffi;

    unsafe {
        // 2) соединение
        let connect = ffi::WinHttpConnect(session, to_utf16(host).as_ptr(), port, 0);
        if connect.is_null() {
            return Err(HttpError("WinHttpConnect failed".into()));
        }
        let outcome = (|| {
            // 3) запрос
            let flags = if secure { ffi::WINHTTP_FLAG_SECURE } else { 0 };
            let verb = to_utf16(request.method.as_str());
            let object = to_utf16(path);
            let request_handle = ffi::WinHttpOpenRequest(
                connect,
                verb.as_ptr(),
                object.as_ptr(),
                std::ptr::null(), // HTTP/1.1
                std::ptr::null(), // no referer
                std::ptr::null(), // accept: */*
                flags,
            );
            if request_handle.is_null() {
                return Err(HttpError("WinHttpOpenRequest failed".into()));
            }
            let response = run_exchange(request_handle, request);
            ffi::WinHttpCloseHandle(request_handle);
            response
        })();
        ffi::WinHttpCloseHandle(connect);
        outcome
    }
}

/// Отправка заголовков/тела и чтение ответа.
#[cfg(windows)]
unsafe fn run_exchange(
    request_handle: crate::win::ffi::HINTERNET,
    request: &Request,
) -> Result<Response, HttpError> {
    use crate::win::ffi;

    unsafe {
        // заголовки одной строкой CRLF
        let mut header_line = String::new();
        for (name, value) in request.headers.iter() {
            header_line.push_str(&format!("{name}: {value}\r\n"));
        }
        let headers_utf16 = to_utf16(&header_line);
        let (headers_ptr, headers_len) = if header_line.is_empty() {
            (std::ptr::null(), 0)
        } else {
            (
                headers_utf16.as_ptr(),
                (headers_utf16.len() - 1) as u32, // без NUL, в WCHAR
            )
        };
        let body = request.body.as_deref().unwrap_or(&[]);
        let optional: *const std::ffi::c_void = if body.is_empty() {
            std::ptr::null()
        } else {
            body.as_ptr() as *const std::ffi::c_void
        };
        let ok = ffi::WinHttpSendRequest(
            request_handle,
            headers_ptr,
            headers_len,
            optional,
            body.len() as u32,
            body.len() as u32,
            0,
        );
        if ok == 0 {
            let err = ffi::GetLastError();
            return Err(HttpError(format!("WinHttpSendRequest: GetLastError={err}")));
        }
        if ffi::WinHttpReceiveResponse(request_handle, std::ptr::null()) == 0 {
            let err = ffi::GetLastError();
            return Err(HttpError(format!(
                "WinHttpReceiveResponse: GetLastError={err}"
            )));
        }

        // статус
        let mut status: u32 = 0;
        let mut size: u32 = std::mem::size_of::<u32>() as u32;
        if ffi::WinHttpQueryHeaders(
            request_handle,
            ffi::WINHTTP_QUERY_STATUS_CODE | ffi::WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            &mut status as *mut u32 as *mut std::ffi::c_void,
            &mut size,
            std::ptr::null_mut(),
        ) == 0
        {
            return Err(HttpError("WinHttpQueryHeaders(STATUS_CODE) failed".into()));
        }

        // тело по частям
        let mut body_out: Vec<u8> = Vec::new();
        loop {
            let mut available: u32 = 0;
            if ffi::WinHttpQueryDataAvailable(request_handle, &mut available) == 0 {
                break;
            }
            if available == 0 {
                break;
            }
            let mut chunk = vec![0u8; available as usize];
            let mut read: u32 = 0;
            if ffi::WinHttpReadData(
                request_handle,
                chunk.as_mut_ptr() as *mut std::ffi::c_void,
                available,
                &mut read,
            ) == 0
            {
                break;
            }
            if read == 0 {
                break;
            }
            chunk.truncate(read as usize);
            body_out.extend_from_slice(&chunk);
        }

        Ok(Response {
            status: status as u16,
            headers: Headers::new(),
            body: body_out,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_parsing() {
        let (secure, host, port, path) =
            parse_url("https://api.languagetool.org/v2/check?x=1").unwrap();
        assert!(secure);
        assert_eq!(host, "api.languagetool.org");
        assert_eq!(port, 443);
        assert_eq!(path, "/v2/check?x=1");

        let (secure, host, port, path) = parse_url("http://localhost:11434/v1/chat").unwrap();
        assert!(!secure);
        assert_eq!(host, "localhost");
        assert_eq!(port, 11434);
        assert_eq!(path, "/v1/chat");

        let (_, _, port, path) = parse_url("http://example.com").unwrap();
        assert_eq!(port, 80);
        assert_eq!(path, "/");
    }

    #[test]
    fn url_parsing_errors() {
        assert!(parse_url("ftp://x").is_err());
        assert!(parse_url("no-scheme").is_err());
    }

    // Живой сетевой запрос в тестах не делаем: CI без гарантированного
    // интернета; корректность транспорта проверяется интеграцией на Windows.
    #[cfg(not(windows))]
    #[test]
    fn transport_unavailable_off_windows() {
        use crate::core::http::{HttpTransport, Method, Request, UnavailableTransport};
        let request = Request::get("https://example.com");
        assert!(UnavailableTransport.send(&request).is_err());
        assert_eq!(request.method, Method::Get);
    }
}
