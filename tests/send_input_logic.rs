//! Тесты логики эмуляции ввода (без реального SendInput).

use pswitcher::win::send_input::apply_case_pattern;

#[test]
fn all_upper() {
    assert_eq!(apply_case_pattern("GHBDTN", "привет"), "ПРИВЕТ");
}

#[test]
fn all_lower() {
    assert_eq!(apply_case_pattern("ghbdtn", "ПРИВЕТ"), "привет");
}

#[test]
fn title_like() {
    assert_eq!(apply_case_pattern("Ghbdtn", "привет"), "Привет");
}

#[test]
fn mixed_per_char() {
    assert_eq!(apply_case_pattern("GhBdTn", "привет"), "ПрИвЕт");
}

#[test]
fn empty_inputs() {
    assert_eq!(apply_case_pattern("", "x"), "x");
    assert_eq!(apply_case_pattern("x", ""), "");
}

#[test]
fn single_upper_uppercases_all() {
    // «A».isupper() — True (как в Python): цель целиком в верхний регистр
    assert_eq!(apply_case_pattern("A", "bc"), "BC");
}
