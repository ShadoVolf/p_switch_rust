//! Краевые случаи ядра (этап 6, задача 20): раскладка, регистр, транслит,
//! дифф, шаблоны, хоткеи-исключения, логирование. Все тесты чистые и
//! платформонезависимы.

use pswitcher::core::case::apply_case_from_source;
use pswitcher::core::detector::{Detector, DetectorConfig, FrequencyTables};
use pswitcher::core::hotkeys::{Hotkey, Modifier, parse_hotkeys};
use pswitcher::core::layout::{Language, convert};
use pswitcher::core::logging::{self as core_logging, Level};
use pswitcher::core::templates::{Moment, TemplateEntry, render_template_body};
use pswitcher::core::textops::{CaseMode, apply_edits, change_case, compute_edits, transliterate};

// --- раскладка: краевые строки ---

#[test]
fn convert_empty_and_symmetric() {
    assert_eq!(convert("", Language::En, Language::Ru), "");
    // круглый путь: en→ru→en сохраняет текст
    let text = "hello world 123!";
    let ru = convert(text, Language::En, Language::Ru);
    assert_eq!(convert(&ru, Language::Ru, Language::En), text);
}

#[test]
fn convert_symbols_shift_pairs() {
    // Shift-пары: @ → «
    assert_eq!(convert("@", Language::En, Language::Ru), "\"");
    assert_eq!(convert("#", Language::En, Language::Ru), "№");
    assert_eq!(convert("$", Language::En, Language::Ru), ";");
    assert_eq!(convert("%", Language::En, Language::Ru), "%");
}

#[test]
fn convert_non_mapped_chars_pass_through() {
    // цифры без Shift одинаковы; эмодзи/CJK не в карте — unchanged
    assert_eq!(
        convert("0123456789", Language::En, Language::Ru),
        "0123456789"
    );
    assert_eq!(
        convert("日本語 🎉", Language::En, Language::Ru),
        "日本語 🎉"
    );
}

#[test]
fn convert_mixed_case_preserved() {
    // регистр переносится посимвольно
    assert_eq!(convert("GhbDtn", Language::En, Language::Ru), "ПриВет");
}

// --- регистр ---

#[test]
fn apply_case_source_short_target() {
    // источник длиннее цели: перенос по позиции
    assert_eq!(apply_case_from_source("ПРИВЕТ", "privet"), "PRIVET");
    // цель длиннее источника: хвост — как есть
    assert_eq!(apply_case_from_source("При", "privet"), "Privet");
    assert_eq!(apply_case_from_source("", "abc"), "abc");
    assert_eq!(apply_case_from_source("ABC", ""), "");
}

#[test]
fn change_case_edge_inputs() {
    assert_eq!(change_case("", CaseMode::Upper), "");
    assert_eq!(change_case("", CaseMode::Title), "");
    // title разбивает по пробелам, а не по пунктуации (как в P_Switcher)
    assert_eq!(change_case("вокзал-музей", CaseMode::Title), "Вокзал-музей");
    assert_eq!(change_case("два слова", CaseMode::Title), "Два Слова");
    // предложение: после . ! ? — заглавная
    assert_eq!(
        change_case("hello. world! why?", CaseMode::Sentence),
        "Hello. World! Why?"
    );
    // инверсия с Юникодом
    assert_eq!(change_case("Ёё", CaseMode::Invert), "ёЁ");
}

#[test]
fn translit_edge_cases() {
    // щ → shh (ГОСТ 7.79-2000 Б)
    assert_eq!(
        transliterate("щ", pswitcher::core::textops::TranslitDirection::RuEn),
        "shh"
    );
    // пусто
    assert_eq!(
        transliterate("", pswitcher::core::textops::TranslitDirection::Auto),
        ""
    );
    // ГОСТ 7.79-2000 Б: щ→shh (или sh'' — вариативность системы Б)
    let ru = "щука";
    let en = transliterate(ru, pswitcher::core::textops::TranslitDirection::RuEn);
    assert!(
        en.to_lowercase().starts_with("shh")
            || en.to_lowercase().starts_with("sh''")
            || en.to_lowercase().starts_with("w")
    );
    let back = transliterate(&en, pswitcher::core::textops::TranslitDirection::EnRu);
    assert!(back.contains('щ'));
}

// --- дифф/применение правок ---

#[test]
fn diff_identical_and_insertion_at_end() {
    assert!(compute_edits("abc", "abc").is_empty());
    // вставка в конец: различие «abc»→«abc» нет, «»→«xyz» — вставка
    let edits = compute_edits("abc", "abc xyz");
    // вставка хвоста: пробел и слово — две правки в конце
    assert_eq!(edits.len(), 2);
    assert_eq!((edits[0].start, edits[0].end), (3, 3));
    assert_eq!(apply_edits("abc", &edits), "abc xyz");
}

#[test]
fn diff_deletion_tail() {
    let edits = compute_edits("a b c", "a");
    // хвост « b c» удаляется
    let applied = apply_edits("a b c", &edits);
    assert_eq!(applied, "a");
}

#[test]
fn diff_whitespace_only_change() {
    // пробельные различия — одна правка (пробел → другой пробел)
    let edits = compute_edits("a  b", "a b");
    assert_eq!(edits.len(), 1);
    assert_eq!(apply_edits("a  b", &edits), "a b");
}

#[test]
fn apply_edits_partial_accept() {
    let edits = compute_edits("слово1 слово2", "словоA словоB");
    assert_eq!(edits.len(), 2);
    let only_first: Vec<_> = edits
        .iter()
        .enumerate()
        .filter(|(i, _)| *i == 0)
        .map(|(_, e)| e.clone())
        .collect();
    assert_eq!(apply_edits("слово1 слово2", &only_first), "словоA слово2");
}

// --- детектор: краевые слова ---

fn detector_with(words: &[(&str, u64)]) -> Detector {
    let mut freq = FrequencyTables::new();
    for (word, count) in words {
        freq.insert_word(Language::En, word, *count);
        freq.insert_word(Language::Ru, word, *count);
    }
    Detector::new(freq, DetectorConfig::default())
}

#[test]
fn detector_empty_and_one_char_words() {
    let d = detector_with(&[]);
    assert_eq!(
        d.decide("", Language::En),
        pswitcher::core::detector::Decision::Keep
    );
    // одно-двухбуквенные короче минимума — не трогаем
    let short_config = DetectorConfig {
        min_word_len: 3,
        ..DetectorConfig::default()
    };
    let mut freq = FrequencyTables::new();
    freq.insert_word(Language::Ru, "абв", 100);
    let d = Detector::new(freq, short_config);
    assert_eq!(
        d.decide("ъи", Language::En),
        pswitcher::core::detector::Decision::Keep
    );
}

#[test]
fn detector_word_with_punctuation_is_not_dictionary() {
    // слово с пунктуацией не ищется в словаре наивно
    let d = detector_with(&[("the", 500)]);
    // «the» с точкой — не «the»: keep (не портим)
    assert_eq!(
        d.decide("the.", Language::En),
        pswitcher::core::detector::Decision::Keep
    );
}

// --- шаблоны: краевые подстановки ---

#[test]
fn template_braces_edges() {
    let m = Moment::new("01.02.2003", "04:05");
    assert_eq!(render_template_body("{date}}}", &m), "01.02.2003}}");
    // "{{date}": первый '{' остаётся, "{date}" внутри подставился
    assert_eq!(render_template_body("{{date}", &m), "{01.02.2003");
    assert_eq!(
        render_template_body("{DATE}{TIME}{DATETIME}", &m),
        "01.02.200304:0501.02.2003 04:05"
    );
    assert_eq!(render_template_body("{{{{", &m), "{{{{");
    assert_eq!(render_template_body("}}}}", &m), "}}}}");
    // вложенных нет: {a{date}b} — только {date} подставится, остальное как есть
    assert_eq!(render_template_body("{a{date}b}", &m), "{a01.02.2003b}");
}

#[test]
fn template_unicode_body() {
    let m = Moment::new("01.02.2003", "04:05");
    let entry = TemplateEntry::new("привет", "日本 {date} 🎉");
    assert_eq!(entry.render(&m), "日本 01.02.2003 🎉");
}

// --- хоткеи: парсинг краевых спеков ---

#[test]
fn hotkey_parse_errors() {
    assert!(Hotkey::parse("").is_err());
    assert!(Hotkey::parse("+").is_err());
    assert!(Hotkey::parse("Ctrl+").is_err());
    assert!(Hotkey::parse("Unknown").is_err());
    assert!(Hotkey::parse("Ctrl+Unknown").is_err());
    // модификатор-клавиша с модификатором — бессмысленно
    assert!(Hotkey::parse("Ctrl+LControl").is_err());
}

#[test]
fn hotkey_parse_case_insensitive_and_spaces() {
    let hk = Hotkey::parse(" ctrl + alt + insert ").unwrap();
    assert_eq!(hk.vk, 0x2D); // VK_INSERT
    assert!(hk.modifiers.contains(&Modifier::Ctrl));
    assert!(hk.modifiers.contains(&Modifier::Alt));
    assert_eq!(hk.to_spec(), "Ctrl+Alt+Insert");
}

#[test]
fn parse_hotkeys_skips_empty_and_none() {
    let specs = vec![
        ("action1".to_string(), Some("Pause".to_string())),
        ("action2".to_string(), None),
        ("action3".to_string(), Some("".to_string())),
    ];
    let parsed = parse_hotkeys(&specs).unwrap();
    assert_eq!(parsed.len(), 1);
    assert!(parsed.contains_key("action1"));
}

// --- логирование: фильтры и редакция ---

#[test]
fn logging_redact_multiple_and_absent() {
    let msg = "слова: привет и пока";
    let out = core_logging::redact_user_text(msg, &["привет", "пока"]);
    assert_eq!(out, "слова: … и …");
    // отсутствующие фрагменты не меняют строку
    assert_eq!(core_logging::redact_user_text(msg, &["нету"]), msg);
}

#[test]
fn logging_level_order() {
    assert!(Level::Error < Level::Warn);
    assert!(Level::Warn < Level::Info);
    assert!(Level::Info < Level::Debug);
}

// --- исключения слов: нормализация ---

#[test]
fn normalize_word_variants() {
    use pswitcher::core::exclusions::normalize_word;
    assert_eq!(normalize_word("  Ghbdtn "), "ghbdtn");
    assert_eq!(normalize_word("АБВГД"), "абвгд");
    assert_eq!(normalize_word(""), "");
    assert_eq!(normalize_word("   "), "");
}
