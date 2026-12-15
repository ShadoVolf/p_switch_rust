//! Тесты VK → символ для раскладок en-US / ru-RU.

use pswitcher::core::layout::Language;
use pswitcher::core::vk_map::{vk_to_char, vks_to_word};

#[test]
fn unknown_vk_none() {
    // VK вне таблиц (OEM 102 в en/ru нет)
    assert_eq!(vk_to_char(0xE4, Language::En, false), None);
    assert_eq!(vk_to_char(0xE4, Language::Ru, false), None);
}

#[test]
fn letters_by_vk() {
    // VK букв A–Z: 0x51 ('Q') → 'q' / 'й'
    assert_eq!(vk_to_char(0x51, Language::En, false), Some('q'));
    assert_eq!(vk_to_char(0x51, Language::Ru, false), Some('й'));
    assert_eq!(vk_to_char(0x51, Language::Ru, true), Some('Й'));
}

#[test]
fn upper_digit() {
    // цифра: без Shift — цифра; «заглавной» цифры не бывает
    assert_eq!(vk_to_char(0x30, Language::En, false), Some('0'));
    assert_eq!(vk_to_char(0x30, Language::En, true), Some('0'));
}

#[test]
fn oem_keys() {
    use pswitcher::core::vk_map::*;
    assert_eq!(vk_to_char(VK_OEM_1, Language::En, false), Some(';'));
    assert_eq!(vk_to_char(VK_OEM_1, Language::Ru, false), Some('ж'));
    assert_eq!(vk_to_char(VK_OEM_2, Language::Ru, false), Some('.'));
    assert_eq!(vk_to_char(VK_OEM_2, Language::En, false), Some('/'));
}

#[test]
fn vks_to_word_en_ru() {
    // VK for G H B D T N
    let vks = [0x47, 0x48, 0x42, 0x44, 0x54, 0x4E];
    assert_eq!(vks_to_word(&vks, Language::En, None), "ghbdtn");
    assert_eq!(vks_to_word(&vks, Language::Ru, None), "привет");
}

#[test]
fn vks_to_word_with_uppers() {
    let vks = [0x47, 0x48, 0x42, 0x44, 0x54, 0x4E];
    let uppers = [true, false, true, false, false, false];
    assert_eq!(vks_to_word(&vks, Language::En, Some(&uppers)), "GhBdtn");
    assert_eq!(vks_to_word(&vks, Language::Ru, Some(&uppers)), "ПрИвет");
}

#[test]
fn vks_to_word_skips_unknown() {
    let vks = [0x47, 0xFF, 0x48];
    assert_eq!(vks_to_word(&vks, Language::En, None), "gh");
}
