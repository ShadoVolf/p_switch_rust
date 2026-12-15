//! Текстовые операции: регистры, транслит, дифф правок.
//!
//! Все функции чистые (без I/O и без WinAPI). Используются для ручной
//! конвертации, меню трея и окна подтверждения.

use crate::core::layout::{Language, convert};
use std::sync::OnceLock;

/// Режим смены регистра.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaseMode {
    /// ПРОПИСНЫЕ
    Upper,
    /// строчные
    Lower,
    /// Как в предложениях
    Sentence,
    /// Каждое Слово
    Title,
    /// иНВЕРТИРОВАТЬ
    Invert,
}

impl CaseMode {
    /// Разобрать имя режима CLI: `upper` / `lower` / `sentence` / `title` /
    /// `invert`; иначе `None`.
    pub fn parse(s: &str) -> Option<CaseMode> {
        match s.to_ascii_lowercase().as_str() {
            "upper" => Some(CaseMode::Upper),
            "lower" => Some(CaseMode::Lower),
            "sentence" => Some(CaseMode::Sentence),
            "title" => Some(CaseMode::Title),
            "invert" => Some(CaseMode::Invert),
            _ => None,
        }
    }
}

/// Изменить регистр текста.
pub fn change_case(text: &str, mode: CaseMode) -> String {
    match mode {
        CaseMode::Upper => text.to_uppercase(),
        CaseMode::Lower => text.to_lowercase(),
        CaseMode::Invert => {
            let mut out = String::with_capacity(text.len());
            for ch in text.chars() {
                if ch.is_uppercase() {
                    out.extend(ch.to_lowercase());
                } else {
                    out.extend(ch.to_uppercase());
                }
            }
            out
        }
        CaseMode::Title => title_case(text),
        CaseMode::Sentence => sentence_case(text),
    }
}

/// Разбить текст на последовательности пробельных и непробельных символов
/// (аналог `re.split(r"(\s+)")` с сохранением разделителей).
fn split_ws_chunks(text: &str) -> Vec<&str> {
    let mut chunks = Vec::new();
    let mut start = 0;
    let mut in_ws = false;
    for (i, ch) in text.char_indices() {
        let ws = ch.is_whitespace();
        if i == 0 {
            in_ws = ws;
        } else if ws != in_ws {
            chunks.push(&text[start..i]);
            start = i;
            in_ws = ws;
        }
    }
    if start < text.len() {
        chunks.push(&text[start..]);
    }
    chunks
}

/// Каждое слово с заглавной (слова разделяются пробелами/пунктуацией).
fn title_case(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for chunk in split_ws_chunks(text) {
        if chunk.chars().next().is_some_and(char::is_whitespace) {
            out.push_str(chunk);
            continue;
        }
        // первая буква слова — верхний регистр, остальное — нижний
        match chunk.char_indices().find(|&(_, ch)| ch.is_alphabetic()) {
            None => out.push_str(chunk),
            Some((i, ch)) => {
                out.push_str(&chunk[..i]);
                out.extend(ch.to_uppercase());
                out.push_str(&chunk[i + ch.len_utf8()..].to_lowercase());
            }
        }
    }
    out
}

/// Как в предложениях: после `.!?` — заглавная, иначе строчные.
fn sentence_case(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut capitalize_next = true;
    for ch in text.chars() {
        if ch.is_alphabetic() {
            if capitalize_next {
                out.extend(ch.to_uppercase());
                capitalize_next = false;
            } else {
                out.extend(ch.to_lowercase());
            }
        } else {
            out.push(ch);
            if matches!(ch, '.' | '!' | '?') {
                capitalize_next = true;
            }
        }
    }
    out
}

/// Направление транслита.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TranslitDirection {
    /// кириллица → латиница
    RuEn,
    /// латиница → кириллица
    EnRu,
    /// авто по преобладанию алфавита
    Auto,
}

impl TranslitDirection {
    /// Разобрать цель транслита для CLI: `"en"` — латиница (русская строка
    /// станет `privet`), `"ru"` — кириллица (`privet` → `привет`).
    pub fn parse(s: &str) -> Option<TranslitDirection> {
        match s.to_ascii_lowercase().as_str() {
            // результат — латиница
            "en" | "ru_en" => Some(TranslitDirection::RuEn),
            // результат — кириллица
            "ru" | "en_ru" => Some(TranslitDirection::EnRu),
            _ => None,
        }
    }
}

/// ГОСТ 7.79-2000 (система Б) упрощённый транслит: кириллица → латиница.
const RU_TO_LAT: [(char, &str); 33] = [
    ('а', "a"),
    ('б', "b"),
    ('в', "v"),
    ('г', "g"),
    ('д', "d"),
    ('е', "e"),
    ('ё', "yo"),
    ('ж', "zh"),
    ('з', "z"),
    ('и', "i"),
    ('й', "j"),
    ('к', "k"),
    ('л', "l"),
    ('м', "m"),
    ('н', "n"),
    ('о', "o"),
    ('п', "p"),
    ('р', "r"),
    ('с', "s"),
    ('т', "t"),
    ('у', "u"),
    ('ф', "f"),
    ('х', "x"),
    ('ц', "c"),
    ('ч', "ch"),
    ('ш', "sh"),
    ('щ', "shh"),
    ('ъ', "''"),
    ('ы', "y"),
    ('ь', "'"),
    ('э', "e"),
    ('ю', "yu"),
    ('я', "ya"),
];

fn lower1(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// Обратный порядок замен: более длинные первые, чтобы «щ» не превратился
/// в «sh»+«h». Внутри одной длины — порядок `RU_TO_LAT` (например, «е»
/// выигрывает у «э» для латинской «e»).
fn lat_to_ru_ordered() -> &'static Vec<(Vec<char>, char)> {
    static ORDERED: OnceLock<Vec<(Vec<char>, char)>> = OnceLock::new();
    ORDERED.get_or_init(|| {
        let mut pairs: Vec<(Vec<char>, char)> = RU_TO_LAT
            .iter()
            .map(|&(ru, lat)| (lat.chars().collect(), ru))
            .collect();
        pairs.sort_by_key(|a| std::cmp::Reverse(a.0.len()));
        pairs
    })
}

/// Транслит по ГОСТ 7.79-2000 (система Б).
///
/// `direction::Auto` выбирает сторону по преобладанию алфавита.
pub fn transliterate(text: &str, direction: TranslitDirection) -> String {
    let direction = match direction {
        TranslitDirection::Auto => auto_direction(text),
        other => other,
    };
    match direction {
        TranslitDirection::RuEn => translit_ru_to_lat(text),
        TranslitDirection::EnRu => translit_lat_to_ru(text),
        TranslitDirection::Auto => unreachable!("auto уже раскрыт"),
    }
}

fn auto_direction(text: &str) -> TranslitDirection {
    let lower = text.to_lowercase();
    let ru = lower
        .chars()
        .filter(|c| RU_TO_LAT.iter().any(|&(k, _)| k == *c))
        .count();
    let lat = lower.chars().filter(|c| c.is_ascii_lowercase()).count();
    if ru >= lat {
        TranslitDirection::RuEn
    } else {
        TranslitDirection::EnRu
    }
}

fn translit_ru_to_lat(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        let low = lower1(ch);
        match RU_TO_LAT.iter().find(|&&(k, _)| k == low) {
            Some(&(_, mapped)) => {
                if ch.is_uppercase() {
                    out.push_str(&mapped.to_uppercase());
                } else {
                    out.push_str(mapped);
                }
            }
            None => out.push(ch),
        }
    }
    out
}

fn translit_lat_to_ru(text: &str) -> String {
    let src: Vec<char> = text.chars().collect();
    let low: Vec<char> = text.to_lowercase().chars().collect();
    if src.len() != low.len() {
        // экзотический регистр, меняющий длину: без многобуквенных замен
        return translit_lat_to_ru_simple(&src);
    }
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < src.len() {
        let mut matched = false;
        for (lat, ru) in lat_to_ru_ordered().iter() {
            if low[i..].starts_with(lat.as_slice()) {
                // регистр по первой букве исходного фрагмента
                if src[i].is_uppercase() {
                    out.extend(ru.to_uppercase());
                } else {
                    out.push(*ru);
                }
                i += lat.len();
                matched = true;
                break;
            }
        }
        if !matched {
            out.push(src[i]);
            i += 1;
        }
    }
    out
}

fn translit_lat_to_ru_simple(src: &[char]) -> String {
    let mut out = String::new();
    for &ch in src {
        let low = lower1(ch);
        match lat_to_ru_ordered()
            .iter()
            .find(|(lat, _)| lat.len() == 1 && lat[0] == low)
        {
            Some(&(_, ru)) => {
                if ch.is_uppercase() {
                    out.extend(ru.to_uppercase());
                } else {
                    out.push(ru);
                }
            }
            None => out.push(ch),
        }
    }
    out
}

/// Переложить текст в «другую» раскладку (EN↔RU) по преобладанию алфавита.
pub fn layout_convert_auto(text: &str) -> String {
    let lower = text.to_lowercase();
    let ru = lower
        .chars()
        .filter(|c| matches!(c, 'а'..='я' | 'ё'))
        .count();
    let en = lower.chars().filter(|c| c.is_ascii_lowercase()).count();
    if ru >= en {
        convert(text, Language::Ru, Language::En)
    } else {
        convert(text, Language::En, Language::Ru)
    }
}

/// Один фрагмент диффа: исходный ↔ исправленный.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditSpan {
    /// Индекс начала в `original` (в байтах).
    pub start: usize,
    /// Индекс конца в `original` (в байтах, не включительно).
    pub end: usize,
    /// Исходный фрагмент.
    pub original: String,
    /// Замена.
    pub replacement: String,
    /// Применяется ли правка (галочка в окне подтверждения).
    pub accepted: bool,
}

impl EditSpan {
    /// Принятая правка.
    pub fn new(
        start: usize,
        end: usize,
        original: impl Into<String>,
        replacement: impl Into<String>,
    ) -> Self {
        Self {
            start,
            end,
            original: original.into(),
            replacement: replacement.into(),
            accepted: true,
        }
    }

    /// Установить флаг «принято» (цепочка).
    pub fn accepted(mut self, accepted: bool) -> Self {
        self.accepted = accepted;
        self
    }
}

struct Token {
    start: usize,
    end: usize,
    text: String,
}

/// Токенизация: слова и разделители отдельно, чтобы индексы были точными
/// (аналог `re.finditer(r"\S+|\s+")`).
fn tokenize(s: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut start = 0;
    let mut in_ws = false;
    for (i, ch) in s.char_indices() {
        let ws = ch.is_whitespace();
        if i == 0 {
            in_ws = ws;
        } else if ws != in_ws {
            tokens.push(Token {
                start,
                end: i,
                text: s[start..i].to_string(),
            });
            start = i;
            in_ws = ws;
        }
    }
    if start < s.len() {
        tokens.push(Token {
            start,
            end: s.len(),
            text: s[start..].to_string(),
        });
    }
    tokens
}

/// Простой пословный дифф для окна подтверждения.
///
/// Разбивает оба текста на слова/разделители и сопоставляет токены по порядку.
/// Различающиеся токены дают [`EditSpan`], одинаковые пропускаются. Если
/// длины токенов разные — «лишние» токены схлопываются в один span в конце.
pub fn compute_edits(original: &str, corrected: &str) -> Vec<EditSpan> {
    if original == corrected {
        return Vec::new();
    }
    let o_toks = tokenize(original);
    let c_toks = tokenize(corrected);
    let mut edits = Vec::new();
    let (mut i, mut j) = (0usize, 0usize);
    while i < o_toks.len() && j < c_toks.len() {
        let ot = &o_toks[i];
        let ct = &c_toks[j];
        if ot.text == ct.text {
            i += 1;
            j += 1;
            continue;
        }
        // чисто-пробельные различия тоже идут одной правкой ot → ct
        edits.push(EditSpan::new(ot.start, ot.end, &ot.text, &ct.text));
        i += 1;
        j += 1;
    }
    // хвост original — удаления
    while i < o_toks.len() {
        let ot = &o_toks[i];
        edits.push(EditSpan::new(ot.start, ot.end, &ot.text, ""));
        i += 1;
    }
    // хвост corrected — вставки, привязанные к концу original
    while j < c_toks.len() {
        let ct = &c_toks[j];
        let end = original.len();
        edits.push(EditSpan::new(end, end, "", &ct.text));
        j += 1;
    }
    edits
}

/// Применить только accepted-правки (справа налево, чтобы индексы не съезжали).
///
/// Правки с одинаковой позицией (вставки хвоста диффа) применяются в обратном
/// порядке списка — так фрагменты оказываются в исходном порядке.
pub fn apply_edits(original: &str, edits: &[EditSpan]) -> String {
    let accepted: Vec<&EditSpan> = edits.iter().filter(|e| e.accepted).collect();
    let mut order: Vec<usize> = (0..accepted.len()).collect();
    // убывание start, при равных start — убывание индекса в списке
    order.sort_by(|&a, &b| (accepted[b].start, b).cmp(&(accepted[a].start, a)));
    let mut result = original.to_string();
    for &idx in order.iter() {
        let edit = accepted[idx];
        result.replace_range(edit.start..edit.end, &edit.replacement);
    }
    result
}
