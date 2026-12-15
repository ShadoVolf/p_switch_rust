//! Тесты логики буфера обмена (без WinAPI): история, предпросмотр, значения
//! по умолчанию.

use pswitcher::win::clipboard::{ClipboardHistory, ClipboardSnapshot, DEFAULT_PASSWORD_MANAGERS};

#[test]
fn preview_text() {
    let e = pswitcher::win::clipboard::HistoryEntry::text("hello\nworld");
    assert_eq!(e.preview(80), "hello world");
}

#[test]
fn preview_long() {
    let e = pswitcher::win::clipboard::HistoryEntry::text("a".repeat(100));
    let p = e.preview(20);
    assert!(p.ends_with('…'));
    assert_eq!(p.chars().count(), 20);
}

#[test]
fn preview_non_text() {
    let e = pswitcher::win::clipboard::HistoryEntry::text("x");
    // у записи с типом Text предпросмотр — текст; «пусто» — у не-текстовых
    assert_ne!(e.preview(80), "[пусто]");
}

#[test]
fn password_managers_list() {
    assert!(DEFAULT_PASSWORD_MANAGERS.contains(&"keepassxc"));
    assert!(DEFAULT_PASSWORD_MANAGERS.contains(&"bitwarden"));
}

#[test]
fn snapshot_defaults() {
    let s = ClipboardSnapshot {
        text: Some("hi".into()),
        has_text: true,
    };
    assert!(s.has_text && s.text.as_deref() == Some("hi"));
}

#[test]
fn history_add_and_order() {
    let h = ClipboardHistory::with_max_entries(3).exclude_password_managers(false);
    h.add_text("one");
    h.add_text("two");
    h.add_text("three");
    let texts: Vec<Option<String>> = h.entries().iter().map(|e| e.text.clone()).collect();
    assert_eq!(
        texts,
        vec![Some("three".into()), Some("two".into()), Some("one".into())]
    );
}

#[test]
fn history_maxlen() {
    let h = ClipboardHistory::with_max_entries(2).exclude_password_managers(false);
    h.add_text("a");
    h.add_text("b");
    h.add_text("c");
    assert_eq!(h.len(), 2);
    assert_eq!(h.entries()[0].text.as_deref(), Some("c"));
}

#[test]
fn history_clear() {
    let h = ClipboardHistory::new().exclude_password_managers(false);
    h.add_text("x");
    h.clear();
    assert_eq!(h.len(), 0);
}

#[test]
fn pin_protects_from_overflow() {
    let h = ClipboardHistory::with_max_entries(2).exclude_password_managers(false);
    let first = h.add_text("старый");
    h.toggle_pin(first.id);
    h.add_text("новый");
    h.add_text("новейший");
    let texts: Vec<Option<String>> = h.entries().iter().map(|e| e.text.clone()).collect();
    assert!(texts.contains(&Some("старый".into()))); // закреплённый не вытеснен
    assert_eq!(h.len(), 2);
}

#[test]
fn pin_protects_from_clear() {
    let h = ClipboardHistory::new().exclude_password_managers(false);
    let pinned = h.add_text("закреплён");
    h.toggle_pin(pinned.id);
    h.add_text("обычный");
    h.clear();
    let texts: Vec<Option<String>> = h.entries().iter().map(|e| e.text.clone()).collect();
    assert_eq!(texts, vec![Some("закреплён".into())]);
}

#[test]
fn toggle_pin_flips() {
    let h = ClipboardHistory::new().exclude_password_managers(false);
    let entry = h.add_text("x");
    assert_eq!(h.toggle_pin(entry.id), Some(true));
    assert_eq!(h.toggle_pin(entry.id), Some(false));
    assert_eq!(h.toggle_pin(9999), None);
}

#[test]
fn delete_entry() {
    let h = ClipboardHistory::new().exclude_password_managers(false);
    let entry = h.add_text("x");
    assert!(h.delete_entry(entry.id));
    assert!(!h.delete_entry(entry.id));
    assert_eq!(h.len(), 0);
}

#[test]
fn duplicate_raises_to_top() {
    let h = ClipboardHistory::with_max_entries(10).exclude_password_managers(false);
    h.add_text("a");
    h.add_text("b");
    h.add_text("a"); // дубль поднимается наверх, а не дублируется
    let texts: Vec<Option<String>> = h.entries().iter().map(|e| e.text.clone()).collect();
    assert_eq!(texts, vec![Some("a".into()), Some("b".into())]);
}

#[test]
fn search() {
    let h = ClipboardHistory::new().exclude_password_managers(false);
    h.add_text("Привет мир");
    h.add_text("hello world");
    let found: Vec<Option<String>> = h.search("мир").iter().map(|e| e.text.clone()).collect();
    assert_eq!(found, vec![Some("Привет мир".into())]);
    assert_eq!(h.search("").len(), 2);
    assert_eq!(h.search("WORLD").len(), 1); // регистронезависимо
}
