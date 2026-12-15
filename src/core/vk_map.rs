//! Физические VK → символ для раскладок en-US и ru-RU (без Shift).
//!
//! Используется [`WordBuffer`](crate::win::keyboard_hook::WordBuffer):
//! список VK → строка «как видит раскладка». Shift/Caps учитываются снаружи
//! (флаг `upper` на каждый VK).

use crate::core::layout::Language;
use std::collections::HashMap;
use std::sync::OnceLock;

// VK-коды OEM-клавиш (WinUser)
pub const VK_OEM_1: u16 = 0xBA; // ;:
pub const VK_OEM_PLUS: u16 = 0xBB; // =+
pub const VK_OEM_COMMA: u16 = 0xBC; // ,<
pub const VK_OEM_MINUS: u16 = 0xBD; // -_
pub const VK_OEM_PERIOD: u16 = 0xBE; // .>
pub const VK_OEM_2: u16 = 0xBF; // /?
pub const VK_OEM_3: u16 = 0xC0; // `~
pub const VK_OEM_4: u16 = 0xDB; // [{
pub const VK_OEM_5: u16 = 0xDC; // \|
pub const VK_OEM_6: u16 = 0xDD; // ]}
pub const VK_OEM_7: u16 = 0xDE; // '"

/// VK → символ en-US (нижний регистр / без Shift).
fn vk_en_map() -> &'static HashMap<u16, char> {
    static MAP: OnceLock<HashMap<u16, char>> = OnceLock::new();
    MAP.get_or_init(|| {
        let mut m = HashMap::new();
        // буквы: VK 'A'..'Z' приходят как 0x41..0x5A, ключ таблицы — lowercase
        for c in 'a'..='z' {
            m.insert(c as u16, c);
        }
        for c in '0'..='9' {
            m.insert(c as u16, c);
        }
        m.insert(VK_OEM_1, ';');
        m.insert(VK_OEM_PLUS, '=');
        m.insert(VK_OEM_COMMA, ',');
        m.insert(VK_OEM_MINUS, '-');
        m.insert(VK_OEM_PERIOD, '.');
        m.insert(VK_OEM_2, '/');
        m.insert(VK_OEM_3, '`');
        m.insert(VK_OEM_4, '[');
        m.insert(VK_OEM_5, '\\');
        m.insert(VK_OEM_6, ']');
        m.insert(VK_OEM_7, '\'');
        m
    })
}

/// VK → символ ru-RU (нижний регистр / без Shift), те же физические клавиши.
fn vk_ru_map() -> &'static HashMap<u16, char> {
    static MAP: OnceLock<HashMap<u16, char>> = OnceLock::new();
    MAP.get_or_init(|| {
        let mut m = HashMap::new();
        // VK буквенной клавиши совпадает с кодом латинской буквы (Q=й, W=ц, ...)
        for (en, ru) in [
            ('q', 'й'),
            ('w', 'ц'),
            ('e', 'у'),
            ('r', 'к'),
            ('t', 'е'),
            ('y', 'н'),
            ('u', 'г'),
            ('i', 'ш'),
            ('o', 'щ'),
            ('p', 'з'),
            ('a', 'ф'),
            ('s', 'ы'),
            ('d', 'в'),
            ('f', 'а'),
            ('g', 'п'),
            ('h', 'р'),
            ('j', 'о'),
            ('k', 'л'),
            ('l', 'д'),
            ('z', 'я'),
            ('x', 'ч'),
            ('c', 'с'),
            ('v', 'м'),
            ('b', 'и'),
            ('n', 'т'),
            ('m', 'ь'),
        ] {
            m.insert(en as u16, ru);
        }
        m.insert(VK_OEM_4, 'х');
        m.insert(VK_OEM_6, 'ъ');
        m.insert(VK_OEM_1, 'ж');
        m.insert(VK_OEM_7, 'э');
        m.insert(VK_OEM_COMMA, 'б');
        m.insert(VK_OEM_PERIOD, 'ю');
        m.insert(VK_OEM_2, '.');
        m.insert(VK_OEM_3, 'ё');
        m.insert(VK_OEM_MINUS, '-');
        m.insert(VK_OEM_PLUS, '=');
        m.insert(VK_OEM_5, '\\');
        for c in '0'..='9' {
            m.insert(c as u16, c);
        }
        m
    })
}

fn table(lang: Language) -> &'static HashMap<u16, char> {
    match lang {
        Language::En => vk_en_map(),
        Language::Ru => vk_ru_map(),
    }
}

fn upper1(c: char) -> char {
    c.to_uppercase().next().unwrap_or(c)
}

/// Символ для VK в раскладке `lang`, или `None`, если клавиша не печатная.
///
/// VK букв A–Z приходят как 0x41–0x5A; в таблицах ключи — коды lowercase.
pub fn vk_to_char(vk: u16, lang: Language, upper: bool) -> Option<char> {
    let t = table(lang);
    let key = if (0x41..=0x5A).contains(&vk) {
        vk + 0x20
    } else {
        vk
    };
    let ch = t.get(&key).copied().or_else(|| t.get(&vk).copied())?;
    Some(if upper { upper1(ch) } else { ch })
}

/// Собрать слово из списка VK.
///
/// `uppers` — посимвольный Shift/Caps (длина = `vks.len()`); `None` — всё lower.
/// Неизвестные VK пропускаются.
pub fn vks_to_word(vks: &[u16], lang: Language, uppers: Option<&[bool]>) -> String {
    let mut out = String::new();
    for (i, &vk) in vks.iter().enumerate() {
        let up = uppers.is_some_and(|u| u.get(i).copied().unwrap_or(false));
        if let Some(ch) = vk_to_char(vk, lang, up) {
            out.push(ch);
        }
    }
    out
}
