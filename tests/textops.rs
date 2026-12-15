//! Тесты текстовых операций: регистр, транслит, дифф.

use pswitcher::core::textops::{
    CaseMode, EditSpan, TranslitDirection, apply_edits, change_case, compute_edits,
    layout_convert_auto, transliterate,
};

#[test]
fn case_upper() {
    assert_eq!(change_case("Привет Мир", CaseMode::Upper), "ПРИВЕТ МИР");
}

#[test]
fn case_lower() {
    assert_eq!(change_case("ПРИВЕТ Мир", CaseMode::Lower), "привет мир");
}

#[test]
fn case_invert() {
    assert_eq!(change_case("ПрИвЕт", CaseMode::Invert), "пРиВеТ");
}

#[test]
fn case_title() {
    assert_eq!(change_case("привет мир", CaseMode::Title), "Привет Мир");
    assert_eq!(change_case("hello world", CaseMode::Title), "Hello World");
}

#[test]
fn case_sentence() {
    assert_eq!(
        change_case("привет. мир! да", CaseMode::Sentence),
        "Привет. Мир! Да"
    );
    assert_eq!(
        change_case("HELLO. WORLD", CaseMode::Sentence),
        "Hello. World"
    );
}

#[test]
fn case_mode_parse() {
    assert_eq!(CaseMode::parse("UPPER"), Some(CaseMode::Upper));
    assert_eq!(CaseMode::parse("lower"), Some(CaseMode::Lower));
    assert_eq!(CaseMode::parse("title"), Some(CaseMode::Title));
    assert_eq!(CaseMode::parse("unknown"), None);
}

#[test]
fn translit_ru_to_en() {
    assert_eq!(transliterate("привет", TranslitDirection::RuEn), "privet");
    assert_eq!(transliterate("Москва", TranslitDirection::RuEn), "Moskva");
}

#[test]
fn translit_en_to_ru() {
    assert_eq!(transliterate("privet", TranslitDirection::EnRu), "привет");
    assert_eq!(transliterate("shh", TranslitDirection::EnRu), "щ");
    assert_eq!(transliterate("sh", TranslitDirection::EnRu), "ш");
    assert_eq!(transliterate("ch", TranslitDirection::EnRu), "ч");
    assert_eq!(transliterate("zh", TranslitDirection::EnRu), "ж");
}

#[test]
fn translit_auto_direction() {
    assert_eq!(transliterate("привет", TranslitDirection::Auto), "privet");
    assert_eq!(transliterate("privet", TranslitDirection::Auto), "привет");
}

#[test]
fn translit_mixed_passthrough() {
    assert_eq!(
        transliterate("hello 123", TranslitDirection::RuEn),
        "hello 123"
    );
}

#[test]
fn translit_unmapped_chars_kept() {
    // цифры и знаки вне таблицы — без изменений
    assert_eq!(
        transliterate("привет 2026!", TranslitDirection::RuEn),
        "privet 2026!"
    );
    assert_eq!(
        transliterate("privet 2026!", TranslitDirection::EnRu),
        "привет 2026!"
    );
}

#[test]
fn translit_uppercase_multi_char() {
    // заглавная буква поднимает всю замену: Щ, Ж, Ю
    assert_eq!(transliterate("Щука", TranslitDirection::RuEn), "SHHuka");
    assert_eq!(transliterate("SHHuka", TranslitDirection::EnRu), "Щука");
}

#[test]
fn layout_convert_auto_en_to_ru() {
    assert_eq!(layout_convert_auto("ghbdtn"), "привет");
}

#[test]
fn layout_convert_auto_ru_to_en() {
    assert_eq!(layout_convert_auto("руддщ"), "hello");
}

#[test]
fn diff_identical() {
    assert!(compute_edits("hello", "hello").is_empty());
}

#[test]
fn diff_single_word() {
    let edits = compute_edits("превет", "привет");
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].original, "превет");
    assert_eq!(edits[0].replacement, "привет");
    // индексы — байтовые
    assert_eq!(edits[0].start, 0);
    assert_eq!(edits[0].end, "превет".len());
}

#[test]
fn diff_apply_accepted() {
    let original = "превет мир";
    let edits = compute_edits(original, "привет мир");
    assert_eq!(apply_edits(original, &edits), "привет мир");
}

#[test]
fn diff_reject_edit() {
    let original = "превет мир";
    let edits = vec![
        EditSpan::new(0, 12, "превет", "привет").accepted(false),
        EditSpan::new(13, 19, "мир", "мир"),
    ];
    assert_eq!(apply_edits(original, &edits), "превет мир");
}

#[test]
fn diff_multi_word() {
    let edits = compute_edits("a b c", "a x c");
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].original, "b");
    assert_eq!(edits[0].replacement, "x");
}

#[test]
fn diff_whitespace_only() {
    let edits = compute_edits("a  b", "a b");
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].original, "  ");
    assert_eq!(edits[0].replacement, " ");
}

#[test]
fn diff_tail_insert_and_delete() {
    // вставка в конец: привязка к концу original
    let edits = compute_edits("конец", "конец текста");
    assert!(!edits.is_empty());
    assert!(edits.iter().all(|e| e.original.is_empty()));
    assert_eq!(apply_edits("конец", &edits), "конец текста");

    // удаление хвоста
    let edits2 = compute_edits("конец текста", "конец");
    assert!(!edits2.is_empty());
    assert!(edits2.iter().all(|e| e.replacement.is_empty()));
    assert_eq!(apply_edits("конец текста", &edits2), "конец");
}

#[test]
fn apply_edits_skips_rejected() {
    let result = apply_edits(
        "abcd",
        &[
            EditSpan::new(0, 2, "ab", "AB"),
            EditSpan::new(2, 4, "cd", "CD").accepted(false),
        ],
    );
    assert_eq!(result, "ABcd");
}

#[test]
fn title_case_non_alpha_chunk() {
    // чанк без букв (цифры/знаки) переносится без изменений
    assert_eq!(change_case("123 привет", CaseMode::Title), "123 Привет");
}
