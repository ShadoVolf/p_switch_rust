//! Тесты встроенных словарей и слияния пользовательских частотных словарей.

use pswitcher::core::detector::{
    Decision, Detector, DetectorConfig, FrequencyTables, bundled_frequencies, parse_frequency_text,
};
use pswitcher::core::layout::Language;
use std::path::{Path, PathBuf};

fn temp_dir(tag: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("pswitcher-test-dicts-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn write_dict(dir: &Path, name: &str, content: &str) {
    std::fs::write(dir.join(name), content).expect("write dict");
}

#[test]
fn ru_dictionary_loaded() {
    let freq = bundled_frequencies(Language::Ru);
    assert!(freq.len() >= 40_000, "в ru-словаре {} слов", freq.len());
    assert!(freq.contains_key("привет"));
}

#[test]
fn en_dictionary_loaded() {
    let freq = bundled_frequencies(Language::En);
    assert!(freq.len() >= 40_000, "в en-словаре {} слов", freq.len());
    assert!(freq.contains_key("hello"));
}

#[test]
fn real_detector_converts_ghbdtn() {
    let d = Detector::with_bundled(DetectorConfig::default());
    assert_eq!(d.decide("ghbdtn", Language::En), Decision::Convert);
    assert_eq!(d.decide("Ghbdtn", Language::En), Decision::Convert);
    assert_eq!(d.decide("привет", Language::Ru), Decision::Keep);
    assert_eq!(d.decide("ПРивет", Language::Ru), Decision::Keep);
}

#[test]
fn parse_frequency_text_edges() {
    let text = "hello 10\nhello\nhello abc\n  \nworld 20\n";
    let parsed = parse_frequency_text(text);
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed.get("hello"), Some(&10));
    assert_eq!(parsed.get("world"), Some(&20));
}

#[test]
fn missing_dir_is_noop() {
    let mut tables = FrequencyTables::new();
    tables.insert_word(Language::En, "hello", 10);
    tables.insert_word(Language::Ru, "мир", 5);
    tables.merge_user_dir(Path::new(""));
    tables.merge_user_dir(Path::new("/no/such/dir/pswitcher"));
    assert_eq!(tables.table(Language::En).get("hello"), Some(&10));
    assert_eq!(tables.table(Language::Ru).get("мир"), Some(&5));
}

#[test]
fn user_words_added_and_merged() {
    let dir = temp_dir("merge");
    write_dict(&dir, "en.txt", "hello 5\nzzip 3\n");
    write_dict(&dir, "ru.txt", "мир 7\n");
    let mut tables = FrequencyTables::new();
    tables.insert_word(Language::En, "hello", 10);
    tables.insert_word(Language::Ru, "мир", 5);
    tables.merge_user_dir(&dir);
    assert_eq!(tables.table(Language::En).get("hello"), Some(&15)); // частоты складываются
    assert_eq!(tables.table(Language::En).get("zzip"), Some(&3)); // новое слово
    assert_eq!(tables.table(Language::Ru).get("мир"), Some(&12));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn broken_file_is_skipped() {
    let dir = temp_dir("broken");
    std::fs::write(dir.join("en.txt"), [0xffu8, 0xfe, 0x00, b'b']).expect("write");
    let mut tables = FrequencyTables::new();
    tables.insert_word(Language::En, "hello", 10);
    tables.merge_user_dir(&dir);
    assert_eq!(tables.table(Language::En).get("hello"), Some(&10));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn merged_words_affect_detector() {
    // без пользовательского словаря «ghbdtn» перекладывается в «привет»;
    // после добавления в en-словарь детектор его больше не трогает
    let dir = temp_dir("affect");
    write_dict(&dir, "en.txt", "ghbdtn 100\n");
    let mut tables = FrequencyTables::new();
    tables.insert_word(Language::En, "hello", 100);
    tables.insert_word(Language::Ru, "привет", 100);
    tables.merge_user_dir(&dir);
    let detector = Detector::new(tables, DetectorConfig::default());
    assert_eq!(detector.decide("ghbdtn", Language::En), Decision::Keep);
    let _ = std::fs::remove_dir_all(&dir);
}
