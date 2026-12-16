//! Перенос регистра с одного текста на другой.
//!
//! Общая операция для автозамены (регистр набранного слова переносится на
//! перекладку), офлайн-проверки опечаток и ручной конвертации.

/// Python-семантика `str.isupper`: все cased-символы заглавные и есть хотя бы
/// один cased-символ.
fn py_isupper(s: &str) -> bool {
    let mut cased = false;
    for ch in s.chars() {
        if ch.is_lowercase() {
            return false;
        }
        if ch.is_uppercase() {
            cased = true;
        }
    }
    cased
}

/// Python-семантика `str.islower`.
fn py_islower(s: &str) -> bool {
    let mut cased = false;
    for ch in s.chars() {
        if ch.is_uppercase() {
            return false;
        }
        if ch.is_lowercase() {
            cased = true;
        }
    }
    cased
}

/// Перенести регистровый шаблон `source` на `target`.
///
/// - UPPER → `TARGET`, lower → `target`;
/// - Title («Первая заглавная») → `Target`;
/// - иначе — посимвольное сопоставление по позициям (`иНВЕРТИРОВАННЫЙ`
///   шаблон: `пРивет` + `пока` → `пОка`).
pub fn apply_case_from_source(source: &str, target: &str) -> String {
    if source.is_empty() || target.is_empty() {
        return target.to_string();
    }
    if py_isupper(source) {
        return target.to_uppercase();
    }
    if py_islower(source) {
        return target.to_lowercase();
    }
    let src: Vec<char> = source.chars().collect();
    let tgt: Vec<char> = target.chars().collect();
    // title-like: первая буква заглавная, остальные строчные
    let rest: String = src[1..].iter().collect();
    if src[0].is_uppercase() && py_islower(&rest) {
        let mut out = String::with_capacity(target.len());
        out.extend(tgt[0].to_uppercase());
        out.push_str(&tgt[1..].iter().collect::<String>().to_lowercase());
        return out;
    }
    // посимвольно
    let mut out = String::with_capacity(target.len());
    for (i, &ch) in tgt.iter().enumerate() {
        if i < src.len() && src[i].is_uppercase() {
            out.extend(ch.to_uppercase());
        } else {
            out.extend(ch.to_lowercase());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_source_or_target() {
        assert_eq!(apply_case_from_source("", "привет"), "привет");
        assert_eq!(apply_case_from_source("Привет", ""), "");
    }

    #[test]
    fn upper_lower_title() {
        assert_eq!(apply_case_from_source("GHB", "привет"), "ПРИВЕТ");
        assert_eq!(apply_case_from_source("ghb", "ПРИВЕТ"), "привет");
        assert_eq!(apply_case_from_source("Ghb", "ПОКА"), "Пока");
    }

    #[test]
    fn mixed_pattern() {
        assert_eq!(apply_case_from_source("пРивет", "пока"), "пОка");
        assert_eq!(apply_case_from_source("Привет", "ПОКА"), "Пока");
    }

    #[test]
    fn target_longer_than_source() {
        // хвост без информации о регистре — как есть (посимвольный шаблон)
        assert_eq!(apply_case_from_source("пР", "привет"), "пРивет");
        // целиком UPPER — как в Python `"ПР".isupper()`
        assert_eq!(apply_case_from_source("ПР", "привет"), "ПРИВЕТ");
    }
}
