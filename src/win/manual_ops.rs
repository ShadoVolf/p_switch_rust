//! Ручные операции над выделенным текстом: копировать, заменить, вставить.
//!
//! Схема «конвертировать выделенное» (Shift+Pause):
//! 1. физически зажатые модификаторы отпускаются (Shift+Pause иначе даёт
//!    приложению Ctrl+Shift+C — копирования нет, Python-баг #27);
//! 2. Ctrl+C — выделение уходит в буфер обмена;
//! 3. текст читается (ядро решает, что с ним делать);
//! 4. результат кладётся в буфер;
//! 5. Ctrl+V — замена выделения вставкой;
//! 6. прежнее содержимое буфера восстанавливается, модификаторы возвращаются.
//!
//! Захват выделенного идёт через Ctrl+C: в терминале это прерывает
//! программу — документированное ограничение (см. README). Только Windows.

#![cfg(windows)]

use crate::win::clipboard;
use crate::win::keyboard_hook::VK_CONTROL;
use crate::win::send_input::{release_user_modifiers, restore_user_modifiers, send_combo};

/// Пауза между Ctrl+V и восстановлением прежнего буфера (мс).
///
/// Вставка обрабатывается приложением асинхронно: восстановление буфера
/// раньше, чем приложение прочитало его, вставляет ПРЕЖНЕЕ содержимое —
/// выделенный текст заменяется чужим/старым («текст пропадает», странные
/// отскоки в Outlook 2016, Python-баг #38). Пауза даёт приложению время
/// забрать наш текст до возврата старого содержимого.
const PASTE_RESTORE_DELAY_MS: u64 = 350;

/// Ctrl+C и чтение результата из буфера (`None`, если выделения нет).
///
/// Буфер предварительно очищается (с восстановлением), чтобы различать
/// «выделения нет» и «выделение совпадает с прежним содержимым буфера».
/// Физически зажатые модификаторы (Shift у Shift+Pause, Alt у Ctrl+Alt+L)
/// отпускаются перед Ctrl+C и возвращаются после — иначе приложение видит
/// Ctrl+Shift+C/Ctrl+Alt+C и копирование не происходит.
///
/// Буфер с невосстановимым содержимым (скопированные файлы CF_HDROP и
/// прочие форматы вне текста/картинки) не трогается вовсе: прежняя версия
/// опустошала его и восстанавливала только текст — файлы терялись,
/// «Вставить» в Проводнике оставался неактивным (#37). Инжектированный
/// Ctrl+C по выделенным файлам сам копирует их — поэтому проба отступает
/// ещё до Ctrl+C.
#[cfg(windows)]
pub fn copy_selection(timeout_ms: u64) -> Option<String> {
    let released = release_user_modifiers();
    let result = copy_selection_inner(timeout_ms);
    restore_user_modifiers(&released);
    result
}

#[cfg(windows)]
fn copy_selection_inner(timeout_ms: u64) -> Option<String> {
    let snap = clipboard::snapshot();
    if !snap.restorable {
        eprintln!("pswitcher: проба выделения пропущена: в буфере чужие форматы (файлы?)");
        return None;
    }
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
///
/// Модификаторы отпускаются и возвращаются: Ctrl+Shift+V (Shift+Pause)
/// в части приложений — «вставить без форматирования» или ничего.
/// Буфер с чужими форматами (файлы CF_HDROP) не трогается: замена
/// уничтожила бы скопированные файлы (#37) — возвращается `false`,
/// выделение остаётся как было.
#[cfg(windows)]
pub fn paste_text(text: &str) -> bool {
    let released = release_user_modifiers();
    let result = paste_text_inner(text);
    restore_user_modifiers(&released);
    result
}

#[cfg(windows)]
fn paste_text_inner(text: &str) -> bool {
    let snap = clipboard::snapshot();
    if !snap.restorable {
        eprintln!("pswitcher: вставка отменена: в буфере чужие форматы (файлы?)");
        return false;
    }
    if !clipboard::set_text(text) {
        eprintln!("pswitcher: paste_text: не удалось записать в буфер");
        return false;
    }
    send_combo(&[VK_CONTROL, 'V' as u16]);
    // вернуть прежнее содержимое буфера ПОСЛЕ того, как приложение
    // успеет забрать наш текст (см. PASTE_RESTORE_DELAY_MS)
    std::thread::sleep(std::time::Duration::from_millis(PASTE_RESTORE_DELAY_MS));
    clipboard::restore(&snap);
    true
}

/// Отправить Ctrl+V без записи в буфер (содержимое уже там).
#[cfg(windows)]
pub fn send_paste() -> bool {
    send_combo(&[VK_CONTROL, 'V' as u16]);
    true
}
