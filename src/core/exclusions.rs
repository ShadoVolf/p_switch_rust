//! Исключения: приложения (по exe) и слова, которые не трогает
//! автоопределение.
//!
//! Приложение-исключение (по умолчанию — менеджеры паролей): в нём нет
//! никаких вмешательств — ни автозамены, ни ручных операций над текстом.
//! Слово-исключение (например, ник или аббревиатура): детектор раскладки
//! его не переключает.

use crate::core::detector::DetectorConfig;
use std::collections::HashSet;

/// Нормализовать имя процесса: lower, без `.exe`.
pub fn normalize_app_name(name: &str) -> String {
    let name = name.trim().to_lowercase();
    name.strip_suffix(".exe")
        .unwrap_or(name.as_str())
        .to_string()
}

/// Нормализовать слово-исключение: lower, без пробелов.
pub fn normalize_word(word: &str) -> String {
    word.trim().to_lowercase()
}

/// Приложения-исключения по умолчанию: менеджеры паролей.
pub const DEFAULT_EXCLUDED_APPS: &[&str] = &[
    "keepass",
    "keepassxc",
    "keepassxc-proxy",
    "1password",
    "bitwarden",
    "lastpass",
    "dashlane",
    "enpass",
    "roboform",
    "passwordsafe",
    "pwsafe",
    "authenticator",
    "authy",
];

/// Активный набор исключений (собирается из настроек).
#[derive(Clone, Debug)]
pub struct Exclusions {
    /// Имена процессов (нормализованные, без `.exe`).
    pub apps: HashSet<String>,
    /// Слова-исключения (lowercase).
    pub words: HashSet<String>,
}

impl Default for Exclusions {
    fn default() -> Self {
        Self::from_settings([], [])
    }
}

impl Exclusions {
    /// Собрать исключения из списков настроек; приложения-исключения по
    /// умолчанию всегда входят в набор.
    pub fn from_settings<'a>(
        excluded_apps: impl IntoIterator<Item = &'a str>,
        excluded_words: impl IntoIterator<Item = &'a str>,
    ) -> Self {
        let apps: HashSet<String> = DEFAULT_EXCLUDED_APPS
            .iter()
            .map(|s| (*s).to_string())
            .chain(excluded_apps.into_iter().map(normalize_app_name))
            .collect();
        let words: HashSet<String> = excluded_words
            .into_iter()
            .map(normalize_word)
            .filter(|w| !w.is_empty())
            .collect();
        Self { apps, words }
    }

    /// Имя процесса (exe) в исключениях?
    pub fn is_app_excluded(&self, process_name: Option<&str>) -> bool {
        let Some(name) = process_name else {
            return false;
        };
        self.apps.contains(&normalize_app_name(name))
    }

    /// Слово (в любом регистре) в исключениях?
    pub fn is_word_excluded(&self, word: &str) -> bool {
        self.words.contains(&normalize_word(word))
    }

    /// Настройки детектора с этими словами-исключениями.
    pub fn detector_config(&self, min_word_len: usize) -> DetectorConfig {
        DetectorConfig {
            min_word_len,
            excluded_words: self.words.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_app_name_variants() {
        assert_eq!(normalize_app_name("KeePass.exe"), "keepass");
        assert_eq!(normalize_app_name("  Bitwarden.EXE "), "bitwarden");
        assert_eq!(normalize_app_name("keepassxc"), "keepassxc");
    }

    #[test]
    fn normalize_word_lower() {
        assert_eq!(normalize_word("  GHBdtN "), "ghbdtn");
        assert_eq!(normalize_word("Тест"), "тест");
    }

    #[test]
    fn default_apps_are_password_managers() {
        assert!(DEFAULT_EXCLUDED_APPS.contains(&"keepass"));
        assert!(DEFAULT_EXCLUDED_APPS.contains(&"1password"));
        assert!(DEFAULT_EXCLUDED_APPS.contains(&"bitwarden"));
    }

    #[test]
    fn app_excluded() {
        let ex = Exclusions::from_settings([], []);
        assert!(ex.is_app_excluded(Some("KeePass.exe")));
        assert!(ex.is_app_excluded(Some("keepassxc")));
        assert!(!ex.is_app_excluded(Some("notepad.exe")));
    }

    #[test]
    fn custom_app_from_settings() {
        let ex = Exclusions::from_settings(["MyGame.Exe"], []);
        assert!(ex.is_app_excluded(Some("MyGame.exe")));
        assert!(ex.is_app_excluded(Some("mygame")));
    }

    #[test]
    fn none_and_empty_not_excluded() {
        let ex = Exclusions::from_settings([], []);
        assert!(!ex.is_app_excluded(None));
        assert!(!ex.is_app_excluded(Some("")));
    }

    #[test]
    fn word_excluded_case_insensitive() {
        let ex = Exclusions::from_settings([], ["GhbdtN"]);
        assert!(ex.is_word_excluded("ghbdtn"));
        assert!(ex.is_word_excluded("Ghbdtn"));
        assert!(!ex.is_word_excluded("hello"));
    }

    #[test]
    fn empty_words_skipped() {
        let ex = Exclusions::from_settings([], ["  ", ""]);
        assert!(ex.words.is_empty());
    }

    #[test]
    fn detector_config_carries_words() {
        let ex = Exclusions::from_settings([], ["  ТЕСТ "]);
        let config = ex.detector_config(3);
        assert!(config.excluded_words.contains("тест"));
        assert_eq!(config.min_word_len, 3);
    }
}
