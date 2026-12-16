//! Переключение раскладки клавиатуры Windows EN ↔ RU.
//!
//! Используется `WM_INPUTLANGCHANGEREQUEST` к foreground-окну: это
//! корректный способ сменить раскладку программно (без эмуляции Alt+Shift,
//! которая зависит от настроек пользователя и портит состояние
//! модификаторов). Только Windows.

use crate::core::layout::Language;

/// HKL раскладок (старшее слово — устройство, младшее — язык).
pub const HKL_EN_US: usize = 0x0409_0409;
pub const HKL_RU_RU: usize = 0x0419_0419;

/// HKL запрошенной раскладки.
#[cfg(windows)]
fn hkl(lang: Language) -> usize {
    match lang {
        Language::En => HKL_EN_US,
        Language::Ru => HKL_RU_RU,
    }
}

/// Переключить раскладку активного окна на `lang` (en/ru).
///
/// Возвращает `true`, если сообщение отправлено. Окон без реакции (консоли
/// старых версий, некоторые игры) может не быть — документированное
/// ограничение. Только Windows; на других платформах — `false`.
pub fn switch_layout(lang: Language) -> bool {
    #[cfg(windows)]
    {
        unsafe {
            let hwnd = crate::win::ffi::GetForegroundWindow();
            if hwnd.is_null() {
                eprintln!("pswitcher: switch_layout: нет активного окна");
                return false;
            }
            let posted = crate::win::ffi::PostMessageW(
                hwnd,
                crate::win::ffi::WM_INPUTLANGCHANGEREQUEST,
                0,
                hkl(lang) as crate::win::ffi::LPARAM,
            );
            posted != 0
        }
    }
    #[cfg(not(windows))]
    {
        let _ = lang;
        false
    }
}

/// Переключить раскладку на противоположную (EN ↔ RU).
pub fn toggle_layout(current: Language) -> bool {
    switch_layout(current.other())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hkl_values() {
        // HKL: младшее слово — LANGID раскладки (как в keyboard_hook)
        assert_eq!(HKL_EN_US & 0xFFFF, 0x0409); // LANG_EN_US
        assert_eq!(HKL_RU_RU & 0xFFFF, 0x0419); // LANG_RU_RU
        assert_eq!(HKL_EN_US, 0x0409_0409);
        assert_eq!(HKL_RU_RU, 0x0419_0419);
    }

    // switch_layout на Windows отправляет реальное сообщение в активное окно:
    // в CI без рабочего стола это либо нет окна, либо окно без реакции;
    // платформонезависительно проверяем только таблицу HKL.
    #[cfg(not(windows))]
    #[test]
    fn switch_layout_noop_off_windows() {
        assert!(!switch_layout(Language::En));
        assert!(!toggle_layout(Language::Ru));
    }
}
