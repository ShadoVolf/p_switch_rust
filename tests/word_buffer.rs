//! Тесты WordBuffer и логики прокорма буфера (платформонезависимая часть
//! хука).

use pswitcher::win::keyboard_hook::{
    EventKind, KeyboardHook, VK_BACK, VK_LCONTROL, VK_LEFT, VK_LMENU, VK_RETURN, VK_SHIFT,
    VK_SPACE, WordBuffer,
};

#[test]
fn word_buffer_push_letters() {
    let mut buf = WordBuffer::new();
    for vk in [0x47, 0x48, 0x42, 0x44, 0x54, 0x4E] {
        buf.push(vk); // G H B D T N
    }
    assert_eq!(buf.vks(), vec![0x47, 0x48, 0x42, 0x44, 0x54, 0x4E]);
    assert_eq!(buf.length(), 6);
}

#[test]
fn word_buffer_backspace() {
    let mut buf = WordBuffer::new();
    buf.push(0x41);
    buf.push(0x42);
    buf.push(VK_BACK);
    assert_eq!(buf.vks(), vec![0x41]);
}

#[test]
fn word_buffer_breaker_returns_and_clears() {
    let mut buf = WordBuffer::new();
    buf.push(0x41);
    buf.push(0x42);
    let word = buf.on_breaker();
    assert_eq!(word, vec![0x41, 0x42]);
    assert_eq!(buf.length(), 0);
}

#[test]
fn word_buffer_modifiers_ignored() {
    let mut buf = WordBuffer::new();
    buf.push(0x41);
    buf.push(VK_SHIFT);
    buf.push(0x42);
    assert_eq!(buf.vks(), vec![0x41, 0x42]);
}

#[test]
fn word_buffer_arrow_clears() {
    let mut buf = WordBuffer::new();
    buf.push(0x41);
    buf.push(VK_LEFT);
    assert_eq!(buf.length(), 0);
}

#[test]
fn word_buffer_max_len() {
    let mut buf = WordBuffer::with_max_len(3);
    for vk in [0x41, 0x42, 0x43, 0x44] {
        buf.push(vk);
    }
    assert_eq!(buf.vks(), vec![0x42, 0x43, 0x44]);
}

#[test]
fn word_buffer_space_is_breaker_not_pushed() {
    let mut buf = WordBuffer::new();
    buf.push(0x41);
    // push не добавляет breaker
    buf.push(VK_SPACE);
    assert_eq!(buf.vks(), vec![0x41]);
    let word = buf.on_breaker();
    assert_eq!(word, vec![0x41]);
}

#[test]
fn feed_buffer_plain_typing_fills_buffer() {
    let hook = KeyboardHook::new();
    for vk in [0x47, 0x48, 0x42] {
        assert!(hook.feed_buffer(EventKind::Down, vk).is_none()); // G H B
    }
    assert_eq!(hook.buffer_vks(), vec![0x47, 0x48, 0x42]);
}

#[test]
fn feed_buffer_breaker_returns_word() {
    let hook = KeyboardHook::new();
    hook.feed_buffer(EventKind::Down, 0x41);
    assert_eq!(
        hook.feed_buffer(EventKind::Down, VK_SPACE),
        Some(vec![0x41])
    );
    assert_eq!(hook.buffer_len(), 0);
    // пустой буфер по разделителю — None
    assert_eq!(hook.feed_buffer(EventKind::Down, VK_RETURN), None);
}

#[test]
fn feed_buffer_ctrl_letter_clears_buffer() {
    // Ctrl+C посреди слова — команда: слово сбрасывается
    let hook = KeyboardHook::new();
    hook.feed_buffer(EventKind::Down, 0x41);
    hook.feed_buffer(EventKind::Down, 0x42);
    hook.feed_buffer(EventKind::Down, VK_LCONTROL);
    assert_eq!(hook.feed_buffer(EventKind::Down, 0x43), None);
    assert_eq!(hook.buffer_len(), 0);
    hook.feed_buffer(EventKind::Up, VK_LCONTROL);
}

#[test]
fn feed_buffer_ctrl_alt_hotkey_clears_buffer() {
    // Ctrl+Alt+L: буква L в буфер не попадает
    let hook = KeyboardHook::new();
    hook.feed_buffer(EventKind::Down, 0x41);
    hook.feed_buffer(EventKind::Down, VK_LCONTROL);
    hook.feed_buffer(EventKind::Down, VK_LMENU);
    assert_eq!(hook.feed_buffer(EventKind::Down, 0x4C), None); // 'L'
    assert_eq!(hook.buffer_len(), 0);
    hook.feed_buffer(EventKind::Up, VK_LCONTROL);
    hook.feed_buffer(EventKind::Up, VK_LMENU);
}

#[test]
fn feed_buffer_shift_typing_kept() {
    // Shift+буква — заглавная буква слова, не команда
    let hook = KeyboardHook::new();
    hook.feed_buffer(EventKind::Down, VK_SHIFT);
    assert_eq!(hook.feed_buffer(EventKind::Down, 0x41), None);
    assert_eq!(hook.buffer_vks(), vec![0x41]);
    hook.feed_buffer(EventKind::Up, VK_SHIFT);
}

#[test]
fn feed_buffer_modifiers_released() {
    let hook = KeyboardHook::new();
    hook.feed_buffer(EventKind::Down, VK_LCONTROL);
    hook.feed_buffer(EventKind::Up, VK_LCONTROL);
    hook.feed_buffer(EventKind::Down, 0x41);
    assert_eq!(hook.buffer_vks(), vec![0x41]);
}

#[test]
fn feed_buffer_up_events_do_not_fill() {
    let hook = KeyboardHook::new();
    assert_eq!(hook.feed_buffer(EventKind::Up, VK_RETURN), None);
    assert_eq!(hook.buffer_len(), 0);
}

#[test]
fn hook_not_running_without_start() {
    let hook = KeyboardHook::new();
    assert!(!hook.is_running());
    // stop без start безопасен
    let mut hook = hook;
    hook.stop();
    assert!(!hook.is_running());
}
