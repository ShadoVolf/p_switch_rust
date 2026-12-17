//! UI-слой без Win32: модели данных окон и трей-меню (этап 5).
//!
//! Здесь живёт логика UI: состав меню трея из состояния Runtime, подписи
//! пунктов, галочки правок окна подтверждения, строки списка истории и
//! шаблонов. Рисование/показ окон делает win-слой (`win/tray.rs`,
//! `win/dialogs.rs`) на Win32; он принимает уже готовые к отображению
//! структуры отсюда и возвращает пользовательские решения этим же типом.
//!
//! Значок-флаг раскладки — пиксельный ARGB 32x32 (`flag_icon_argb`): Win32
//! часть превращает его в HICON/α-канал сам; генерация здесь, потому что
//! это чистая функция.

use crate::core::layout::Language;
use crate::core::settings::Settings;
use crate::core::templates::TemplateEntry;
use crate::core::textops::EditSpan;

/// Размер значка трея (пиксели, квадрат).
pub const ICON_SIZE: u32 = 32;

/// Цвет ARGB (альфа-канал первым, как в Win32 `ARGB`/`COLORREF`-порядке
/// `CreateIcon` не зависит, здесь просто 4 байта BGRA→arbitrary).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Argb {
    pub a: u8,
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Argb {
    /// Непрозрачный цвет.
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { a: 255, r, g, b }
    }

    /// Полупрозрачный серый оверлей (α=140).
    pub const OVERLAY: Self = Self {
        a: 140,
        r: 128,
        g: 128,
        b: 128,
    };
}

/// Значок-флаг раскладки: пиксели 32x32, ARGB.
///
/// Флаг RU (триколор) для `ru`, US (полосы и синий кантон) для `en`;
/// неизвестная раскладка — серый квадрат с «?»; `enabled=false` — серая
/// полупрозрачная заливка поверх и красная диагональ (автопереключение
/// выключено). Рисуется примитивно (прямоугольники), как в P_Switcher.
pub fn flag_icon_argb(lang: Option<Language>, enabled: bool) -> Vec<u8> {
    let mut px = vec![0u8; (ICON_SIZE * ICON_SIZE) as usize * 4];
    let put = |px: &mut Vec<u8>, x: u32, y: u32, c: Argb| {
        if x >= ICON_SIZE || y >= ICON_SIZE {
            return;
        }
        let i = ((y * ICON_SIZE + x) * 4) as usize;
        px[i] = c.b;
        px[i + 1] = c.g;
        px[i + 2] = c.r;
        px[i + 3] = c.a;
    };
    // рамка и тело
    let body = ICON_SIZE - 6; // 26
    let (x0, y0) = (3u32, 3u32);
    let border = Argb::rgb(0x42, 0x42, 0x42);
    for x in x0..x0 + body + 2 {
        put(&mut px, x, y0 - 1, border);
        put(&mut px, x, y0 + body + 1, border);
    }
    for y in y0..y0 + body + 2 {
        put(&mut px, x0 - 1, y, border);
        put(&mut px, x0 + body + 1, y, border);
    }
    let white = Argb::rgb(0xFF, 0xFF, 0xFF);
    let gray = Argb::rgb(0x9E, 0x9E, 0x9E);
    match lang {
        Some(Language::Ru) => {
            // белое поле + синяя и красная полосы
            for y in y0..y0 + body {
                for x in x0..x0 + body {
                    put(&mut px, x, y, white);
                }
            }
            let third = body / 3; // 8
            let blue = Argb::rgb(0x00, 0x39, 0xA6);
            let red = Argb::rgb(0xD5, 0x2B, 0x1E);
            for y in y0 + third..y0 + 2 * third {
                for x in x0..x0 + body {
                    put(&mut px, x, y, blue);
                }
            }
            for y in y0 + 2 * third..y0 + body {
                for x in x0..x0 + body {
                    put(&mut px, x, y, red);
                }
            }
        }
        Some(Language::En) => {
            // красные полосы + синий кантон (грубо, как в P_Switcher)
            let us_red = Argb::rgb(0xB2, 0x22, 0x34);
            let us_blue = Argb::rgb(0x3C, 0x3B, 0x6E);
            for y in y0..y0 + body {
                for x in x0..x0 + body {
                    put(&mut px, x, y, white);
                }
            }
            let stripe = body / 7; // 3
            let mut y = y0;
            let mut band = 0;
            while y < y0 + body {
                if band % 2 == 0 {
                    for dy in 0..stripe {
                        for x in x0..x0 + body {
                            put(&mut px, x, y + dy, us_red);
                        }
                    }
                }
                y += stripe;
                band += 1;
            }
            let canton_w = body * 2 / 5; // 10
            let canton_h = body * 3 / 7; // 11
            for dy in 0..canton_h {
                for dx in 0..canton_w {
                    put(&mut px, x0 + dx, y0 + dy, us_blue);
                }
            }
        }
        None => {
            for y in y0..y0 + body {
                for x in x0..x0 + body {
                    put(&mut px, x, y, gray);
                }
            }
            // «?» — грубая фигура: белый квадрат-акцент (текст в пикселях
            // не читается на 26px, как и в P_Switcher остаётся символ-заглушка)
            for y in y0 + body / 3..y0 + 2 * body / 3 {
                for x in x0 + body / 3..x0 + 2 * body / 3 {
                    put(&mut px, x, y, white);
                }
            }
        }
    }
    if !enabled {
        // серый полупрозрачный оверлей + красная диагональ
        for y in y0..y0 + body {
            for x in x0..x0 + body {
                put(&mut px, x, y, Argb::OVERLAY);
            }
        }
        let slash = Argb::rgb(0xD3, 0x2F, 0x2F);
        for i in 0..body {
            put(&mut px, x0 + i, y0 + body - 1 - i, slash);
            put(&mut px, x0 + i + 1, y0 + body - 1 - i, slash);
        }
    }
    px
}

/// Подпись языка для меню/подсказки трея.
pub fn language_label(lang: Option<Language>) -> &'static str {
    match lang {
        Some(Language::En) => "английская (EN)",
        Some(Language::Ru) => "русская (RU)",
        None => "раскладка неизвестна",
    }
}

/// Заменить типографские спецсимволы на символы обычной (EN/RU) раскладки.
///
/// Стандартные шрифты контролов Win32 (Edit/Button/Static) рисуют «…», «→»,
/// «—», «⏎», ««»» не во всех шрифтах/кодировках (квадраты или мусор), а
/// консоль Windows (cp866) — тем более. Все строки, идущие на экран (окна,
/// меню трея, подсказки, вывод CLI), проходят через эту функцию: только
/// символы, набираемые обычной раскладкой.
pub fn plain_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '…' => out.push_str("..."),
            '→' => out.push_str("->"),
            '←' => out.push_str("<-"),
            '↔' => out.push_str("<->"),
            '—' | '–' => out.push('-'),
            '⏎' => out.push_str("\\n"),
            '«' | '»' | '„' | '“' | '”' => out.push('"'),
            '‘' | '’' => out.push('\''),
            '•' => out.push('*'),
            '×' => out.push('x'),
            '≠' => out.push_str("!="),
            '≥' => out.push_str(">="),
            '≤' => out.push_str("<="),
            other => out.push(other),
        }
    }
    out
}

/// Подсказка значка трея (несколько строк).
pub fn tray_tooltip(lang: Option<Language>, enabled: bool, profile: &str) -> String {
    let state = if enabled {
        "автопереключение включено"
    } else {
        "автопереключение выключено"
    };
    format!(
        "P_Switcher\n{}\n{state}\nAI: {profile}",
        language_label(lang)
    )
}

/// Пункт меню трея (плоский список; вложенность — `submenu`).
#[derive(Clone, Debug, PartialEq)]
pub struct MenuItem {
    /// Текст пункта.
    pub label: String,
    /// Действие при клике (имя из `runtime::fire_action` или `tray:<cmd>`).
    pub action: String,
    /// Пункт-галочка и её состояние.
    pub checked: Option<bool>,
    /// Пункт неактивен (серый).
    pub disabled: bool,
}

impl MenuItem {
    /// Обычный пункт.
    pub fn simple(label: impl Into<String>, action: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            action: action.into(),
            checked: None,
            disabled: false,
        }
    }

    /// Пункт-галочка.
    pub fn check(label: impl Into<String>, action: impl Into<String>, checked: bool) -> Self {
        Self {
            label: label.into(),
            action: action.into(),
            checked: Some(checked),
            disabled: false,
        }
    }

    /// Неактивный пункт (заглушка).
    pub fn disabled(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            action: String::new(),
            checked: None,
            disabled: true,
        }
    }
}

/// Состав меню трея по состоянию приложения.
///
/// Действия-имена совпадают с `runtime::fire_action` («convert_last_word» …)
/// плюс команды UI: `tray:settings`, `tray:clipboard`, `tray:connections`,
/// `tray:quit`, `tray:toggle_autoreplace`, `tray:profile:<имя>`,
/// `tray:exclude_word`, `tray:add_word`. Слова-исключения и шаблоны идут
/// отдельными пунктами.
pub fn tray_menu(settings: &Settings, last_word: Option<&str>) -> Vec<MenuItem> {
    let mut items = vec![
        MenuItem::check(
            "Автопереключение",
            "tray:toggle_autoreplace",
            settings.autoreplace_enabled,
        ),
        MenuItem::simple("Конвертация последнего слова", "convert_last_word"),
        MenuItem::simple("Конвертация выделенного", "convert_selection"),
        MenuItem::simple("Сменить раскладку", "switch_layout"),
        MenuItem::simple("Проверка опечаток (офлайн)", "check_typos"),
    ];
    if let Some(word) = last_word {
        if !word.is_empty() {
            items.push(MenuItem::simple(
                format!("Слово \"{word}\" - в исключения"),
                "tray:exclude_word",
            ));
        }
    }
    // AI-профили: активный с галочкой
    if !settings.ai.profiles.is_empty() {
        for profile in &settings.ai.profiles {
            items.push(MenuItem::check(
                format!("AI: {}", profile.name),
                format!("tray:profile:{}", profile.name),
                profile.name == settings.ai.active_profile,
            ));
        }
    }
    items.push(MenuItem::simple("Настройки...", "tray:settings"));
    items.push(MenuItem::simple(
        "Буфер обмена и шаблоны...",
        "tray:clipboard",
    ));
    items.push(MenuItem::simple("Выход", "tray:quit"));
    items
}

/// Строка списка истории буфера обмена для UI.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipboardRow {
    /// Идентификатор записи (для действий).
    pub id: u64,
    /// Предпросмотр (текст или «изображение WxH»).
    pub preview: String,
    /// Признак изображения.
    pub image: bool,
    /// Источник (exe) или «—».
    pub source: String,
    /// Закреплена.
    pub pinned: bool,
}

/// Строка списка шаблонов для UI.
#[derive(Clone, Debug, PartialEq)]
pub struct TemplateRow {
    pub name: String,
    /// Текст с подставленными значениями на текущий момент.
    pub rendered: String,
    /// Хоткей вставки, если назначен.
    pub hotkey: Option<String>,
}

/// Строка шаблона для списка (момент — снаружи).
pub fn template_row(entry: &TemplateEntry, rendered: String) -> TemplateRow {
    TemplateRow {
        name: entry.name.clone(),
        rendered,
        hotkey: entry.hotkey.clone(),
    }
}

/// Модель окна подтверждения правок: «исходный ↔ исправленный», галочки.
///
/// Ядро уже вернуло дифф ([`EditSpan`]); модель хранит флаги «принято» и
/// пересчитывает результат. Само окно (Win32) читает эту модель и пишет
/// галочки обратно.
#[derive(Clone, Debug, PartialEq)]
pub struct ConfirmationModel {
    /// Исходный текст.
    pub original: String,
    /// Правки с галочками.
    pub edits: Vec<EditSpan>,
    /// Предупреждение «слишком много правок».
    pub too_many_edits: bool,
}

impl ConfirmationModel {
    /// Модель на диффе; предупреждение — по числу правок.
    pub fn new(original: impl Into<String>, edits: Vec<EditSpan>, too_many_edits: bool) -> Self {
        Self {
            original: original.into(),
            edits,
            too_many_edits,
        }
    }

    /// Переключить галочку правки по индексу.
    pub fn toggle(&mut self, index: usize) {
        if let Some(edit) = self.edits.get_mut(index) {
            edit.accepted = !edit.accepted;
        }
    }

    /// Текст с применёнными (отмеченными) правками.
    pub fn applied_text(&self) -> String {
        crate::core::textops::apply_edits(&self.original, &self.edits)
    }

    /// Сколько правок отмечено.
    pub fn accepted_count(&self) -> usize {
        self.edits.iter().filter(|e| e.accepted).count()
    }

    /// Подписи правок для галочек: «„было“ → „стало“» / «— удалить» /
    /// «вставить „текст“»; длинные фрагменты обрезаются с многоточием.
    pub fn edit_labels(&self, max_len: usize) -> Vec<String> {
        self.edits.iter().map(|e| edit_label(e, max_len)).collect()
    }
}

/// Подпись одной правки (как в P_Switcher `_edit_label`); только символы
/// обычной раскладки (см. [`plain_text`]).
fn edit_label(edit: &EditSpan, max_len: usize) -> String {
    let preview = |text: &str| -> String {
        let text = text.replace('\n', "\\n");
        if text.chars().count() <= max_len {
            text
        } else {
            let cut: String = text.chars().take(max_len - 3).collect();
            format!("{cut}...")
        }
    };
    if !edit.original.is_empty() && !edit.replacement.is_empty() {
        format!(
            "\"{}\" -> \"{}\"",
            preview(&edit.original),
            preview(&edit.replacement)
        )
    } else if !edit.original.is_empty() {
        format!("\"{}\" - удалить", preview(&edit.original))
    } else {
        format!("вставить \"{}\"", preview(&edit.replacement))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::textops::compute_edits;

    #[test]
    fn flag_icon_pixels_nonempty() {
        let px = flag_icon_argb(Some(Language::Ru), true);
        assert_eq!(px.len(), (32 * 32 * 4) as usize);
        // есть непрозрачные пиксели
        assert!(px.iter().any(|&b| b != 0));
        // разные иконки — разные пиксели
        assert_ne!(px, flag_icon_argb(Some(Language::En), true));
        assert_ne!(px, flag_icon_argb(Some(Language::Ru), false));
        assert_ne!(px, flag_icon_argb(None, true));
    }

    #[test]
    fn tooltip_text() {
        let t = tray_tooltip(Some(Language::Ru), true, "Ollama");
        assert!(t.contains("русская (RU)"));
        assert!(t.contains("включено"));
        assert!(t.contains("Ollama"));
        let t2 = tray_tooltip(None, false, "-");
        assert!(t2.contains("раскладка неизвестна"));
        assert!(t2.contains("выключено"));
    }

    #[test]
    fn menu_contains_core_actions() {
        let settings = Settings::default();
        let menu = tray_menu(&settings, None);
        let actions: Vec<&str> = menu.iter().map(|i| i.action.as_str()).collect();
        assert!(actions.contains(&"tray:toggle_autoreplace"));
        assert!(actions.contains(&"convert_last_word"));
        assert!(actions.contains(&"tray:settings"));
        assert!(actions.contains(&"tray:quit"));
        // автопереключение — галочка в состоянии enabled
        let toggle = menu
            .iter()
            .find(|i| i.action == "tray:toggle_autoreplace")
            .unwrap();
        assert_eq!(toggle.checked, Some(true));
    }

    #[test]
    fn menu_with_last_word_and_profiles() {
        let mut settings = Settings::default();
        settings.ai.profiles = vec![
            crate::core::settings::AiProfileSettings {
                name: "Groq".into(),
                ..crate::core::settings::AiProfileSettings::default()
            },
            crate::core::settings::AiProfileSettings {
                name: "Ollama".into(),
                ..crate::core::settings::AiProfileSettings::default()
            },
        ];
        settings.ai.active_profile = "Ollama".into();
        let menu = tray_menu(&settings, Some("ghbdtn"));
        let labels: Vec<&str> = menu.iter().map(|i| i.label.as_str()).collect();
        assert!(labels.iter().any(|l| l.contains("\"ghbdtn\"")));
        // активный профиль с галочкой
        let ollama = menu.iter().find(|i| i.label == "AI: Ollama").unwrap();
        assert_eq!(ollama.checked, Some(true));
        let groq = menu.iter().find(|i| i.label == "AI: Groq").unwrap();
        assert_eq!(groq.checked, Some(false));
    }

    #[test]
    fn confirmation_model_toggle_and_apply() {
        let original = "превет мир привет";
        let corrected = "привет мир привет";
        let edits = compute_edits(original, corrected);
        let mut model = ConfirmationModel::new(original, edits, false);
        assert_eq!(model.accepted_count(), 1);
        assert_eq!(model.applied_text(), corrected);
        model.toggle(0); // снять галочку
        assert_eq!(model.accepted_count(), 0);
        assert_eq!(model.applied_text(), original);
    }

    #[test]
    fn confirmation_labels() {
        let mut edits = compute_edits("превет мир", "привет мир");
        let model = ConfirmationModel::new("превет мир", edits.clone(), false);
        let labels = model.edit_labels(64);
        assert_eq!(labels, vec!["\"превет\" -> \"привет\""]);
        // длинные фрагменты обрезаются
        let long = "x".repeat(100);
        edits = vec![crate::core::textops::EditSpan::new(
            0,
            100,
            long.as_str(),
            "коротко",
        )];
        let model = ConfirmationModel::new(long.clone(), edits, false);
        let label = &model.edit_labels(10)[0];
        assert!(label.contains("..."));
        assert!(label.starts_with("\"xxxxxxx...\""));
        // удаление и вставка
        let edits = vec![
            crate::core::textops::EditSpan::new(0, 3, "abc", ""),
            crate::core::textops::EditSpan::new(3, 3, "", "xyz"),
        ];
        let model = ConfirmationModel::new("abc", edits, false);
        let labels = model.edit_labels(64);
        assert_eq!(labels[0], "\"abc\" - удалить");
        assert_eq!(labels[1], "вставить \"xyz\"");
    }

    #[test]
    fn plain_text_replaces_specials() {
        assert_eq!(plain_text("«а» → «б»…"), "\"а\" -> \"б\"...");
        assert_eq!(plain_text("а — б — в"), "а - б - в");
        assert_eq!(plain_text("строка⏎вторая"), "строка\\nвторая");
        assert_eq!(
            plain_text("x ≥ 1, y ≤ 2, a ≠ b, 3 × 4"),
            "x >= 1, y <= 2, a != b, 3 x 4"
        );
        assert_eq!(plain_text("уже обычный текст"), "уже обычный текст");
    }

    #[test]
    fn ui_strings_only_normal_layout() {
        // всё, что видит пользователь, набирается обычной раскладкой:
        // ASCII + русские буквы + перевод строки
        let allowed =
            |c: char| c.is_ascii() || matches!(c, 'А'..='Я' | 'а'..='я' | 'Ё' | 'ё' | '\n');
        let settings = Settings::default();
        for item in tray_menu(&settings, Some("ghbdtn")) {
            assert!(
                item.label.chars().all(allowed),
                "спецсимвол в пункте меню: {:?}",
                item.label
            );
        }
        let tooltip = tray_tooltip(Some(Language::Ru), true, "Ollama");
        assert!(tooltip.chars().all(allowed));
        // подписи правок: с переносами строк, длинными фрагментами, вставкой
        let edits = vec![
            crate::core::textops::EditSpan::new(0, 3, "abc\nz", "xyz"),
            crate::core::textops::EditSpan::new(3, 3, "", "новая строка\n"),
        ];
        let model = ConfirmationModel::new("текст правок", edits, false);
        for label in model.edit_labels(10) {
            assert!(
                label.chars().all(allowed),
                "спецсимвол в подписи правки: {label:?}"
            );
        }
    }

    #[test]
    fn template_row_shape() {
        let t = TemplateEntry {
            name: "Подпись".into(),
            body: "{date}".into(),
            hotkey: Some("Ctrl+Alt+D".into()),
        };
        let row = template_row(&t, "31.12.2026".into());
        assert_eq!(row.name, "Подпись");
        assert_eq!(row.rendered, "31.12.2026");
        assert_eq!(row.hotkey.as_deref(), Some("Ctrl+Alt+D"));
    }
}
