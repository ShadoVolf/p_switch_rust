//! Контекст фокуса активного окна: hwnd фокуса и позиция каретки.
//!
//! `GetGUIThreadInfo` (user32) читает окно, владеющее фокусом клавиатуры, и
//! прямоугольник системной каретки в координатах клиента. По контексту между
//! нажатиями клавиш видно два события, невидимых для буфера слова:
//!
//! * пользователь перешёл в другое поле или окно (изменился hwnd фокуса):
//!   в Outlook 2016 это поля «Кому» / «Тема» / тело письма;
//! * пользователь переставил каретку кликом мыши внутри того же поля
//!   (позиция прыгнула дальше, чем уходит при обычном наборе).
//!
//! Оба события обязаны сбрасывать набранное слово: автозамена стирает ровно
//! слово из буфера, и слово, набранное «до клика», больше не принадлежит
//! текущей позиции каретки — иначе откат стирает соседние слова (Python-баг
//! #38, «отскоки текста в Outlook 2016»).
//!
//! На non-Windows и при ошибках WinAPI контекст — `None`: детектор молча
//! выключается (замены не блокируются, буфер живёт как раньше). Редакторы,
//! рисующие собственную каретку и не отдающие прямоугольник (высота 0),
//! распознаются только по смене hwnd фокуса: прыжок каретки внутри такого
//! поля не виден — документированное ограничение.

/// Контекст фокуса: (hwnd фокуса, x каретки, y каретки, высота каретки).
///
/// Чистые числа — `Copy + Send + Sync`, передаётся между потоками без
/// ограничений; сравнение — точное (`focus_matches`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FocusContext {
    pub hwnd: usize,
    pub x: i32,
    pub y: i32,
    pub height: i32,
}

/// Тот же контекст фокуса? `None` (неизвестен) — совпадение.
///
/// Проверка перед стиранием слова отказывает только в безопасную сторону:
/// неизвестный контекст (`None`) считается совпадением и ничего не
/// блокирует, расхождение — `false`, замена отменяется.
pub fn focus_matches(expected: Option<FocusContext>, current: Option<FocusContext>) -> bool {
    match (expected, current) {
        (Some(a), Some(b)) => a == b,
        _ => true,
    }
}

/// Windows: чтение контекста фокуса через `GetGUIThreadInfo`.
#[cfg(windows)]
pub fn get_focus_context() -> Option<FocusContext> {
    use crate::win::ffi::{
        GUITHREADINFO, GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId,
    };
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return None;
        }
        let tid = GetWindowThreadProcessId(hwnd, std::ptr::null_mut());
        if tid == 0 {
            return None;
        }
        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            flags: 0,
            hwndActive: std::ptr::null_mut(),
            hwndFocus: std::ptr::null_mut(),
            hwndCapture: std::ptr::null_mut(),
            hwndMenuOwner: std::ptr::null_mut(),
            hwndMoveSize: std::ptr::null_mut(),
            hwndCaret: std::ptr::null_mut(),
            rcCaret: crate::win::ffi::RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
        };
        if GetGUIThreadInfo(tid, &mut info) == 0 {
            return None;
        }
        Some(FocusContext {
            hwnd: info.hwndFocus as usize,
            x: info.rcCaret.left,
            y: info.rcCaret.top,
            height: info.rcCaret.bottom - info.rcCaret.top,
        })
    }
}

/// Вне Windows контекст фокуса недоступен (детектор молча выключен).
#[cfg(not(windows))]
pub fn get_focus_context() -> Option<FocusContext> {
    None
}

/// Детектор смены фокуса и прыжков каретки между нажатиями клавиш.
///
/// [`note`](Self::note) возвращает `true`, если с прошлого вызова контекст
/// изменился: другой hwnd фокуса (переход в другое поле/окно) или каретка
/// ушла дальше, чем сдвигается при наборе (клик мышью внутри поля). Пороги
/// масштабируются высотой каретки — высотой строки текущего шрифта: одно
/// нажатие сдвигает каретку примерно на половину высоты строки, клик — на
/// произвольное расстояние. При нулевой высоте (редактор не отдаёт каретку)
/// распознаётся только смена поля.
#[derive(Debug, Default)]
pub struct FocusChangeDetector {
    prev: Option<FocusContext>,
}

impl FocusChangeDetector {
    /// Порог по X: высота строки * 2.5 (около 5 символов набора).
    const DX_PER_HEIGHT: f64 = 2.5;
    /// Минимальные пороги, пока высота каретки неизвестна (в пикселях).
    const MIN_DX: i32 = 24;
    const MIN_DY: i32 = 4;

    /// Зафиксировать контекст; `true` — он изменился с прошлого раза.
    pub fn note(&mut self, ctx: Option<FocusContext>) -> bool {
        let Some(ctx) = ctx else {
            // контекст недоступен: не мешаем набору, следующее успешное
            // чтение считается «первым» и не даёт ложного изменения
            self.prev = None;
            return false;
        };
        let Some(prev) = self.prev.replace(ctx) else {
            return false;
        };
        if ctx.hwnd != prev.hwnd {
            return true; // другой контрол с фокусом (поле/окно)
        }
        let dx = (ctx.x - prev.x).abs();
        let dy = (ctx.y - prev.y).abs();
        let line_h = ctx.height.max(prev.height).max(0);
        let dx_limit = ((line_h as f64 * Self::DX_PER_HEIGHT) as i32).max(Self::MIN_DX);
        let dy_limit = (line_h / 2).max(Self::MIN_DY);
        dx > dx_limit || dy > dy_limit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(hwnd: usize, x: i32, y: i32, h: i32) -> Option<FocusContext> {
        Some(FocusContext {
            hwnd,
            x,
            y,
            height: h,
        })
    }

    #[test]
    fn first_context_is_not_a_change() {
        let mut d = FocusChangeDetector::default();
        assert!(!d.note(ctx(1, 10, 10, 16)));
    }

    #[test]
    fn typing_step_is_not_a_change() {
        let mut d = FocusChangeDetector::default();
        d.note(ctx(1, 10, 10, 16));
        // одно нажатие сдвигает каретку на несколько пикселей
        assert!(!d.note(ctx(1, 14, 10, 16)));
        assert!(!d.note(ctx(1, 18, 10, 16)));
    }

    #[test]
    fn focus_hwnd_change_is_a_change() {
        let mut d = FocusChangeDetector::default();
        d.note(ctx(1, 10, 10, 16));
        assert!(d.note(ctx(2, 10, 10, 16)));
    }

    #[test]
    fn caret_jump_is_a_change() {
        let mut d = FocusChangeDetector::default();
        d.note(ctx(1, 10, 10, 16));
        // клик внутри поля: каретка ушла на 100 пикселей
        assert!(d.note(ctx(1, 110, 10, 16)));
        // возврат к набору: снова обычный шаг
        assert!(!d.note(ctx(1, 114, 10, 16)));
    }

    #[test]
    fn vertical_jump_is_a_change() {
        let mut d = FocusChangeDetector::default();
        d.note(ctx(1, 10, 10, 16));
        assert!(d.note(ctx(1, 10, 40, 16)));
    }

    #[test]
    fn none_resets_detector() {
        let mut d = FocusChangeDetector::default();
        d.note(ctx(1, 10, 10, 16));
        d.note(None);
        // после None следующее чтение — «первое», без ложного изменения
        assert!(!d.note(ctx(1, 500, 500, 16)));
    }

    #[test]
    fn focus_matches_safe_side() {
        let a = ctx(1, 0, 0, 16);
        let b = ctx(1, 0, 0, 16);
        let c = ctx(1, 50, 0, 16);
        assert!(focus_matches(a, b));
        assert!(!focus_matches(a, c));
        // неизвестный контекст не блокирует замену
        assert!(focus_matches(None, c));
        assert!(focus_matches(a, None));
        assert!(focus_matches(None, None));
    }
}
