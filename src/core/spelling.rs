//! Офлайн-проверка опечаток по словарю: без интернета, мгновенно.
//!
//! Кандидаты — все слова на расстоянии одной правки (редакционное
//! расстояние 1): пропущенная буква (вставка), лишняя (удаление),
//! неверная (замена), перестановка соседних. Кандидаты фильтруются
//! по частотному словарю и ранжируются по частоте: самый частотный —
//! первый. Результат уходит в окно подтверждения (EditSpan, дифф из
//! [`compute_edits`](crate::core::textops::compute_edits)), редкое слово
//! можно отклонить.
//!
//! Кандидат предлагается, только если он в `dominance` раз частотнее
//! набранного слова: в частотных словарях субтитров опечатки тоже
//! встречаются («пожалуста»), а редкое правильное слово трогать нельзя.

use crate::core::case::apply_case_from_source;
use crate::core::detector::FrequencyTables;
use crate::core::layout::Language;
use crate::core::textops::{EditSpan, apply_edits, compute_edits};

/// Вид правки кандидата (расстояние 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKind {
    /// Пропущена буква.
    Insert,
    /// Лишняя буква.
    Delete,
    /// Неверная буква.
    Substitute,
    /// Перестановка соседних букв.
    Transpose,
}

/// Кандидат исправления слова.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypoSuggestion {
    /// Слово из словаря (lowercase).
    pub word: String,
    /// Частота кандидата в словаре.
    pub frequency: u64,
    /// Вид правки.
    pub edit: EditKind,
}

/// Настройки офлайн-проверки.
#[derive(Clone, Copy, Debug)]
pub struct SpellingConfig {
    /// Слова короче не проверяются.
    pub min_word_len: usize,
    /// Сколько кандидатов возвращать.
    pub max_suggestions: usize,
    /// Кандидат предлагается, только если он в `dominance` раз частотнее
    /// набранного слова.
    pub dominance: u64,
}

impl Default for SpellingConfig {
    fn default() -> Self {
        Self {
            min_word_len: 2,
            max_suggestions: 3,
            dominance: 10,
        }
    }
}

/// Все слова на расстоянии одной правки от `word` (lowercase).
fn candidates(word: &[char], lang: Language) -> Vec<(Vec<char>, EditKind)> {
    let alphabet: Vec<char> = match lang {
        Language::En => "abcdefghijklmnopqrstuvwxyz".chars().collect(),
        Language::Ru => "абвгдеёжзийклмнопрстуфхцчшщъыьэюя".chars().collect(),
    };
    let mut result: Vec<(Vec<char>, EditKind)> = Vec::new();
    let len = word.len();

    // удаление: лишняя буква
    for i in 0..len {
        let mut cand = word.to_vec();
        cand.remove(i);
        result.push((cand, EditKind::Delete));
    }

    // перестановка соседних букв
    for i in 0..len.saturating_sub(1) {
        if word[i] != word[i + 1] {
            let mut cand = word.to_vec();
            cand.swap(i, i + 1);
            result.push((cand, EditKind::Transpose));
        }
    }

    // замена: неверная буква
    for i in 0..len {
        for &ch in &alphabet {
            if ch != word[i] {
                let mut cand = word.to_vec();
                cand[i] = ch;
                result.push((cand, EditKind::Substitute));
            }
        }
    }

    // вставка: пропущенная буква
    for i in 0..=len {
        for &ch in &alphabet {
            let mut cand = word.to_vec();
            cand.insert(i, ch);
            result.push((cand, EditKind::Insert));
        }
    }

    result
}

/// Исправление опечаток по частотным словарям (встроенным или своим).
pub struct OfflineTypoCorrector {
    freq: FrequencyTables,
    config: SpellingConfig,
}

impl OfflineTypoCorrector {
    /// Корректор на встроенных словарях OpenSubtitles.
    pub fn with_bundled(config: SpellingConfig) -> Self {
        Self {
            freq: FrequencyTables::bundled(),
            config,
        }
    }

    /// Корректор на своих таблицах (тесты, пользовательские словари).
    pub fn new(freq: FrequencyTables, config: SpellingConfig) -> Self {
        Self { freq, config }
    }

    /// Слово есть в словаре (ошибки в нём не ищем)?
    pub fn is_known(&self, word: &str, lang: Language) -> bool {
        self.freq.table(lang).contains_key(&word.to_lowercase())
    }

    /// Кандидаты исправления, начиная с самого частотного.
    ///
    /// Если набранное слово само есть в словаре (пусть и редкое — опечатки
    /// в субтитрах тоже частотны), кандидат предлагается только при явном
    /// превосходстве по частоте ([`SpellingConfig::dominance`]).
    pub fn suggest(&self, word: &str, lang: Language) -> Vec<TypoSuggestion> {
        self.suggest_with_limit(word, lang, self.config.max_suggestions)
    }

    /// [`suggest`](Self::suggest) с другим лимитом кандидатов.
    pub fn suggest_with_limit(
        &self,
        word: &str,
        lang: Language,
        limit: usize,
    ) -> Vec<TypoSuggestion> {
        let lower = word.trim().to_lowercase();
        let chars: Vec<char> = lower.chars().collect();
        if chars.len() < self.config.min_word_len || !chars.iter().all(|c| c.is_alphabetic()) {
            return Vec::new();
        }
        let table = self.freq.table(lang);
        let known_freq = table.get(&lower).copied().unwrap_or(0);
        let min_freq = known_freq.saturating_mul(self.config.dominance).max(1);
        let mut found: Vec<TypoSuggestion> = Vec::new();
        for (cand, edit) in candidates(&chars, lang) {
            let cand_str: String = cand.iter().collect();
            if cand_str == lower {
                continue; // само слово (после удаления дубля) не кандидат
            }
            if let Some(&freq) = table.get(&cand_str) {
                if freq >= min_freq {
                    found.push(TypoSuggestion {
                        word: cand_str,
                        frequency: freq,
                        edit,
                    });
                }
            }
        }
        found.sort_by(|a, b| b.frequency.cmp(&a.frequency).then(a.word.cmp(&b.word)));
        found.dedup_by(|a, b| a.word == b.word);
        found.truncate(limit);
        found
    }

    /// Лучший кандидат или `None` (проверка без изменений).
    pub fn correct_word(&self, word: &str, lang: Language) -> Option<String> {
        self.suggest_with_limit(word, lang, 1)
            .into_iter()
            .next()
            .map(|s| s.word)
    }

    /// Проверить текст: дифф правок для окна подтверждения.
    pub fn check_text(&self, text: &str, lang: Language) -> Vec<EditSpan> {
        match self.corrected_text(text, lang) {
            Some(corrected) => compute_edits(text, &corrected),
            None => Vec::new(),
        }
    }

    /// Применить отмеченные правки (галочки окна подтверждения).
    pub fn apply_text(&self, text: &str, edits: &[EditSpan]) -> String {
        apply_edits(text, edits)
    }

    /// Текст с заменёнными опечатками; `None` — если замен нет.
    fn corrected_text(&self, text: &str, lang: Language) -> Option<String> {
        let mut corrected = String::with_capacity(text.len());
        let mut changed = false;
        for token in split_keep_ws(text) {
            if token.chars().next().is_some_and(char::is_whitespace) {
                corrected.push_str(token);
                continue;
            }
            let (prefix, core, suffix) = split_token(token);
            if core.chars().count() < self.config.min_word_len {
                corrected.push_str(token);
                continue;
            }
            match self.correct_word(&core, lang) {
                None => corrected.push_str(token),
                Some(fixed) => {
                    let replacement =
                        format!("{prefix}{}{suffix}", apply_case_from_source(&core, &fixed));
                    if replacement != token {
                        changed = true;
                    }
                    corrected.push_str(&replacement);
                }
            }
        }
        changed.then_some(corrected)
    }
}

/// Токенизация с сохранением разделителей (аналог `re.split(r"(\s+)")`).
fn split_keep_ws(text: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut start = 0;
    let mut in_ws = false;
    for (i, ch) in text.char_indices() {
        let ws = ch.is_whitespace();
        if i == 0 {
            in_ws = ws;
        } else if ws != in_ws {
            tokens.push(&text[start..i]);
            start = i;
            in_ws = ws;
        }
    }
    if start < text.len() {
        tokens.push(&text[start..]);
    }
    tokens
}

/// Разбить токен: (не-буквенный префикс, буквенное ядро, не-буквенный суффикс).
fn split_token(token: &str) -> (String, String, String) {
    let chars: Vec<(usize, char)> = token.char_indices().collect();
    let first_alpha = chars.iter().find(|(_, c)| c.is_alphabetic());
    let last_alpha = chars.iter().rev().find(|(_, c)| c.is_alphabetic());
    match (first_alpha, last_alpha) {
        (Some((s, _)), Some((e, c))) => {
            let end = e + c.len_utf8();
            (
                token[..*s].to_string(),
                token[*s..end].to_string(),
                token[end..].to_string(),
            )
        }
        _ => (String::new(), String::new(), token.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Компактные словари для детерминированных тестов ранжирования.
    fn tables() -> FrequencyTables {
        let mut freq = FrequencyTables::new();
        for (word, f) in [("hello", 1000), ("help", 500), ("hell", 10), ("world", 900)] {
            freq.insert_word(Language::En, word, f);
        }
        for (word, f) in [
            ("привет", 1000),
            ("прививка", 5),
            ("право", 700),
            ("мир", 800),
            ("море", 50),
        ] {
            freq.insert_word(Language::Ru, word, f);
        }
        freq
    }

    fn corrector() -> OfflineTypoCorrector {
        OfflineTypoCorrector::new(tables(), SpellingConfig::default())
    }

    fn real_corrector() -> OfflineTypoCorrector {
        OfflineTypoCorrector::with_bundled(SpellingConfig::default())
    }

    // --- встроенные словари: критерии из issue ---

    #[test]
    fn prevet_to_privet() {
        assert_eq!(
            real_corrector()
                .correct_word("превет", Language::Ru)
                .as_deref(),
            Some("привет")
        );
    }

    #[test]
    fn pozhalusta_to_pozhalujsta() {
        assert_eq!(
            real_corrector()
                .correct_word("пожалуста", Language::Ru)
                .as_deref(),
            Some("пожалуйста")
        );
    }

    #[test]
    fn helo_suggests_dictionary_words() {
        let words: Vec<String> = real_corrector()
            .suggest_with_limit("helo", Language::En, 3)
            .into_iter()
            .map(|s| s.word)
            .collect();
        assert!(!words.is_empty());
        assert!(words.contains(&"hello".to_string()));
        assert!(
            words
                .iter()
                .all(|w| ["hello", "help", "hell"].contains(&w.as_str()))
        );
    }

    // --- виды правок ---

    #[test]
    fn missing_letter_insert() {
        // пропущена буква: helo -> hello
        assert_eq!(
            corrector().correct_word("helo", Language::En).as_deref(),
            Some("hello")
        );
    }

    #[test]
    fn extra_letter_delete() {
        assert_eq!(
            real_corrector()
                .correct_word("привеет", Language::Ru)
                .as_deref(),
            Some("привет")
        );
    }

    #[test]
    fn wrong_letter_substitute() {
        // неверная буква: helbo -> hello (замена b на l)
        assert_eq!(
            corrector().correct_word("helbo", Language::En).as_deref(),
            Some("hello")
        );
    }

    #[test]
    fn transpose() {
        assert_eq!(
            real_corrector()
                .correct_word("првиет", Language::Ru)
                .as_deref(),
            Some("привет")
        );
    }

    // --- ранжирование и фильтры ---

    #[test]
    fn most_frequent_first() {
        // helo: hello(1000), hell(10) — оба на расстоянии 1
        let suggestions = corrector().suggest("helo", Language::En);
        assert_eq!(suggestions[0].word, "hello");
        assert_eq!(suggestions[0].frequency, 1000);
    }

    #[test]
    fn rare_known_word_corrected_when_candidate_dominates() {
        // редкое слово словаря исправляется, если кандидат многократно
        // частотнее: hell(10) -> hello(1000)
        assert_eq!(
            corrector().correct_word("hell", Language::En).as_deref(),
            Some("hello")
        );
    }

    #[test]
    fn limit_suggestions() {
        assert_eq!(
            corrector()
                .suggest_with_limit("helo", Language::En, 1)
                .len(),
            1
        );
        assert!(
            corrector().suggest("helo", Language::En).len()
                <= SpellingConfig::default().max_suggestions
        );
    }

    #[test]
    fn known_word_no_suggestions() {
        assert!(corrector().suggest("hello", Language::En).is_empty());
    }

    #[test]
    fn unknown_word_no_suggestions() {
        assert!(corrector().suggest("zzzzzz", Language::En).is_empty());
    }

    #[test]
    fn short_word_skipped() {
        assert!(corrector().suggest("a", Language::En).is_empty());
    }

    #[test]
    fn non_alpha_skipped() {
        assert!(corrector().suggest("abc123", Language::En).is_empty());
    }

    #[test]
    fn case_insensitive() {
        assert_eq!(
            corrector().correct_word("HELO", Language::En).as_deref(),
            Some("hello")
        );
    }

    // --- check_text ---

    #[test]
    fn text_edits() {
        let edits = corrector().check_text("helo world", Language::En);
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].original, "helo");
        assert_eq!(edits[0].replacement, "hello");
    }

    #[test]
    fn clean_text_no_edits() {
        assert!(corrector().check_text("hello мир", Language::En).is_empty());
    }

    #[test]
    fn punctuation_preserved() {
        let edits = corrector().check_text("helo, world!", Language::En);
        assert_eq!(edits[0].original, "helo,");
        assert_eq!(edits[0].replacement, "hello,");
    }

    #[test]
    fn case_preserved() {
        let edits = corrector().check_text("Helo world", Language::En);
        assert_eq!(edits[0].original, "Helo");
        assert_eq!(edits[0].replacement, "Hello");
    }

    #[test]
    fn multiple_edits() {
        let mut freq = tables();
        freq.insert_word(Language::En, "world", 900);
        let c = OfflineTypoCorrector::new(freq, SpellingConfig::default());
        // wrold — перестановка в world
        let edits = c.check_text("helo wrold", Language::En);
        assert_eq!(edits.len(), 2);
    }

    #[test]
    fn apply_edits_and_reject() {
        let text = "helo world";
        let edits = corrector().check_text(text, Language::En);
        assert_eq!(corrector().apply_text(text, &edits), "hello world");
        // отклонённая правка не применяется
        let rejected: Vec<EditSpan> = edits
            .into_iter()
            .map(|mut e| {
                e.accepted = false;
                e
            })
            .collect();
        assert_eq!(corrector().apply_text(text, &rejected), "helo world");
    }

    #[test]
    fn russian_clean_text_no_edits() {
        assert!(
            corrector()
                .check_text("привет мир", Language::Ru)
                .is_empty()
        );
    }
}
