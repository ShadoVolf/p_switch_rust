//! Тесты детектора раскладки (на компактных таблицах).

use pswitcher::core::detector::{Decision, Detector, DetectorConfig, FrequencyTables};
use pswitcher::core::layout::Language;
use std::collections::HashSet;

fn make_detector() -> Detector {
    make_detector_with(DetectorConfig::default())
}

fn make_detector_with(config: DetectorConfig) -> Detector {
    let mut tables = FrequencyTables::new();
    for (word, freq) in [("hello", 100), ("world", 90), ("the", 1000)] {
        tables.insert_word(Language::En, word, freq);
    }
    for (word, freq) in [("привет", 100), ("мир", 90), ("пока", 50), ("но", 500)] {
        tables.insert_word(Language::Ru, word, freq);
    }
    Detector::new(tables, config)
}

#[test]
fn wrong_layout_converts() {
    assert_eq!(
        make_detector().decide("ghbdtn", Language::En),
        Decision::Convert
    );
}

#[test]
fn wrong_layout_converts_ru() {
    assert_eq!(
        make_detector().decide("руддщ", Language::Ru),
        Decision::Convert
    );
}

#[test]
fn correct_word_kept() {
    assert_eq!(
        make_detector().decide("hello", Language::En),
        Decision::Keep
    );
}

#[test]
fn correct_word_kept_ru() {
    assert_eq!(
        make_detector().decide("привет", Language::Ru),
        Decision::Keep
    );
}

#[test]
fn unknown_word_kept() {
    assert_eq!(make_detector().decide("qqqq", Language::En), Decision::Keep);
}

#[test]
fn short_word_kept() {
    assert_eq!(make_detector().decide("ы", Language::Ru), Decision::Keep);
}

#[test]
fn case_insensitive_convert() {
    assert_eq!(
        make_detector().decide("Ghbdtn", Language::En),
        Decision::Convert
    );
}

#[test]
fn mixed_case_real_word_kept() {
    assert_eq!(
        make_detector().decide("ПРивет", Language::Ru),
        Decision::Keep
    );
}

#[test]
fn excluded_word_kept() {
    let config = DetectorConfig {
        excluded_words: HashSet::from(["ghbdtn".to_string()]),
        ..DetectorConfig::default()
    };
    assert_eq!(
        make_detector_with(config).decide("ghbdtn", Language::En),
        Decision::Keep
    );
}

#[test]
fn identical_after_convert_kept() {
    // слово, которое после перекладки не меняется, не трогаем
    assert_eq!(make_detector().decide("но", Language::Ru), Decision::Keep);
}

#[test]
fn word_of_other_language_as_is_kept() {
    // «мир» набрано в en: как есть не в en-словаре, но и перекладка («вir»)
    // не слово — не трогаем
    assert_eq!(make_detector().decide("мир", Language::En), Decision::Keep);
}

#[test]
fn has_word_checks_dictionary() {
    let d = make_detector();
    assert!(d.has_word("Hello", Language::En));
    assert!(d.has_word("ПРИВЕТ", Language::Ru));
    assert!(!d.has_word("qqqq", Language::En));
}
