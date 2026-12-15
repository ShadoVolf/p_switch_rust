//! Тесты карты раскладок и конвертации строк.

use pswitcher::core::layout::{
    Language, convert, convert_to_english, convert_to_russian, en_ru_map, ru_en_map,
};

#[test]
fn ghbdtn_to_privet() {
    assert_eq!(convert("ghbdtn", Language::En, Language::Ru), "привет");
}

#[test]
fn privet_to_ghbdtn() {
    assert_eq!(convert("привет", Language::Ru, Language::En), "ghbdtn");
}

#[test]
fn uppercase() {
    assert_eq!(convert("GHBDTN", Language::En, Language::Ru), "ПРИВЕТ");
}

#[test]
fn mixed_case() {
    assert_eq!(convert("ПРивет", Language::Ru, Language::En), "GHbdtn");
}

#[test]
fn foreign_alphabet_passthrough() {
    // латиница конвертируется, кириллица внутри «английского» текста остаётся
    assert_eq!(convert("pРИВЕТ", Language::En, Language::Ru), "зРИВЕТ");
}

#[test]
fn shifted_digits_en_ru() {
    assert_eq!(convert("@#$%^&*", Language::En, Language::Ru), "\"№;%:?*");
}

#[test]
fn shifted_digits_ru_en() {
    assert_eq!(convert("\"№;%:?", Language::Ru, Language::En), "@#$%^&");
}

#[test]
fn brackets() {
    assert_eq!(convert("[{}]", Language::En, Language::Ru), "хХЪъ");
}

#[test]
fn letters_brackets_ru_en() {
    // хъ = [] (без Shift), ХЪ = {} (с Shift)
    assert_eq!(convert("хъХЪ", Language::Ru, Language::En), "[]{}");
}

#[test]
fn digits_unchanged() {
    assert_eq!(
        convert("1234567890-=", Language::En, Language::Ru),
        "1234567890-="
    );
}

#[test]
fn unknown_passthrough() {
    assert_eq!(convert("øü§", Language::En, Language::Ru), "øü§");
}

#[test]
fn space_and_newline_unchanged() {
    assert_eq!(
        convert("gh bd\ntn", Language::En, Language::Ru),
        "пр ив\nет"
    );
}

#[test]
fn every_mapped_char_roundtrips() {
    for (&en, &ru) in en_ru_map().iter() {
        assert_eq!(
            convert(&en.to_string(), Language::En, Language::Ru),
            ru.to_string()
        );
        assert_eq!(
            convert(&ru.to_string(), Language::Ru, Language::En),
            en.to_string()
        );
    }
}

#[test]
fn reverse_map_is_inverse() {
    assert_eq!(ru_en_map().len(), en_ru_map().len());
    for (&en, &ru) in en_ru_map().iter() {
        assert_eq!(ru_en_map().get(&ru), Some(&en));
    }
}

#[test]
fn same_language_identity() {
    let text = "abc ABC 123 !@# привет ПРИВЕТ";
    assert_eq!(convert(text, Language::En, Language::En), text);
    assert_eq!(convert(text, Language::Ru, Language::Ru), text);
}

#[test]
fn convert_to_russian_helper() {
    assert_eq!(convert_to_russian("ghbdtn"), "привет");
    // символы вне карты переносятся как есть
    assert_eq!(convert_to_russian("привет 123"), "привет 123");
}

#[test]
fn convert_to_english_helper() {
    assert_eq!(convert_to_english("руддщ"), "hello");
    assert_eq!(convert_to_english("hello 456"), "hello 456");
}
