//! Тесты логики буфера обмена (без WinAPI): история, предпросмотр, значения
//! по умолчанию.

use pswitcher::win::clipboard::{
    ClipKind, ClipboardHistory, ClipboardSnapshot, DEFAULT_PASSWORD_MANAGERS, HistoryEntry,
    dib_dimensions, dib_to_bmp_bytes,
};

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
        dib: None,
        has_dib: false,
        restorable: true,
    };
    assert!(s.has_text && s.text.as_deref() == Some("hi"));
    // нересторабельный снимок (чужие форматы, например файлы CF_HDROP)
    let foreign = ClipboardSnapshot {
        text: None,
        has_text: false,
        dib: None,
        has_dib: false,
        restorable: false,
    };
    assert!(s.restorable && !foreign.restorable);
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

// --- изображения (этап 5) ---

/// Минимальный корректный DIB: BITMAPINFOHEADER 40 байт, 2x1, 24 bpp.
fn dib_2x1() -> Vec<u8> {
    let mut dib = Vec::new();
    dib.extend_from_slice(&40u32.to_le_bytes()); // biSize
    dib.extend_from_slice(&2i32.to_le_bytes()); // biWidth
    dib.extend_from_slice(&1i32.to_le_bytes()); // biHeight
    dib.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    dib.extend_from_slice(&24u16.to_le_bytes()); // biBitCount
    dib.extend_from_slice(&0u32.to_le_bytes()); // biCompression (BI_RGB)
    dib.extend_from_slice(&6u32.to_le_bytes()); // biSizeImage
    dib.extend_from_slice(&0i32.to_le_bytes()); // biXPelsPerMeter
    dib.extend_from_slice(&0i32.to_le_bytes()); // biYPelsPerMeter
    dib.extend_from_slice(&0u32.to_le_bytes()); // biClrUsed
    dib.extend_from_slice(&0u32.to_le_bytes()); // biClrImportant
    dib.extend_from_slice(&[0xFF, 0x00, 0x00, 0x00, 0x00, 0x00]); // пиксели + выравнивание
    dib
}

#[test]
fn dib_dimensions_parsed() {
    assert_eq!(dib_dimensions(&dib_2x1()), Some((2, 1)));
    assert_eq!(dib_dimensions(&[]), None);
    assert_eq!(dib_dimensions(&[0u8; 10]), None);
    // нулевая ширина — не изображение
    let mut bad = dib_2x1();
    bad[4..8].copy_from_slice(&0i32.to_le_bytes());
    assert_eq!(dib_dimensions(&bad), None);
}

#[test]
fn dib_dimensions_top_down_negative_height() {
    let mut dib = dib_2x1();
    dib[8..12].copy_from_slice(&(-1i32).to_le_bytes()); // TopDown
    assert_eq!(dib_dimensions(&dib), Some((2, 1)));
}

#[test]
fn image_entry_preview_and_kind() {
    let entry = HistoryEntry::image(dib_2x1());
    assert_eq!(entry.kind, ClipKind::Image);
    assert_eq!(entry.preview(80), "изображение 2x1");
    assert!(entry.image_dib.is_some());
}

#[test]
fn image_dedup_same_content() {
    let h = ClipboardHistory::with_max_entries(10).exclude_password_managers(false);
    h.add_entry(HistoryEntry::image(dib_2x1()));
    h.add_text("текст");
    h.add_entry(HistoryEntry::image(dib_2x1())); // дубль — поднимается
    assert_eq!(h.len(), 2);
    assert_eq!(h.entries()[0].kind, ClipKind::Image);
}

#[test]
fn image_and_text_coexist_and_pin() {
    let h = ClipboardHistory::with_max_entries(2).exclude_password_managers(false);
    let img = h.add_entry(HistoryEntry::image(dib_2x1()));
    h.toggle_pin(img.id).unwrap();
    h.add_text("a");
    h.add_text("b");
    // pinned-изображение не вытеснено
    assert!(h.entries().iter().any(|e| e.kind == ClipKind::Image));
}

#[test]
fn search_finds_image_by_kind_word() {
    let h = ClipboardHistory::with_max_entries(10).exclude_password_managers(false);
    h.add_entry(HistoryEntry::image(dib_2x1()));
    h.add_text("hello");
    assert_eq!(h.search("изображ").len(), 1);
    assert_eq!(h.search("hello").len(), 1);
    assert_eq!(h.search("").len(), 2);
}

#[test]
fn dib_to_bmp_wraps_file_header() {
    let dib = dib_2x1();
    let bmp = dib_to_bmp_bytes(&dib).unwrap();
    assert_eq!(&bmp[..2], b"BM");
    // bfSize = размер файла = 14 + DIB
    let size = u32::from_le_bytes(bmp[2..6].try_into().unwrap());
    assert_eq!(size as usize, 14 + dib.len());
    // bfOffBits = 14 + 40 (палитры нет при 24bpp/0 цветов)
    let off = u32::from_le_bytes(bmp[10..14].try_into().unwrap());
    assert_eq!(off, 54);
    assert_eq!(&bmp[14..], dib.as_slice());
    assert!(dib_to_bmp_bytes(&[0u8; 5]).is_none());
}

#[test]
fn dib_to_bmp_with_palette() {
    // 8bpp с палитрой 2 цвета: biClrUsed=2 → смещение 14+40+8=62
    let mut dib = Vec::new();
    dib.extend_from_slice(&40u32.to_le_bytes());
    dib.extend_from_slice(&1i32.to_le_bytes()); // width
    dib.extend_from_slice(&1i32.to_le_bytes()); // height
    dib.extend_from_slice(&1u16.to_le_bytes()); // planes
    dib.extend_from_slice(&8u16.to_le_bytes()); // 8bpp
    dib.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    dib.extend_from_slice(&0u32.to_le_bytes());
    dib.extend_from_slice(&0i32.to_le_bytes());
    dib.extend_from_slice(&0i32.to_le_bytes());
    dib.extend_from_slice(&2u32.to_le_bytes()); // biClrUsed = 2
    dib.extend_from_slice(&0u32.to_le_bytes());
    dib.extend_from_slice(&[0, 0, 0, 0, 255, 255, 255, 0]); // палитра
    dib.extend_from_slice(&[0u8; 4]); // пиксели, выровнены до 4
    let bmp = dib_to_bmp_bytes(&dib).unwrap();
    let off = u32::from_le_bytes(bmp[10..14].try_into().unwrap());
    assert_eq!(off, 62);
}
