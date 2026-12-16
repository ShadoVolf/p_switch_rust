//! Горячие клавиши: модель, разбор строк-спеков, матчинг событий, конфликты.
//!
//! Платформонезависимый слой: на вход — поток (kind, vk) от хука, на выход —
//! имя сработавшего действия. Правый Ctrl как одиночное нажатие обрабатывается
//! по отпусканию: срабатывает, только если во время удержания не было нажато
//! других клавиш и не были зажаты другие модификаторы.
//!
//! Спек хоткея: части через «+», модификаторы слева, клавиша справа.
//! Примеры: `Pause`, `Shift+Pause`, `Ctrl+Alt+Insert`, `RControl`.

use std::collections::{HashMap, HashSet};

// --- VK-коды, используемые в хоткеях (WinUser.h) ---
// Дублируются из win-слоя сознательно: как в исходном P_Switcher, модуль
// хоткеев не зависит от win-слоя (ядро платформонезависимо).
pub const VK_BACK: u16 = 0x08;
pub const VK_TAB: u16 = 0x09;
pub const VK_RETURN: u16 = 0x0D;
pub const VK_SHIFT: u16 = 0x10;
pub const VK_CONTROL: u16 = 0x11;
pub const VK_MENU: u16 = 0x12; // Alt
pub const VK_PAUSE: u16 = 0x13;
pub const VK_CAPITAL: u16 = 0x14;
pub const VK_ESCAPE: u16 = 0x1B;
pub const VK_SPACE: u16 = 0x20;
pub const VK_PRIOR: u16 = 0x21; // PageUp
pub const VK_NEXT: u16 = 0x22; // PageDown
pub const VK_END: u16 = 0x23;
pub const VK_HOME: u16 = 0x24;
pub const VK_LEFT: u16 = 0x25;
pub const VK_UP: u16 = 0x26;
pub const VK_RIGHT: u16 = 0x27;
pub const VK_DOWN: u16 = 0x28;
pub const VK_INSERT: u16 = 0x2D;
pub const VK_DELETE: u16 = 0x2E;
pub const VK_LWIN: u16 = 0x5B;
pub const VK_RWIN: u16 = 0x5C;
pub const VK_APPS: u16 = 0x5D;
pub const VK_NUMLOCK: u16 = 0x90;
pub const VK_SCROLL: u16 = 0x91;
pub const VK_LSHIFT: u16 = 0xA0;
pub const VK_RSHIFT: u16 = 0xA1;
pub const VK_LCONTROL: u16 = 0xA2;
pub const VK_RCONTROL: u16 = 0xA3;
pub const VK_LMENU: u16 = 0xA4;
pub const VK_RMENU: u16 = 0xA5;
pub const VK_OEM_2: u16 = 0xBF; // «/»
pub const VK_OEM_3: u16 = 0xC0; // «`» (тильда)
pub const VK_OEM_MINUS: u16 = 0xBD;
pub const VK_OEM_PLUS: u16 = 0xBB;

/// Тип события клавиши (down/up) — общий для хука и матчера хоткеев.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind {
    Down,
    Up,
}

/// Модификатор сочетания (левые и правые клавиши сливаются).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Modifier {
    Shift,
    Ctrl,
    Alt,
}

impl Modifier {
    /// Имя в спеках: `shift` / `ctrl` / `alt`.
    pub fn as_str(self) -> &'static str {
        match self {
            Modifier::Shift => "shift",
            Modifier::Ctrl => "ctrl",
            Modifier::Alt => "alt",
        }
    }

    /// Разобрать имя (псевдонимы: `control` → Ctrl).
    pub fn parse(s: &str) -> Option<Modifier> {
        match s.to_ascii_lowercase().as_str() {
            "shift" => Some(Modifier::Shift),
            "ctrl" | "control" => Some(Modifier::Ctrl),
            "alt" => Some(Modifier::Alt),
            _ => None,
        }
    }

    /// Красивое имя для `to_spec`.
    fn display(self) -> &'static str {
        match self {
            Modifier::Shift => "Shift",
            Modifier::Ctrl => "Ctrl",
            Modifier::Alt => "Alt",
        }
    }
}

/// VK → имя клавиши в спеках (регистронезависимо). Буквы `a`–`z`, цифры и
/// F1–F24 достраиваются программно.
pub fn key_names() -> &'static HashMap<String, u16> {
    static NAMES: std::sync::OnceLock<HashMap<String, u16>> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| {
        let mut m: HashMap<String, u16> = HashMap::new();
        let named: &[(&str, u16)] = &[
            ("backspace", VK_BACK),
            ("bs", VK_BACK),
            ("tab", VK_TAB),
            ("enter", VK_RETURN),
            ("return", VK_RETURN),
            ("pause", VK_PAUSE),
            ("capslock", VK_CAPITAL),
            ("esc", VK_ESCAPE),
            ("escape", VK_ESCAPE),
            ("space", VK_SPACE),
            ("pgup", VK_PRIOR),
            ("pageup", VK_PRIOR),
            ("pgdn", VK_NEXT),
            ("pagedown", VK_NEXT),
            ("end", VK_END),
            ("home", VK_HOME),
            ("left", VK_LEFT),
            ("up", VK_UP),
            ("right", VK_RIGHT),
            ("down", VK_DOWN),
            ("insert", VK_INSERT),
            ("ins", VK_INSERT),
            ("delete", VK_DELETE),
            ("lwin", VK_LWIN),
            ("rwin", VK_RWIN),
            ("apps", VK_APPS),
            ("numlock", VK_NUMLOCK),
            ("scrolllock", VK_SCROLL),
            ("lshift", VK_LSHIFT),
            ("rshift", VK_RSHIFT),
            ("lctrl", VK_LCONTROL),
            ("lcontrol", VK_LCONTROL),
            ("rctrl", VK_RCONTROL),
            ("rcontrol", VK_RCONTROL),
            ("lalt", VK_LMENU),
            ("ralt", VK_RMENU),
            ("shift", VK_SHIFT),
            ("ctrl", VK_CONTROL),
            ("alt", VK_MENU),
            ("control", VK_CONTROL),
            ("`", VK_OEM_3),
            ("~", VK_OEM_3),
            ("oem_3", VK_OEM_3),
            ("backquote", VK_OEM_3),
            ("-", VK_OEM_MINUS),
            ("=", VK_OEM_PLUS),
            ("/", VK_OEM_2),
        ];
        for (name, vk) in named {
            m.insert((*name).to_string(), *vk);
        }
        for i in 1..=24u16 {
            m.insert(format!("f{i}"), 0x6F + i);
        }
        // буквы: VK заглавных 0x41–0x5A (спек регистронезависим — «a» = VK 'A')
        for c in 'a'..='z' {
            m.insert(c.to_string(), c.to_ascii_uppercase() as u16);
        }
        for d in '0'..='9' {
            m.insert(d.to_string(), d as u16);
        }
        m
    })
}

/// VK → имя модификатора (левые и правые сливаются).
fn vk_to_modifier(vk: u16) -> Option<Modifier> {
    match vk {
        VK_SHIFT | VK_LSHIFT | VK_RSHIFT => Some(Modifier::Shift),
        VK_CONTROL | VK_LCONTROL | VK_RCONTROL => Some(Modifier::Ctrl),
        VK_MENU | VK_LMENU | VK_RMENU => Some(Modifier::Alt),
        _ => None,
    }
}

fn modifier_vks() -> &'static HashSet<u16> {
    static VKS: std::sync::OnceLock<HashSet<u16>> = std::sync::OnceLock::new();
    VKS.get_or_init(|| {
        [
            VK_SHIFT,
            VK_LSHIFT,
            VK_RSHIFT,
            VK_CONTROL,
            VK_LCONTROL,
            VK_RCONTROL,
            VK_MENU,
            VK_LMENU,
            VK_RMENU,
        ]
        .into_iter()
        .collect()
    })
}

/// VK → красивое имя для `to_spec`.
fn vk_display(vk: u16) -> String {
    let named: &[(u16, &str)] = &[
        (VK_BACK, "Backspace"),
        (VK_TAB, "Tab"),
        (VK_RETURN, "Enter"),
        (VK_PAUSE, "Pause"),
        (VK_CAPITAL, "CapsLock"),
        (VK_ESCAPE, "Esc"),
        (VK_SPACE, "Space"),
        (0x2E, "Delete"),
        (VK_INSERT, "Insert"),
        (VK_HOME, "Home"),
        (VK_END, "End"),
        (VK_PRIOR, "PageUp"),
        (VK_NEXT, "PageDown"),
        (VK_LEFT, "Left"),
        (VK_UP, "Up"),
        (VK_RIGHT, "Right"),
        (VK_DOWN, "Down"),
        (VK_LSHIFT, "LShift"),
        (VK_RSHIFT, "RShift"),
        (VK_LCONTROL, "LControl"),
        (VK_RCONTROL, "RControl"),
        (VK_LMENU, "LAlt"),
        (VK_RMENU, "RAlt"),
        (VK_LWIN, "LWin"),
        (VK_RWIN, "RWin"),
        (VK_APPS, "Apps"),
        (VK_OEM_3, "`"),
        (VK_OEM_MINUS, "-"),
        (VK_OEM_PLUS, "="),
        (VK_OEM_2, "/"),
    ];
    if let Some((_, name)) = named.iter().find(|&&(v, _)| v == vk) {
        return (*name).to_string();
    }
    if (0x70..=0x87).contains(&vk) {
        return format!("F{}", vk - 0x6F);
    }
    if (0x30..=0x39).contains(&vk) || (0x41..=0x5A).contains(&vk) {
        return char::from_u32(vk as u32)
            .map(String::from)
            .unwrap_or_default();
    }
    format!("VK_{vk:#x}")
}

/// Ошибка разбора или конфликта хоткея.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HotkeyError(pub String);

impl std::fmt::Display for HotkeyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for HotkeyError {}

/// Сочетание: клавиша + набор модификаторов.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hotkey {
    /// VK клавиши-триггера.
    pub vk: u16,
    /// Требуемые модификаторы.
    pub modifiers: Vec<Modifier>,
    /// Триггер — одиночное нажатие клавиши-модификатора (например, правого
    /// Ctrl): срабатывает при отпускании, если во время удержания не было
    /// других клавиш.
    pub solo_release: bool,
}

impl Hotkey {
    /// Разобрать спек вида `Ctrl+Alt+Insert` / `Pause` / `RControl`.
    pub fn parse(spec: &str) -> Result<Hotkey, HotkeyError> {
        let spec_trimmed = spec.trim();
        if spec_trimmed.is_empty() {
            return Err(HotkeyError("пустой спек хоткея".into()));
        }
        let parts: Vec<String> = spec_trimmed
            .split('+')
            .map(|p| p.trim().to_lowercase())
            .collect();
        if parts.iter().any(|p| p.is_empty()) {
            return Err(HotkeyError(format!("пустая часть в спеке: {spec:?}")));
        }
        let (mods, key) = parts.split_at(parts.len() - 1);
        let key = &key[0];
        let vk = *key_names()
            .get(key)
            .ok_or_else(|| HotkeyError(format!("неизвестная клавиша: {key:?} (спек {spec:?})")))?;
        let mut modifiers: Vec<Modifier> = Vec::new();
        for m in mods {
            let modifier = Modifier::parse(m).ok_or_else(|| {
                HotkeyError(format!("неизвестный модификатор: {m:?} (спек {spec:?})"))
            })?;
            if !modifiers.contains(&modifier) {
                modifiers.push(modifier);
            }
        }
        // клавиша-модификатор как триггер: только одиночное (solo) нажатие
        if modifier_vks().contains(&vk) {
            if !modifiers.is_empty() {
                return Err(HotkeyError(format!(
                    "клавиша-модификатор с модификаторами не имеет смысла: {spec:?}"
                )));
            }
            return Ok(Hotkey {
                vk,
                modifiers: Vec::new(),
                solo_release: true,
            });
        }
        Ok(Hotkey {
            vk,
            modifiers,
            solo_release: false,
        })
    }

    /// Собрать канонический спек (`Ctrl+Alt+Insert`).
    pub fn to_spec(&self) -> String {
        let mut parts: Vec<String> = self
            .modifiers
            .iter()
            .map(|m| m.display().to_string())
            .collect();
        parts.push(vk_display(self.vk));
        parts.join("+")
    }
}

/// Разобрать все спеки; пустые — пропускаются (действие выключено).
///
/// Ошибка при первом невалидном спеке.
pub fn parse_hotkeys<S: AsRef<str>>(
    specs: &[(String, Option<S>)],
) -> Result<HashMap<String, Hotkey>, HotkeyError> {
    let mut result = HashMap::new();
    for (action, spec) in specs {
        let Some(spec) = spec.as_ref() else {
            continue;
        };
        if spec.as_ref().trim().is_empty() {
            continue;
        }
        let hk = Hotkey::parse(spec.as_ref())?;
        result.insert(action.clone(), hk);
    }
    Ok(result)
}

/// Найти действия с одинаковым сочетанием: канонический спек → действия.
///
/// Конфликт: два действия срабатывают на одно и то же сочетание.
pub fn find_conflicts(hotkeys: &HashMap<String, Hotkey>) -> HashMap<String, Vec<String>> {
    let mut by_spec: HashMap<String, Vec<String>> = HashMap::new();
    for (action, hk) in hotkeys {
        by_spec
            .entry(hk.to_spec())
            .or_default()
            .push(action.clone());
    }
    by_spec
        .into_iter()
        .filter(|(_, actions)| actions.len() > 1)
        .collect()
}

/// Сопоставляет поток клавиатурных событий с настроенными хоткеями.
///
/// [`on_key`](HotkeyMatcher::on_key) возвращает имя сработавшего действия
/// или `None`. Внешние (injected) события должен отфильтровать вызывающий.
pub struct HotkeyMatcher {
    hotkeys: HashMap<String, Hotkey>,
    solo_hotkeys: HashMap<u16, String>,
    held: HashSet<u16>,
    solo_candidate: Option<u16>,
    solo_violated: bool,
}

impl HotkeyMatcher {
    /// Матчер на сочетаниях (конфликтующие перехватывает вызывающий код).
    pub fn new(hotkeys: HashMap<String, Hotkey>) -> Self {
        let solo_hotkeys = hotkeys
            .iter()
            .filter(|(_, hk)| hk.solo_release)
            .map(|(action, hk)| (hk.vk, action.clone()))
            .collect();
        Self {
            hotkeys,
            solo_hotkeys,
            held: HashSet::new(),
            solo_candidate: None,
            solo_violated: false,
        }
    }

    /// Текущие сочетания (для диагностики).
    pub fn hotkeys(&self) -> &HashMap<String, Hotkey> {
        &self.hotkeys
    }

    /// Заменить сочетания (применяются без перезапуска).
    ///
    /// Возвращает список конфликтующих спеков (см. [`find_conflicts`]);
    /// при конфликтах новые сочетания всё равно применяются — перехват
    /// конфликта делает вызывающий код (UI не даст сохранить).
    pub fn set_hotkeys(&mut self, hotkeys: HashMap<String, Hotkey>) -> Vec<String> {
        self.solo_hotkeys = hotkeys
            .iter()
            .filter(|(_, hk)| hk.solo_release)
            .map(|(action, hk)| (hk.vk, action.clone()))
            .collect();
        let conflicts: HashSet<String> = find_conflicts(&hotkeys).into_keys().collect();
        self.hotkeys = hotkeys;
        conflicts.into_iter().collect()
    }

    fn held_modifiers(&self) -> HashSet<Modifier> {
        self.held
            .iter()
            .filter_map(|vk| vk_to_modifier(*vk))
            .collect()
    }

    /// Обработать событие клавиатуры; вернуть действие при совпадении.
    pub fn on_key(&mut self, kind: EventKind, vk: u16) -> Option<String> {
        if modifier_vks().contains(&vk) {
            self.on_modifier(kind, vk)
        } else {
            self.on_regular(kind, vk)
        }
    }

    fn on_regular(&mut self, kind: EventKind, vk: u16) -> Option<String> {
        if kind == EventKind::Up {
            self.held.remove(&vk);
            return None;
        }
        if self.solo_candidate.is_some() {
            // во время удержания одиночного модификатора нажали другую клавишу
            self.solo_violated = true;
        }
        self.held.insert(vk);
        let held = self.held_modifiers();
        for (action, hk) in &self.hotkeys {
            if hk.solo_release || hk.vk != vk {
                continue;
            }
            let required: HashSet<Modifier> = hk.modifiers.iter().copied().collect();
            if required == held {
                return Some(action.clone());
            }
        }
        None
    }

    fn on_modifier(&mut self, kind: EventKind, vk: u16) -> Option<String> {
        if kind == EventKind::Down {
            if self.solo_candidate.is_some_and(|c| c != vk) {
                // второй модификатор во время удержания одиночного
                self.solo_violated = true;
            }
            self.held.insert(vk);
            if self.solo_hotkeys.contains_key(&vk) && self.solo_candidate.is_none() {
                let other_mods: HashSet<Modifier> = self
                    .held_modifiers()
                    .into_iter()
                    .filter(|m| Some(*m) != vk_to_modifier(vk))
                    .collect();
                if other_mods.is_empty() {
                    self.solo_candidate = Some(vk);
                    self.solo_violated = false;
                }
            }
            return None;
        }
        // keyup
        self.held.remove(&vk);
        if self.solo_candidate == Some(vk) {
            self.solo_candidate = None;
            let violated = self.solo_violated;
            self.solo_violated = false;
            if !violated {
                // другие модификаторы всё ещё зажаты?
                let remaining: HashSet<Modifier> = self
                    .held_modifiers()
                    .into_iter()
                    .filter(|m| Some(*m) != vk_to_modifier(vk))
                    .collect();
                if remaining.is_empty() {
                    return self.solo_hotkeys.get(&vk).cloned();
                }
            }
        }
        None
    }
}

/// Повторное Shift+Pause возвращает предыдущую конвертацию выделения.
///
/// Хранит пару (исходный, конвертированный) последней операции; если новый
/// текст совпадает с последним результатом — вернуть исходный.
#[derive(Default)]
pub struct SelectionToggler {
    last: Option<(String, String)>,
}

impl SelectionToggler {
    pub fn new() -> Self {
        Self::default()
    }

    /// Забыть последнюю конвертацию (например, выделения больше нет).
    pub fn reset(&mut self) {
        self.last = None;
    }

    /// Вернуть следующее состояние для `text` (обычно — конвертация).
    pub fn convert(&mut self, text: &str, converted: &str) -> String {
        if let Some((original, last_converted)) = &self.last {
            if text == last_converted.as_str() {
                let original = original.clone();
                self.last = None;
                return original;
            }
        }
        self.last = Some((text.to_string(), converted.to_string()));
        converted.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(spec: &str) -> Hotkey {
        Hotkey::parse(spec).unwrap()
    }

    fn key(name: &str) -> u16 {
        *key_names().get(name).unwrap()
    }

    fn default_hotkeys() -> HashMap<String, Hotkey> {
        parse_hotkeys(&[
            ("convert_last_word".into(), Some("Pause")),
            ("convert_selection".into(), Some("Shift+Pause")),
            ("switch_layout".into(), Some("RControl")),
            ("toggle_autoreplace".into(), Some("Ctrl+Alt+Insert")),
        ])
        .unwrap()
    }

    #[test]
    fn parse_plain_key() {
        assert_eq!(
            parse("Pause"),
            Hotkey {
                vk: key("pause"),
                modifiers: vec![],
                solo_release: false
            }
        );
    }

    #[test]
    fn parse_case_insensitive() {
        assert_eq!(parse("pause"), parse("PAUSE"));
    }

    #[test]
    fn parse_with_modifiers() {
        let hk = parse("Ctrl+Alt+Insert");
        assert_eq!(hk.vk, key("insert"));
        assert_eq!(hk.modifiers, vec![Modifier::Ctrl, Modifier::Alt]);
        assert!(!hk.solo_release);
    }

    #[test]
    fn parse_shift_pause() {
        let hk = parse("Shift+Pause");
        assert_eq!(hk.vk, key("pause"));
        assert_eq!(hk.modifiers, vec![Modifier::Shift]);
    }

    #[test]
    fn parse_rcontrol_solo() {
        let hk = parse("RControl");
        assert_eq!(hk.vk, key("rcontrol"));
        assert!(hk.solo_release);
        assert!(hk.modifiers.is_empty());
    }

    #[test]
    fn parse_invalid() {
        for spec in ["", "   ", "Pause++", "Unknown", "Ctrl+Wrong", "Pause+Ctrl"] {
            assert!(
                Hotkey::parse(spec).is_err(),
                "спек {spec:?} должен быть невалиден"
            );
        }
    }

    #[test]
    fn to_spec_roundtrip() {
        for spec in ["Pause", "Shift+Pause", "Ctrl+Alt+Insert", "RControl"] {
            assert_eq!(parse(spec).to_spec(), spec);
        }
    }

    #[test]
    fn parse_hotkeys_skips_none_and_empty() {
        let result = parse_hotkeys(&[
            ("a".into(), Some("Pause")),
            ("b".into(), None),
            ("c".into(), Some("   ")),
        ])
        .unwrap();
        assert!(result.contains_key("a"));
        assert!(!result.contains_key("b"));
        assert!(!result.contains_key("c"));
    }

    #[test]
    fn no_conflicts() {
        let hotkeys = parse_hotkeys(&[
            ("a".into(), Some("Pause")),
            ("b".into(), Some("Shift+Pause")),
            ("c".into(), Some("Insert")),
        ])
        .unwrap();
        assert!(find_conflicts(&hotkeys).is_empty());
    }

    #[test]
    fn conflict_detected() {
        let hotkeys = parse_hotkeys(&[
            ("first".into(), Some("Pause")),
            ("second".into(), Some("Pause")),
        ])
        .unwrap();
        let conflicts = find_conflicts(&hotkeys);
        assert!(conflicts.contains_key("Pause"));
        let mut actions = conflicts["Pause"].clone();
        actions.sort();
        assert_eq!(actions, vec!["first".to_string(), "second".to_string()]);
    }

    #[test]
    fn spec_variants_conflict() {
        let hotkeys = parse_hotkeys(&[
            ("a".into(), Some("Ctrl+Alt+Insert")),
            ("b".into(), Some("ctrl + alt + insert")),
        ])
        .unwrap();
        assert!(!find_conflicts(&hotkeys).is_empty());
    }

    #[test]
    fn matcher_pause_fires() {
        let mut m = HotkeyMatcher::new(default_hotkeys());
        assert_eq!(
            m.on_key(EventKind::Down, key("pause")),
            Some("convert_last_word".to_string())
        );
    }

    #[test]
    fn matcher_shift_pause_fires() {
        let mut m = HotkeyMatcher::new(default_hotkeys());
        assert_eq!(m.on_key(EventKind::Down, key("shift")), None);
        assert_eq!(
            m.on_key(EventKind::Down, key("pause")),
            Some("convert_selection".to_string())
        );
    }

    #[test]
    fn matcher_ctrl_alt_insert() {
        let mut m = HotkeyMatcher::new(default_hotkeys());
        assert_eq!(m.on_key(EventKind::Down, key("lctrl")), None);
        assert_eq!(m.on_key(EventKind::Down, key("lalt")), None);
        assert_eq!(
            m.on_key(EventKind::Down, key("insert")),
            Some("toggle_autoreplace".to_string())
        );
    }

    #[test]
    fn matcher_ctrl_insert_not_fires() {
        let mut m = HotkeyMatcher::new(default_hotkeys());
        assert_eq!(m.on_key(EventKind::Down, key("lctrl")), None);
        assert_eq!(m.on_key(EventKind::Down, key("insert")), None); // нет alt
    }

    #[test]
    fn matcher_rcontrol_solo_on_release() {
        let mut m = HotkeyMatcher::new(default_hotkeys());
        assert_eq!(m.on_key(EventKind::Down, key("rcontrol")), None);
        assert_eq!(
            m.on_key(EventKind::Up, key("rcontrol")),
            Some("switch_layout".to_string())
        );
    }

    #[test]
    fn matcher_rcontrol_with_arrow_not_fires() {
        // Правый Ctrl + стрелка (навигация по словам) — не переключение
        let mut m = HotkeyMatcher::new(default_hotkeys());
        assert_eq!(m.on_key(EventKind::Down, key("rcontrol")), None);
        assert_eq!(m.on_key(EventKind::Down, key("left")), None);
        assert_eq!(m.on_key(EventKind::Up, key("rcontrol")), None);
    }

    #[test]
    fn matcher_rcontrol_with_other_modifier_not_fires() {
        let mut m = HotkeyMatcher::new(default_hotkeys());
        assert_eq!(m.on_key(EventKind::Down, key("rcontrol")), None);
        assert_eq!(m.on_key(EventKind::Down, key("shift")), None);
        assert_eq!(m.on_key(EventKind::Up, key("rcontrol")), None);
        assert_eq!(m.on_key(EventKind::Up, key("shift")), None);
    }

    #[test]
    fn matcher_keyup_regular_not_fires() {
        let mut m = HotkeyMatcher::new(default_hotkeys());
        assert_eq!(m.on_key(EventKind::Up, key("pause")), None);
    }

    #[test]
    fn matcher_repeated_press() {
        let mut m = HotkeyMatcher::new(default_hotkeys());
        assert_eq!(
            m.on_key(EventKind::Down, key("pause")),
            Some("convert_last_word".to_string())
        );
        assert_eq!(m.on_key(EventKind::Up, key("pause")), None);
        assert_eq!(
            m.on_key(EventKind::Down, key("pause")),
            Some("convert_last_word".to_string())
        );
    }

    #[test]
    fn matcher_set_hotkeys_without_restart() {
        let mut m = HotkeyMatcher::new(default_hotkeys());
        let new = parse_hotkeys(&[("convert_last_word".into(), Some("F9"))]).unwrap();
        assert!(m.set_hotkeys(new).is_empty());
        assert_eq!(m.on_key(EventKind::Down, key("pause")), None);
        assert_eq!(
            m.on_key(EventKind::Down, key("f9")),
            Some("convert_last_word".to_string())
        );
    }

    #[test]
    fn matcher_set_hotkeys_reports_conflicts() {
        let mut m = HotkeyMatcher::new(default_hotkeys());
        let new =
            parse_hotkeys(&[("a".into(), Some("Pause")), ("b".into(), Some("Pause"))]).unwrap();
        let conflicts = m.set_hotkeys(new);
        assert!(conflicts.iter().any(|c| c.contains("Pause")));
    }

    #[test]
    fn toggler_first_press_converts() {
        let mut t = SelectionToggler::new();
        assert_eq!(t.convert("ghbdtn", "привет"), "привет");
    }

    #[test]
    fn toggler_second_press_restores() {
        let mut t = SelectionToggler::new();
        t.convert("ghbdtn", "привет");
        assert_eq!(t.convert("привет", "ghbdtn"), "ghbdtn");
    }

    #[test]
    fn toggler_third_press_converts_again() {
        let mut t = SelectionToggler::new();
        t.convert("ghbdtn", "привет");
        t.convert("привет", "ghbdtn");
        assert_eq!(t.convert("ghbdtn", "привет"), "привет");
    }

    #[test]
    fn toggler_other_text_starts_new_cycle() {
        let mut t = SelectionToggler::new();
        t.convert("ghbdtn", "привет");
        assert_eq!(t.convert("руддщ", "hello"), "hello");
    }

    #[test]
    fn toggler_reset() {
        let mut t = SelectionToggler::new();
        t.convert("ghbdtn", "привет");
        t.reset();
        assert_eq!(t.convert("ghbdtn", "привет"), "привет");
    }
}
