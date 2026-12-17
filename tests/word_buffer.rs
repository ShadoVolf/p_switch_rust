//! Тесты WordBuffer и логики прокорма буфера (платформонезависимая часть
//! хука). Задача 33: буфер хранит и посимвольный регистр (Python-баг #42),
//! смена фокуса сбрасывает слово (#38).

use pswitcher::win::keyboard_hook::{
    EventKind, KeyboardHook, VK_BACK, VK_LCONTROL, VK_LEFT, VK_LMENU, VK_RETURN, VK_SHIFT,
    VK_SPACE, WordBuffer,
};

#[test]
fn word_buffer_push_letters() {
    let mut buf = WordBuffer::new();
    for vk in [0x47, 0x48, 0x42, 0x44, 0x54, 0x4E] {
        buf.push(vk, false); // G H B D T N
    }
    assert_eq!(buf.vks(), vec![0x47, 0x48, 0x42, 0x44, 0x54, 0x4E]);
    assert_eq!(buf.length(), 6);
}

#[test]
fn word_buffer_stores_uppers() {
    let mut buf = WordBuffer::new();
    buf.push(0x47, true);
    buf.push(0x48, false);
    buf.push(0x42, true);
    let chunk = buf.on_breaker();
    assert_eq!(chunk.vks, vec![0x47, 0x48, 0x42]);
    assert_eq!(chunk.uppers, vec![true, false, true]);
}

#[test]
fn word_buffer_backspace() {
    let mut buf = WordBuffer::new();
    buf.push(0x41, false);
    buf.push(0x42, true);
    buf.push(VK_BACK, false);
    let chunk = buf.on_breaker();
    assert_eq!(chunk.vks, vec![0x41]);
    assert_eq!(chunk.uppers, vec![false]);
}

#[test]
fn word_buffer_breaker_returns_and_clears() {
    let mut buf = WordBuffer::new();
    buf.push(0x41, false);
    buf.push(0x42, false);
    let word = buf.on_breaker();
    assert_eq!(word.vks, vec![0x41, 0x42]);
    assert_eq!(buf.length(), 0);
}

#[test]
fn word_buffer_modifiers_ignored() {
    let mut buf = WordBuffer::new();
    buf.push(0x41, false);
    buf.push(VK_SHIFT, false);
    buf.push(0x42, false);
    assert_eq!(buf.vks(), vec![0x41, 0x42]);
}

#[test]
fn word_buffer_arrow_clears() {
    let mut buf = WordBuffer::new();
    buf.push(0x41, false);
    buf.push(VK_LEFT, false);
    assert_eq!(buf.length(), 0);
}

#[test]
fn word_buffer_max_len() {
    let mut buf = WordBuffer::with_max_len(3);
    for vk in [0x41, 0x42, 0x43, 0x44] {
        buf.push(vk, false);
    }
    assert_eq!(buf.vks(), vec![0x42, 0x43, 0x44]);
}

#[test]
fn word_buffer_space_is_breaker_not_pushed() {
    let mut buf = WordBuffer::new();
    buf.push(0x41, false);
    // push не добавляет breaker
    buf.push(VK_SPACE, false);
    assert_eq!(buf.vks(), vec![0x41]);
    let word = buf.on_breaker();
    assert_eq!(word.vks, vec![0x41]);
}

#[test]
fn feed_buffer_plain_typing_fills_buffer() {
    let hook = KeyboardHook::new();
    for vk in [0x47, 0x48, 0x42] {
        assert!(
            hook.feed_buffer(EventKind::Down, vk, false, false)
                .is_none()
        ); // G H B
    }
    assert_eq!(hook.buffer_vks(), vec![0x47, 0x48, 0x42]);
}

#[test]
fn feed_buffer_breaker_returns_word_with_uppers() {
    let hook = KeyboardHook::new();
    hook.feed_buffer(EventKind::Down, 0x41, false, false);
    // Shift зажат к моменту нажатия
    hook.feed_buffer(EventKind::Down, VK_SHIFT, false, false);
    hook.feed_buffer(EventKind::Down, 0x42, false, false);
    hook.feed_buffer(EventKind::Up, VK_SHIFT, false, false);
    let chunk = hook.feed_buffer(EventKind::Down, VK_SPACE, false, false);
    let chunk = chunk.expect("слово по разделителю");
    assert_eq!(chunk.vks, vec![0x41, 0x42]);
    assert_eq!(chunk.uppers, vec![false, true]);
    assert_eq!(hook.buffer_len(), 0);
    // пустой буфер по разделителю — None
    assert_eq!(
        hook.feed_buffer(EventKind::Down, VK_RETURN, false, false),
        None
    );
}

#[test]
fn feed_buffer_caps_lock_marks_upper() {
    let hook = KeyboardHook::new();
    hook.feed_buffer(EventKind::Down, 0x41, true, false);
    let chunk = hook
        .feed_buffer(EventKind::Down, VK_SPACE, true, false)
        .expect("слово");
    assert_eq!(chunk.uppers, vec![true]);
}

#[test]
fn feed_buffer_ctrl_letter_clears_buffer() {
    // Ctrl+C посреди слова — команда: слово сбрасывается
    let hook = KeyboardHook::new();
    hook.feed_buffer(EventKind::Down, 0x41, false, false);
    hook.feed_buffer(EventKind::Down, 0x42, false, false);
    hook.feed_buffer(EventKind::Down, VK_LCONTROL, false, false);
    assert_eq!(hook.feed_buffer(EventKind::Down, 0x43, false, false), None);
    assert_eq!(hook.buffer_len(), 0);
    hook.feed_buffer(EventKind::Up, VK_LCONTROL, false, false);
}

#[test]
fn feed_buffer_ctrl_alt_hotkey_clears_buffer() {
    // Ctrl+Alt+L: буква L в буфер не попадает
    let hook = KeyboardHook::new();
    hook.feed_buffer(EventKind::Down, 0x41, false, false);
    hook.feed_buffer(EventKind::Down, VK_LCONTROL, false, false);
    hook.feed_buffer(EventKind::Down, VK_LMENU, false, false);
    assert_eq!(hook.feed_buffer(EventKind::Down, 0x4C, false, false), None); // 'L'
    assert_eq!(hook.buffer_len(), 0);
    hook.feed_buffer(EventKind::Up, VK_LCONTROL, false, false);
    hook.feed_buffer(EventKind::Up, VK_LMENU, false, false);
}

#[test]
fn feed_buffer_shift_typing_kept() {
    // Shift+буква — заглавная буква слова, не команда
    let hook = KeyboardHook::new();
    hook.feed_buffer(EventKind::Down, VK_SHIFT, false, false);
    assert_eq!(hook.feed_buffer(EventKind::Down, 0x41, false, false), None);
    assert_eq!(hook.buffer_vks(), vec![0x41]);
    hook.feed_buffer(EventKind::Up, VK_SHIFT, false, false);
}

#[test]
fn feed_buffer_focus_change_clears_word() {
    // Python-баг #38: клик в другое поле между буквами и пробелом —
    // слово, набранное до клика, разделителем не возвращается
    let hook = KeyboardHook::new();
    hook.feed_buffer(EventKind::Down, 0x41, false, false);
    hook.feed_buffer(EventKind::Down, 0x42, false, false);
    // смена фокуса/каретки (детектор хука увидел клик)
    assert_eq!(
        hook.feed_buffer(EventKind::Down, VK_SPACE, false, true),
        None
    );
    assert_eq!(hook.buffer_len(), 0);
}

#[test]
fn feed_buffer_modifiers_released() {
    let hook = KeyboardHook::new();
    hook.feed_buffer(EventKind::Down, VK_LCONTROL, false, false);
    hook.feed_buffer(EventKind::Up, VK_LCONTROL, false, false);
    hook.feed_buffer(EventKind::Down, 0x41, false, false);
    assert_eq!(hook.buffer_vks(), vec![0x41]);
}

#[test]
fn feed_buffer_up_events_do_not_fill() {
    let hook = KeyboardHook::new();
    assert_eq!(
        hook.feed_buffer(EventKind::Up, VK_RETURN, false, false),
        None
    );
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
