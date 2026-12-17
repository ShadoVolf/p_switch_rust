//! Windows-специфичный smoke-тест диалогов: окно настроек открывается в
//! выделенном потоке (не в потоке трея/хука) и закрывается без падения
//! процесса. Регрессия задачи 29: раньше цикл сообщений окна крутился в
//! вызывающем потоке и любая проблема там убивала приложение.
//!
//! В служебных сессиях без рабочего стола (некоторые CI-окружения) тест
//! аккуратно пропускает себя.

#![cfg(windows)]

use pswitcher::core::settings::Settings;
use pswitcher::win::ffi::{FindWindowW, PostMessageW, WM_CLOSE};
use std::ffi::c_void;
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Найти окно настроек по имени класса `PswSettingsDlg`.
fn find_settings_window() -> *mut c_void {
    let class: Vec<u16> = "PswSettingsDlg".encode_utf16().chain([0]).collect();
    unsafe { FindWindowW(class.as_ptr(), std::ptr::null()) }
}

/// Ждать появления окна (до `secs` секунд); `None` — не дождались.
fn wait_window(secs: u64) -> Option<*mut c_void> {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        let hwnd = find_settings_window();
        if !hwnd.is_null() {
            return Some(hwnd);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Ждать исчезновения окна (до `secs` секунд).
fn wait_window_gone(secs: u64) -> bool {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        if find_settings_window().is_null() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn settings_dialog_opens_and_closes_on_dedicated_thread() {
    // «Сохранить» мы не нажимаем (это UI-автоматизация), поэтому канал
    // нужен только чтобы убедиться: после закрытия крестиком настройки
    // НЕ применяются (on_saved не вызывается)
    let (saved_tx, saved_rx) = mpsc::channel::<Settings>();

    let opened =
        pswitcher::win::dialogs::edit_settings_detached(&Settings::default(), move |new| {
            let _ = saved_tx.send(new);
        });
    assert!(opened, "первый вызов должен открыть окно");

    // повторный вызов, пока окно живо, игнорируется
    assert!(
        !pswitcher::win::dialogs::edit_settings_detached(&Settings::default(), |_| ()),
        "повторный вызов при живом окне должен вернуть false"
    );

    let Some(hwnd) = wait_window(5) else {
        // без рабочего стола окно не создаётся: пропускаем (поток окна
        // завершится вместе с тестовым процессом)
        eprintln!("skip: окно настроек не появилось (нет рабочего стола)");
        return;
    };

    // закрыть крестиком: диалог должен завершиться, не унеся процесс
    unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
    assert!(
        wait_window_gone(5),
        "окно настроек должно закрыться после WM_CLOSE"
    );

    // после отмены настройки не применяются
    assert!(
        saved_rx.try_recv().is_err(),
        "после закрытия крестиком on_saved вызываться не должен"
    );

    // слот освободился: окно можно открыть снова и снова закрыть
    assert!(
        pswitcher::win::dialogs::edit_settings_detached(&Settings::default(), |_| ()),
        "после закрытия окна слот должен быть свободен"
    );
    if let Some(hwnd) = wait_window(5) {
        unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
        assert!(wait_window_gone(5), "второе окно тоже должно закрыться");
    }
}
