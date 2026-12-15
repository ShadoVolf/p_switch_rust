//! Детектор раскладки: стоит ли перекладывать набранное слово.
//!
//! Решение принимается по встроенным частотным словарям (`data`):
//! - если слово как набрано — реальное слово текущей раскладки, не трогаем;
//! - иначе, если после перекладки получается реальное слово другой раскладки —
//!   перекладываем;
//! - во всех остальных случаях не трогаем (имена, жаргон, аббревиатуры,
//!   слова, одинаковые в обеих раскладках).

use crate::core::layout::{Language, convert};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::OnceLock;

/// Решение детектора для набранного слова.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Оставить как набрано.
    Keep,
    /// Переложить в другую раскладку.
    Convert,
}

/// Настройки детектора.
#[derive(Clone, Debug)]
pub struct DetectorConfig {
    /// Слова короче этого не перекладываются.
    pub min_word_len: usize,
    /// Слова, которые детектор не трогает никогда (в нижнем регистре).
    pub excluded_words: HashSet<String>,
}

impl Default for DetectorConfig {
    fn default() -> Self {
        Self {
            min_word_len: 2,
            excluded_words: HashSet::new(),
        }
    }
}

/// Частотные словари обоих языков: слово (в нижнем регистре) → частота.
#[derive(Clone, Debug, Default)]
pub struct FrequencyTables {
    en: HashMap<String, u64>,
    ru: HashMap<String, u64>,
}

impl FrequencyTables {
    /// Пустые таблицы (для тестов и пользовательских словарей).
    pub fn new() -> Self {
        Self::default()
    }

    /// Таблицы со встроенными словарями OpenSubtitles.
    pub fn bundled() -> Self {
        Self {
            en: bundled_frequencies(Language::En).clone(),
            ru: bundled_frequencies(Language::Ru).clone(),
        }
    }

    /// Частотный словарь языка.
    pub fn table(&self, lang: Language) -> &HashMap<String, u64> {
        match lang {
            Language::En => &self.en,
            Language::Ru => &self.ru,
        }
    }

    /// Частотный словарь языка (для слияния пользовательских словарей).
    pub fn table_mut(&mut self, lang: Language) -> &mut HashMap<String, u64> {
        match lang {
            Language::En => &mut self.en,
            Language::Ru => &mut self.ru,
        }
    }

    /// Добавить слово (регистр не важен) — для тестов и ручной настройки.
    pub fn insert_word(&mut self, lang: Language, word: &str, freq: u64) {
        self.table_mut(lang).insert(word.to_lowercase(), freq);
    }

    /// Дополнить словари пользовательскими из каталога.
    ///
    /// В каталоге ищутся `en.txt` и `ru.txt` (формат «<слово> <частота>»);
    /// частоты слова складываются со встроенными. Отсутствующий каталог или
    /// нечитаемый/нелатинский-UTF-8 файл — пропускается без ошибки.
    pub fn merge_user_dir(&mut self, dir: &Path) {
        if !dir.is_dir() {
            return;
        }
        for (lang, name) in [(Language::En, "en.txt"), (Language::Ru, "ru.txt")] {
            let Ok(bytes) = std::fs::read(dir.join(name)) else {
                continue;
            };
            let Ok(text) = String::from_utf8(bytes) else {
                continue;
            };
            let table = self.table_mut(lang);
            for (word, count) in parse_frequency_text(&text) {
                *table.entry(word).or_insert(0) += count;
            }
        }
    }
}

/// Разобрать текст формата «<слово> <частота>» (одна строка — одно слово).
pub fn parse_frequency_text(text: &str) -> HashMap<String, u64> {
    let mut result = HashMap::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let (Some(word), Some(freq)) = (parts.next(), parts.next()) else {
            continue;
        };
        if parts.next().is_some() {
            continue; // в строке должно быть ровно два поля
        }
        if !freq.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let Ok(count) = freq.parse::<u64>() else {
            continue;
        };
        result.insert(word.to_lowercase(), count);
    }
    result
}

/// Встроенный частотный словарь языка из пакета (OpenSubtitles), кэшируется.
pub fn bundled_frequencies(lang: Language) -> &'static HashMap<String, u64> {
    static EN: OnceLock<HashMap<String, u64>> = OnceLock::new();
    static RU: OnceLock<HashMap<String, u64>> = OnceLock::new();
    let text = match lang {
        Language::En => include_str!("data/en.txt"),
        Language::Ru => include_str!("data/ru.txt"),
    };
    match lang {
        Language::En => EN.get_or_init(|| parse_frequency_text(text)),
        Language::Ru => RU.get_or_init(|| parse_frequency_text(text)),
    }
}

/// Решает по набранному слову и текущей раскладке: оставить или перекладывать.
pub struct Detector {
    freq: FrequencyTables,
    config: DetectorConfig,
}

impl Detector {
    /// Детектор на своих таблицах и настройках.
    pub fn new(freq: FrequencyTables, config: DetectorConfig) -> Self {
        Self { freq, config }
    }

    /// Детектор на встроенных словарях OpenSubtitles.
    pub fn with_bundled(config: DetectorConfig) -> Self {
        Self::new(FrequencyTables::bundled(), config)
    }

    /// Решение для набранного слова при текущей раскладке `current`.
    ///
    /// Регистр не влияет на решение: проверка и перекладка идут по `to_lowercase`.
    pub fn decide(&self, word: &str, current: Language) -> Decision {
        if word.chars().count() < self.config.min_word_len {
            return Decision::Keep;
        }
        let lower = word.to_lowercase();
        if self.config.excluded_words.contains(&lower) {
            return Decision::Keep;
        }
        if self.freq.table(current).contains_key(&lower) {
            return Decision::Keep;
        }
        let target = current.other();
        let converted = convert(&lower, current, target);
        if converted == lower {
            return Decision::Keep;
        }
        if self.freq.table(target).contains_key(&converted) {
            return Decision::Convert;
        }
        Decision::Keep
    }

    /// Слово (в любом регистре) известно словарю языка.
    pub fn has_word(&self, word: &str, lang: Language) -> bool {
        self.freq.table(lang).contains_key(&word.to_lowercase())
    }
}
