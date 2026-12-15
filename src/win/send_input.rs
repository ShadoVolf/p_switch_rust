//! Эмуляция ввода через `SendInput`: Backspace и печать Unicode.
//!
//! Используется для автозамены слова: стереть N символов, напечатать
//! исправленный текст. Все события помечаются `dwExtraInfo = INJECTED_MARKER`,
//! чтобы [`KeyboardHook`](crate::win::keyboard_hook::KeyboardHook) мог их
//! игнорировать (`LLKHF_INJECTED` тоже ставится системой, но маркер —
//! дополнительная страховка).
//!
//! Чистая логика ([`apply_case_pattern`], [`ReplacementSession`]) доступна на
//! всех платформах; вызовы SendInput — только на Windows.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Маркер в `dwExtraInfo` наших синтетических событий: `'PSWH'`.
pub const INJECTED_MARKER: usize = 0x5053_5748;

/// Python-семантика `str.isupper`: все cased-символы заглавные и есть хотя бы
/// один cased-символ.
fn py_isupper(s: &str) -> bool {
    let mut cased = false;
    for ch in s.chars() {
        if ch.is_lowercase() {
            return false;
        }
        if ch.is_uppercase() {
            cased = true;
        }
    }
    cased
}

/// Python-семантика `str.islower`.
fn py_islower(s: &str) -> bool {
    let mut cased = false;
    for ch in s.chars() {
        if ch.is_uppercase() {
            return false;
        }
        if ch.is_lowercase() {
            cased = true;
        }
    }
    cased
}

/// Перенести регистр с `source` на `target` (посимвольно, насколько возможно).
///
/// Если source целиком UPPER / lower / Title — применяем тот же режим.
/// Иначе — посимвольное сопоставление.
pub fn apply_case_pattern(source: &str, target: &str) -> String {
    if source.is_empty() || target.is_empty() {
        return target.to_string();
    }
    if py_isupper(source) {
        return target.to_uppercase();
    }
    if py_islower(source) {
        return target.to_lowercase();
    }
    let src: Vec<char> = source.chars().collect();
    let tgt: Vec<char> = target.chars().collect();
    // title-like: первая буква заглавная, остальные строчные
    let rest_is_lower: String = src[1..].iter().collect();
    if src[0].is_uppercase() && py_islower(&rest_is_lower) {
        let mut out = String::with_capacity(target.len());
        out.extend(tgt[0].to_uppercase());
        out.push_str(&tgt[1..].iter().collect::<String>().to_lowercase());
        return out;
    }
    // посимвольно
    let mut out = String::with_capacity(target.len());
    for (i, &ch) in tgt.iter().enumerate() {
        if i < src.len() {
            if src[i].is_uppercase() {
                out.extend(ch.to_uppercase());
            } else {
                out.extend(ch.to_lowercase());
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Сессия замены слова с возможностью отмены.
///
/// Пока идёт замена (backspaces + печать), любые «живые» (не injected) события
/// клавиатуры выставляют отмену; вызывающий код проверяет флаг перед/после
/// печати.
pub struct ReplacementSession {
    /// Сколько символов стираем.
    pub expected_len: usize,
    /// Что печатаем вместо.
    pub replacement: String,
    cancelled: AtomicBool,
}

impl ReplacementSession {
    /// Новая сессия замены.
    pub fn new(expected_len: usize, replacement: impl Into<String>) -> Self {
        Self {
            expected_len,
            replacement: replacement.into(),
            cancelled: AtomicBool::new(false),
        }
    }

    /// Пометить сессию отменённой.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    /// Сессия отменена живым вводом пользователя?
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

/// Глобальная активная сессия — хук может отменить её при реальном вводе.
static ACTIVE: Mutex<Option<Arc<ReplacementSession>>> = Mutex::new(None);

/// Активная сессия замены (если идёт).
pub fn get_active_replacement() -> Option<Arc<ReplacementSession>> {
    ACTIVE.lock().ok().and_then(|active| active.clone())
}

/// Вызывается из хука при реальном вводе пользователя во время замены.
pub fn cancel_active_replacement() {
    if let Some(session) = get_active_replacement() {
        session.cancel();
    }
}

// --- Windows: SendInput ---

#[cfg(windows)]
mod win_impl {
    use super::INJECTED_MARKER;
    use crate::win::ffi::*;
    use std::sync::Arc;

    const VK_BACK: u16 = 0x08;

    fn kb_input(vk: u16, scan: u16, flags: DWORD) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            u: INPUTUNION {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: scan,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: INJECTED_MARKER,
                },
            },
        }
    }

    /// Отправить массив INPUT; возвращает число реально отправленных событий.
    fn send(inputs: &[INPUT]) -> u32 {
        if inputs.is_empty() {
            return 0;
        }
        let sent = unsafe {
            SendInput(
                inputs.len() as UINT,
                inputs.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            )
        };
        if sent != inputs.len() as u32 {
            let err = unsafe { GetLastError() };
            eprintln!(
                "pswitcher: SendInput: отправлено {}/{}, GetLastError={err}",
                sent,
                inputs.len()
            );
        }
        sent
    }

    /// Отправить `count` нажатий Backspace. Возвращает число отправленных INPUT.
    pub fn send_backspaces(count: usize) -> u32 {
        let mut events = Vec::with_capacity(count * 2);
        for _ in 0..count {
            events.push(kb_input(VK_BACK, 0, 0));
            events.push(kb_input(VK_BACK, 0, KEYEVENTF_KEYUP));
        }
        send(&events)
    }

    /// Напечатать Unicode-строку через `KEYEVENTF_UNICODE`
    /// (UTF-16 code units, суррогатные пары — вне-BMP символы).
    pub fn send_unicode(text: &str) -> u32 {
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut events = Vec::with_capacity(units.len() * 2);
        for code in units {
            events.push(kb_input(0, code, KEYEVENTF_UNICODE));
            events.push(kb_input(0, code, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
        }
        send(&events)
    }

    /// Одно нажатие/отпускание VK.
    pub fn send_vk(vk: u16, up: bool, extended: bool) -> u32 {
        let mut flags = if up { KEYEVENTF_KEYUP } else { 0 };
        if extended {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        send(&[kb_input(vk, 0, flags)])
    }

    /// Нажать сочетание: все VK вниз по порядку, вверх — в обратном
    /// (например, `[0x11, 0x43]` — Ctrl+C).
    pub fn send_combo(vks: &[u16]) -> u32 {
        if vks.is_empty() {
            return 0;
        }
        let mut events: Vec<INPUT> = vks.iter().map(|&vk| kb_input(vk, 0, 0)).collect();
        for &vk in vks.iter().rev() {
            events.push(kb_input(vk, 0, KEYEVENTF_KEYUP));
        }
        send(&events)
    }

    /// Стереть `char_count` символов и напечатать `new_text`.
    ///
    /// Возвращает `true`, если замена дошла до конца без отмены живым вводом.
    /// `delay_ms` — пауза между backspace-блоком и печатью (обычно 0).
    pub(super) fn replace_word_impl(
        session: Arc<super::ReplacementSession>,
        char_count: usize,
        new_text: &str,
        delay_ms: u64,
    ) -> bool {
        if char_count > 0 {
            send_backspaces(char_count);
        }
        if session.is_cancelled() {
            return false;
        }
        if delay_ms > 0 {
            std::thread::sleep(std::time::Duration::from_millis(delay_ms));
        }
        if session.is_cancelled() {
            return false;
        }
        send_unicode(new_text);
        !session.is_cancelled()
    }
}

#[cfg(windows)]
pub use win_impl::{send_backspaces, send_combo, send_unicode, send_vk};

/// Стереть `char_count` символов и напечатать `new_text`.
///
/// Возвращает `true`, если замена дошла до конца без отмены живым вводом.
/// `delay_ms` — пауза между backspace-блоком и печатью (обычно 0).
/// Доступно только на Windows.
#[cfg(windows)]
pub fn replace_word(char_count: usize, new_text: &str, delay_ms: u64) -> bool {
    let session = Arc::new(ReplacementSession::new(char_count, new_text));
    if let Ok(mut active) = ACTIVE.lock() {
        *active = Some(Arc::clone(&session));
    }
    let result = win_impl::replace_word_impl(Arc::clone(&session), char_count, new_text, delay_ms);
    if let Ok(mut active) = ACTIVE.lock() {
        if active
            .as_ref()
            .is_some_and(|cur| Arc::ptr_eq(cur, &session))
        {
            *active = None;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacement_session_cancel() {
        let s = ReplacementSession::new(6, "привет");
        assert!(!s.is_cancelled());
        s.cancel();
        assert!(s.is_cancelled());
    }

    #[test]
    fn cancel_without_active_is_safe() {
        cancel_active_replacement();
        assert!(get_active_replacement().is_none());
    }
}
