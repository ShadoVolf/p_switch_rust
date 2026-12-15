//! Карта раскладок en-US ↔ ru-RU и конвертация строк.
//!
//! Соответствие построено по физическим клавишам стандартной QWERTY/ЙЦУКЕН:
//! каждому символу английской раскладки сопоставлен символ, который печатается
//! той же клавишей (с тем же состоянием Shift) в русской раскладке. Символы,
//! отсутствующие в таблице (цифры без Shift, пробел, кириллица/латиница вне
//! карты), переносятся без изменений.

use std::collections::HashMap;
use std::fmt;
use std::sync::OnceLock;

/// Язык раскладки: en-US или ru-RU.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Language {
    /// Английская раскладка (en-US).
    En,
    /// Русская раскладка (ru-RU).
    Ru,
}

impl Language {
    /// Строчное имя: `"en"` / `"ru"`.
    pub fn as_str(self) -> &'static str {
        match self {
            Language::En => "en",
            Language::Ru => "ru",
        }
    }

    /// Противоположный язык.
    pub fn other(self) -> Language {
        match self {
            Language::En => Language::Ru,
            Language::Ru => Language::En,
        }
    }

    /// Разобрать `"en"` / `"ru"` (регистр не важен); иначе `None`.
    pub fn parse(s: &str) -> Option<Language> {
        match s.to_ascii_lowercase().as_str() {
            "en" => Some(Language::En),
            "ru" => Some(Language::Ru),
            _ => None,
        }
    }
}

impl fmt::Display for Language {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Английский символ → русский символ той же физической клавиши (нижний
/// регистр). Цифры без Shift в обеих раскладках совпадают и в карте не нужны.
const EN_RU_LOWER: [(char, char); 34] = [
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
    ('[', 'х'),
    (']', 'ъ'),
    ('a', 'ф'),
    ('s', 'ы'),
    ('d', 'в'),
    ('f', 'а'),
    ('g', 'п'),
    ('h', 'р'),
    ('j', 'о'),
    ('k', 'л'),
    ('l', 'д'),
    (';', 'ж'),
    ('\'', 'э'),
    ('z', 'я'),
    ('x', 'ч'),
    ('c', 'с'),
    ('v', 'м'),
    ('b', 'и'),
    ('n', 'т'),
    ('m', 'ь'),
    (',', 'б'),
    ('.', 'ю'),
    ('/', '.'),
    ('`', 'ё'),
];

/// Shift-символы (кроме ЗАГЛАВНЫХ букв, которые достраиваются из `EN_RU_LOWER`).
const EN_RU_SHIFT_EXTRA: [(char, char); 14] = [
    ('~', 'Ё'),
    ('{', 'Х'),
    ('}', 'Ъ'),
    (':', 'Ж'),
    ('"', 'Э'),
    ('<', 'Б'),
    ('>', 'Ю'),
    ('?', ','),
    ('@', '"'),
    ('#', '№'),
    ('$', ';'),
    ('^', ':'),
    ('&', '?'),
    ('|', '/'),
];

/// Одиночный символ верхнего регистра для `to_uppercase` (для кириллицы и
/// латиницы всегда один символ).
fn upper1(c: char) -> char {
    c.to_uppercase().next().unwrap_or(c)
}

/// Полная карта EN → RU: строчные, ПРОПИСНЫЕ и Shift-знаки.
pub fn en_ru_map() -> &'static HashMap<char, char> {
    static MAP: OnceLock<HashMap<char, char>> = OnceLock::new();
    MAP.get_or_init(|| {
        let mut m = HashMap::with_capacity(EN_RU_LOWER.len() * 2 + EN_RU_SHIFT_EXTRA.len());
        for &(en, ru) in EN_RU_LOWER.iter() {
            m.insert(en, ru);
            // ЗАГЛАВНЫЕ буквы — той же клавишей с Shift
            if en.is_ascii_alphabetic() {
                m.insert(en.to_ascii_uppercase(), upper1(ru));
            }
        }
        for &(en, ru) in EN_RU_SHIFT_EXTRA.iter() {
            m.insert(en, ru);
        }
        m
    })
}

/// Полная карта RU → EN: обратная к [`en_ru_map`].
pub fn ru_en_map() -> &'static HashMap<char, char> {
    static MAP: OnceLock<HashMap<char, char>> = OnceLock::new();
    MAP.get_or_init(|| en_ru_map().iter().map(|(&k, &v)| (v, k)).collect())
}

/// Перекодировать `text` из раскладки `source` в раскладку `target`.
///
/// Символы, которых нет в карте (цифры без Shift, пробел, знаки без пары,
/// буквы чужого алфавита), возвращаются без изменений.
pub fn convert(text: &str, source: Language, target: Language) -> String {
    if source == target {
        return text.to_string();
    }
    let table = match source {
        Language::En => en_ru_map(),
        Language::Ru => ru_en_map(),
    };
    text.chars()
        .map(|ch| table.get(&ch).copied().unwrap_or(ch))
        .collect()
}

/// Перекодировать текст, набранный в английской раскладке, в русскую.
pub fn convert_to_russian(text: &str) -> String {
    convert(text, Language::En, Language::Ru)
}

/// Перекодировать текст, набранный в русской раскладке, в английскую.
pub fn convert_to_english(text: &str) -> String {
    convert(text, Language::Ru, Language::En)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_are_mutually_inverse() {
        assert_eq!(en_ru_map().len(), ru_en_map().len());
        for (&en, &ru) in en_ru_map().iter() {
            assert_eq!(
                ru_en_map().get(&ru),
                Some(&en),
                "RU {ru} должен вести к EN {en}"
            );
        }
    }
}
