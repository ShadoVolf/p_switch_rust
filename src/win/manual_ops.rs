//! Ручные операции над выделенным текстом: копировать, заменить, вставить.
//!
//! Схема «конвертировать выделенное» (Shift+Pause):
//! 1. Ctrl+C — выделение уходит в буфер обмена;
//! 2. текст читается (ядро решает, что с ним делать);
//! 3. результат кладётся в буфер;
//! 4. Ctrl+V — замена выделения вставкой;
//! 5. прежнее содержимое буфера восстанавливается.
//!
//! Захват выделенного идёт через Ctrl+C: в терминале это прерывает
//! программу — документированное ограничение (см. README). Только Windows.

#![cfg(windows)]

use crate::win::clipboard;
use crate::win::keyboard_hook::VK_CONTROL;
use crate::win::send_input::send_combo;

/// Ctrl+C и чтение результата из буфера (`None`, если выделения нет).
///
/// Буфер предварительно очищается (с восстановлением), чтобы различать
/// «выделения нет» и «выделение совпадает с прежним содержимым буфера».
#[cfg(windows)]
pub fn copy_selection(timeout_ms: u64) -> Option<String> {
    let guard = clipboard::temporary_text("")?;
    send_combo(&[VK_CONTROL, 'C' as u16]);
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms.max(20));
    loop {
        std::thread::sleep(std::time::Duration::from_millis(20));
        if let Some(text) = clipboard::get_text() {
            if !text.is_empty() {
                drop(guard);
                return Some(text);
            }
        }
        if std::time::Instant::now() >= deadline {
            return None;
        }
    }
}

/// Заменить выделение: положить `text` в буфер, Ctrl+V, восстановить буфер.
#[cfg(windows)]
pub fn paste_text(text: &str) -> bool {
    let snap = clipboard::snapshot();
    if !clipboard::set_text(text) {
        eprintln!("pswitcher: paste_text: не удалось записать в буфер");
        return false;
    }
    send_combo(&[VK_CONTROL, 'V' as u16]);
    // вернуть прежнее содержимое буфера
    std::thread::sleep(std::time::Duration::from_millis(80));
    clipboard::restore(&snap);
    true
}

/// Отправить Ctrl+V без записи в буфер (содержимое уже там).
#[cfg(windows)]
pub fn send_paste() -> bool {
    send_combo(&[VK_CONTROL, 'V' as u16]);
    true
}
