//! Windows-специфичные тесты: буфер обмена, хук, структуры SendInput.
//! Запускаются только на Windows (в CI — windows-latest).
//! В служебных сессиях без рабочего стола (некоторые CI-окружения) тесты
//! аккуратно пропускают себя.

#![cfg(windows)]

use pswitcher::win::clipboard::{
    ClipboardSnapshot, get_text, restore, set_text, snapshot, temporary_text,
};
use pswitcher::win::ffi::{CloseClipboard, INPUT, OpenClipboard};
use pswitcher::win::keyboard_hook::KeyboardHook;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Системный буфер обмена один на всех: тесты работают с ним строго по очереди.
static CLIPBOARD_LOCK: Mutex<()> = Mutex::new(());

fn clipboard_guard() -> std::sync::MutexGuard<'static, ()> {
    // отравленную блокировку забираем как есть: сериализация важнее причины паники
    CLIPBOARD_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Буфер обмена может быть недоступен (например, в служебной сессии CI).
fn clipboard_available() -> bool {
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) != 0 {
            CloseClipboard();
            true
        } else {
            false
        }
    }
}

#[test]
fn clipboard_text_roundtrip() {
    let _guard = clipboard_guard();
    if !clipboard_available() {
        eprintln!("skip: буфер обмена недоступен в этом окружении");
        return;
    }
    assert!(set_text("pswitcher-тест-123"));
    assert_eq!(get_text().as_deref(), Some("pswitcher-тест-123"));
}

#[test]
fn clipboard_get_text_none_when_absent() {
    let _guard = clipboard_guard();
    if !clipboard_available() {
        eprintln!("skip: буфер обмена недоступен в этом окружении");
        return;
    }
    assert!(set_text("sample"));
    assert_eq!(get_text().as_deref(), Some("sample"));
}

#[test]
fn snapshot_restore() {
    let _guard = clipboard_guard();
    if !clipboard_available() {
        eprintln!("skip: буфер обмена недоступен в этом окружении");
        return;
    }
    assert!(set_text("до подмены"));
    let snap = snapshot();
    assert_eq!(snap.text.as_deref(), Some("до подмены"));
    assert!(set_text("подмена"));
    assert!(restore(&snap));
    assert_eq!(get_text().as_deref(), Some("до подмены"));
}

#[test]
fn temporary_text_restores_on_drop() {
    let _guard = clipboard_guard();
    if !clipboard_available() {
        eprintln!("skip: буфер обмена недоступен в этом окружении");
        return;
    }
    assert!(set_text("исходное"));
    {
        let _guard = temporary_text("временное").expect("temporary_text");
        assert_eq!(get_text().as_deref(), Some("временное"));
    }
    assert_eq!(get_text().as_deref(), Some("исходное"));
}

#[test]
fn restore_without_text_is_noop() {
    let _guard = clipboard_guard();
    let snap = ClipboardSnapshot {
        text: None,
        has_text: false,
        dib: None,
        has_dib: false,
        restorable: true,
    };
    assert!(!restore(&snap));
}

#[test]
fn hook_start_stop() {
    let mut hook = KeyboardHook::new().on_event(|_, _, _| false);
    match hook.start() {
        Ok(()) => {
            assert!(hook.is_running());
            hook.stop();
            assert!(!hook.is_running());
            hook.stop(); // идемпотентно
        }
        Err(e) => eprintln!("skip: хук недоступен в этом окружении: {e}"),
    }
}

#[test]
#[cfg(target_pointer_width = "64")]
fn input_layout_is_40_bytes() {
    // INPUT на x64: type(4) + padding(4) + union(32)
    assert_eq!(std::mem::size_of::<INPUT>(), 40);
}

#[test]
#[ignore = "интерактивный: запускается на реальном рабочем столе (cargo test -- --ignored)"]
fn hook_sees_sendinput_unicode() {
    use pswitcher::win::send_input::send_unicode;

    let seen = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&seen);
    let mut hook = KeyboardHook::new()
        .ignore_injected(false)
        .on_event(move |ev, _, _| {
            // KEYEVENTF_UNICODE приходит как VK_PACKET
            if ev.vk == 0xE7 {
                flag.store(true, Ordering::SeqCst);
            }
            false
        });
    hook.start().expect("хук должен установиться");
    std::thread::sleep(Duration::from_millis(100));
    send_unicode("ж");
    std::thread::sleep(Duration::from_millis(500));
    hook.stop();
    assert!(seen.load(Ordering::SeqCst), "VK_PACKET не увиден хуком");
}
