//! Автозамена набранного слова по разделителю: детектор + конвертация +
//! перенос регистра.
//!
//! Платформонезависимый слой: на вход — VK-слова и текущая раскладка, на
//! выход — решение и строка для печати. Случайно залипший Caps/Shift даёт
//! «ПРивет» — такой регистр исправляется без смены раскладки.

use crate::core::case::apply_case_from_source;
use crate::core::detector::{Decision, Detector};
use crate::core::layout::{Language, convert};
use crate::core::vk_map::vks_to_word;

/// Действие автозамены для набранного слова.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Ничего не делать.
    None,
    /// Переложить в другую раскладку.
    Convert,
    /// Исправить «залипший» регистр (ПРивет → Привет).
    FixCase,
}

/// Результат разбора набранного слова.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplaceResult {
    /// Решение.
    pub action: Action,
    /// Текст, как его «видит» текущая раскладка.
    pub typed: String,
    /// Что печатать вместо `typed` (без разделителя); `None` при Action::None.
    pub replacement: Option<String>,
    /// Целевая раскладка после convert (для переключения OS-раскладки).
    pub target_lang: Option<Language>,
}

impl ReplaceResult {
    fn none(typed: String) -> Self {
        Self {
            action: Action::None,
            typed,
            replacement: None,
            target_lang: None,
        }
    }
}

/// «ПРивет» при случайном Caps/Shift: смешанный регистр не Title.
///
/// Не трогаем: all-lower, ALL-CAPS, Title (Xxxxx).
pub fn looks_like_stuck_caps(word: &str) -> bool {
    let letters: Vec<char> = word.chars().filter(|c| c.is_alphabetic()).collect();
    if word.chars().count() < 2 || letters.len() < 2 {
        return false;
    }
    let n_upper = letters.iter().filter(|c| c.is_uppercase()).count();
    let n_lower = letters.len() - n_upper;
    if n_lower == 0 || n_upper == 0 {
        return false;
    }
    // Title: первая upper, остальные lower
    !(letters[0].is_uppercase() && letters[1..].iter().all(|c| c.is_lowercase()))
}

/// ПРивет → Привет; пР1веТ9 → Пр1вет9 (первая буква заглавная, остальное
/// строчные; цифры и знаки не меняются).
pub fn fix_stuck_case(word: &str) -> String {
    let mut out = String::with_capacity(word.len());
    let mut first_alpha = true;
    for ch in word.chars() {
        if ch.is_alphabetic() {
            if first_alpha {
                out.extend(ch.to_uppercase());
                first_alpha = false;
            } else {
                out.extend(ch.to_lowercase());
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Решает, нужно ли заменить набранное слово, и чем.
pub struct AutoReplace {
    detector: Detector,
    enabled: bool,
}

impl AutoReplace {
    /// Автозамена на детекторе; `enabled=false` — ничего не делать.
    pub fn new(detector: Detector, enabled: bool) -> Self {
        Self { detector, enabled }
    }

    /// Разобрать слово из VK при раскладке `current`.
    ///
    /// `uppers` — посимвольный Shift/Caps (как в
    /// [`vks_to_word`](crate::core::vk_map::vks_to_word)).
    pub fn evaluate(
        &self,
        vks: &[u16],
        current: Language,
        uppers: Option<&[bool]>,
    ) -> ReplaceResult {
        let typed = vks_to_word(vks, current, uppers);
        if typed.is_empty() || !self.enabled {
            return ReplaceResult::none(typed);
        }

        // 1) залипший Caps / кривой регистр
        if looks_like_stuck_caps(&typed) {
            let fixed = fix_stuck_case(&typed);
            if fixed != typed {
                return ReplaceResult {
                    action: Action::FixCase,
                    replacement: Some(fixed),
                    target_lang: None,
                    typed,
                };
            }
        }

        // 2) перекладка раскладки
        if self.detector.decide(&typed, current) != Decision::Convert {
            return ReplaceResult::none(typed);
        }
        let target = current.other();
        let converted = convert(&typed.to_lowercase(), current, target);
        let replacement = apply_case_from_source(&typed, &converted);
        ReplaceResult {
            action: Action::Convert,
            replacement: Some(replacement),
            target_lang: Some(target),
            typed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::detector::{DetectorConfig, FrequencyTables};

    fn detector() -> Detector {
        let mut tables = FrequencyTables::bundled();
        tables.insert_word(Language::Ru, "привет", 10_000);
        tables.insert_word(Language::En, "hello", 10_000);
        Detector::new(tables, DetectorConfig::default())
    }

    fn vks(word: &str) -> Vec<u16> {
        word.chars()
            .map(|c| c.to_ascii_uppercase() as u16)
            .collect()
    }

    #[test]
    fn stuck_caps_detect() {
        assert!(looks_like_stuck_caps("ПРивет"));
        assert!(!looks_like_stuck_caps("Привет"));
        assert!(!looks_like_stuck_caps("привет"));
        assert!(!looks_like_stuck_caps("ПРИВЕТ"));
        assert!(!looks_like_stuck_caps("П"));
        assert!(!looks_like_stuck_caps("Я1"));
    }

    #[test]
    fn stuck_caps_fix() {
        assert_eq!(fix_stuck_case("ПРивет"), "Привет");
        assert_eq!(fix_stuck_case("пР1веТ9"), "Пр1вет9");
    }

    #[test]
    fn convert_ghbdtn() {
        let ar = AutoReplace::new(detector(), true);
        let r = ar.evaluate(&vks("ghbdtn"), Language::En, None);
        assert_eq!(r.action, Action::Convert);
        assert_eq!(r.typed, "ghbdtn");
        assert_eq!(r.replacement.as_deref(), Some("привет"));
        assert_eq!(r.target_lang, Some(Language::Ru));
    }

    #[test]
    fn keep_real_word() {
        let ar = AutoReplace::new(detector(), true);
        let r = ar.evaluate(&vks("hello"), Language::En, None);
        assert_eq!(r.action, Action::None);
        assert!(r.replacement.is_none());
    }

    #[test]
    fn disabled() {
        let ar = AutoReplace::new(detector(), false);
        let r = ar.evaluate(&vks("ghbdtn"), Language::En, None);
        assert_eq!(r.action, Action::None);
    }

    #[test]
    fn case_preserved() {
        let ar = AutoReplace::new(detector(), true);
        let uppers = [true, false, false, false, false, false];
        let r = ar.evaluate(&vks("GHBDTN"), Language::En, Some(&uppers));
        assert_eq!(r.action, Action::Convert);
        assert_eq!(r.replacement.as_deref(), Some("Привет"));
    }

    #[test]
    fn fix_case_action() {
        // «ПРивет» — залипший Caps: фиксируется без смены раскладки
        let ar = AutoReplace::new(detector(), true);
        let uppers = [true, true, false, false, false, false];
        let r = ar.evaluate(&vks("GHBDTN"), Language::Ru, Some(&uppers));
        assert_eq!(r.action, Action::FixCase);
        assert_eq!(r.replacement.as_deref(), Some("Привет"));
        assert_eq!(r.target_lang, None);
    }

    #[test]
    fn empty_vks() {
        let ar = AutoReplace::new(detector(), true);
        assert_eq!(ar.evaluate(&[], Language::En, None).action, Action::None);
    }

    #[test]
    fn word_shorter_than_min_kept() {
        let ar = AutoReplace::new(detector(), true);
        assert_eq!(
            ar.evaluate(&vks("a"), Language::En, None).action,
            Action::None
        );
    }
}
