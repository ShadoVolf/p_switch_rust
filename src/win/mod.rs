//! Windows-слой: хук клавиатуры, эмуляция ввода, буфер обмена, переключение
//! раскладки, ручные операции над выделением, HTTP-транспорт (WinHTTP),
//! DPAPI-шифрование ключей, трей и диалоги (этап 5).
//!
//! Чистая логика ([`WordBuffer`](keyboard_hook::WordBuffer),
//! [`ClipboardHistory`](clipboard::ClipboardHistory),
//! [`apply_case_pattern`](send_input::apply_case_pattern)) компилируется на
//! всех платформах и покрыта тестами; вызовы WinAPI доступны только на Windows
//! (`#[cfg(windows)]`) — на других ОС их просто нет на этапе компиляции.
//! Никакой логики принятия решений в win-слое нет.

pub mod clipboard;
#[cfg(windows)]
pub mod console;
#[cfg(windows)]
pub mod dialogs;
pub mod dpapi;
#[cfg(windows)]
pub mod ffi;
pub mod focus;
pub mod http;
pub mod keyboard_hook;
pub mod layout_switch;
pub mod manual_ops;
pub mod send_input;
#[cfg(windows)]
pub mod tray;
