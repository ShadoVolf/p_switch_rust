//! Настройки приложения: горячие клавиши, автозамена, исключения,
//! онлайн-проверка, AI-профили; персистентность в JSON.
//!
//! Настройки применяются без перезапуска: Runtime хранит актуальный объект
//! и пересобирает ядро при [`apply_settings`](crate::runtime). Формат файла
//! повторяет Python-оригинал: неизвестные ключи игнорируются, повреждённый
//! файл — дефолтные настройки.

use crate::core::exclusions::DEFAULT_EXCLUDED_APPS;
use crate::core::hotkeys::Hotkey;
use crate::core::json::{Json, js};
use std::path::{Path, PathBuf};

/// Спеки хоткеев по действиям; `None` — действие выключено.
#[derive(Clone, Debug, PartialEq)]
pub struct HotkeySettings {
    pub convert_last_word: Option<String>,
    pub convert_selection: Option<String>,
    pub switch_layout: Option<String>,
    pub toggle_autoreplace: Option<String>,
    /// онлайн-проверка орфографии (этап 4)
    pub check_spelling: Option<String>,
    /// AI-коррекция (этап 4)
    pub ai_correct: Option<String>,
    /// офлайн-проверка опечаток (результат в окне подтверждения)
    pub check_typos: Option<String>,
}

impl Default for HotkeySettings {
    fn default() -> Self {
        Self {
            convert_last_word: Some("Pause".into()),
            convert_selection: Some("Shift+Pause".into()),
            switch_layout: Some("RControl".into()),
            toggle_autoreplace: Some("Ctrl+Alt+Insert".into()),
            check_spelling: Some("Ctrl+Alt+L".into()),
            ai_correct: Some("Ctrl+Shift+F".into()),
            check_typos: None,
        }
    }
}

impl HotkeySettings {
    /// Спеки «действие → спек» (порядок стабилен для to_dict).
    pub fn specs(&self) -> Vec<(&'static str, Option<&str>)> {
        vec![
            ("convert_last_word", self.convert_last_word.as_deref()),
            ("convert_selection", self.convert_selection.as_deref()),
            ("switch_layout", self.switch_layout.as_deref()),
            ("toggle_autoreplace", self.toggle_autoreplace.as_deref()),
            ("check_spelling", self.check_spelling.as_deref()),
            ("ai_correct", self.ai_correct.as_deref()),
            ("check_typos", self.check_typos.as_deref()),
        ]
    }

    /// Разобрать спеки в Hotkey; невалидные заменяются дефолтом с логом.
    pub fn parse(&self) -> Vec<(String, Hotkey)> {
        let defaults = HotkeySettings::default();
        let default_of = |action: &str| match action {
            "convert_last_word" => defaults.convert_last_word.as_deref(),
            "convert_selection" => defaults.convert_selection.as_deref(),
            "switch_layout" => defaults.switch_layout.as_deref(),
            "toggle_autoreplace" => defaults.toggle_autoreplace.as_deref(),
            "check_spelling" => defaults.check_spelling.as_deref(),
            "ai_correct" => defaults.ai_correct.as_deref(),
            "check_typos" => defaults.check_typos.as_deref(),
            _ => None,
        };
        let mut result = Vec::new();
        for (action, spec) in self.specs() {
            let Some(spec) = spec else { continue };
            let parsed = match Hotkey::parse(spec) {
                Ok(hk) => Some(hk),
                Err(err) => {
                    eprintln!(
                        "pswitcher: невалидный хоткей {spec:?} для {action} ({err}); \
                         использую дефолт"
                    );
                    default_of(action).and_then(|s| Hotkey::parse(s).ok())
                }
            };
            if let Some(hk) = parsed {
                result.push((action.to_string(), hk));
            }
        }
        result
    }

    fn to_json(&self) -> Json {
        Json::Object(
            self.specs()
                .into_iter()
                .map(|(k, v)| {
                    let value = match v {
                        Some(s) => js(s),
                        None => Json::Null,
                    };
                    (k.to_string(), value)
                })
                .collect(),
        )
    }

    fn from_json(value: Option<&Json>) -> Self {
        let mut settings = Self::default();
        let Some(Json::Object(pairs)) = value else {
            return settings;
        };
        for (key, value) in pairs {
            let spec = match value {
                Json::String(s) => Some(s.clone()),
                Json::Null => None,
                _ => None,
            };
            match key.as_str() {
                "convert_last_word" => settings.convert_last_word = spec,
                "convert_selection" => settings.convert_selection = spec,
                "switch_layout" => settings.switch_layout = spec,
                "toggle_autoreplace" => settings.toggle_autoreplace = spec,
                "check_spelling" => settings.check_spelling = spec,
                "ai_correct" => settings.ai_correct = spec,
                "check_typos" => settings.check_typos = spec,
                _ => {}
            }
        }
        settings
    }
}

/// Настройки онлайн-проверки орфографии (этап 4).
#[derive(Clone, Debug, PartialEq)]
pub struct SpellcheckSettings {
    /// Сервис: `yandex` | `languagetool`.
    pub service: String,
    /// Базовый URL LanguageTool (свой сервер).
    pub languagetool_url: String,
    /// Отключать стилистические правила LanguageTool.
    pub languagetool_disable_style: bool,
    /// Язык: `auto` — по буквам, иначе `ru`/`en`.
    pub language: String,
}

impl Default for SpellcheckSettings {
    fn default() -> Self {
        Self {
            service: "yandex".into(),
            languagetool_url: "https://api.languagetool.org".into(),
            languagetool_disable_style: true,
            language: "auto".into(),
        }
    }
}

impl SpellcheckSettings {
    fn to_json(&self) -> Json {
        Json::Object(vec![
            ("service".into(), js(&self.service)),
            ("languagetool_url".into(), js(&self.languagetool_url)),
            (
                "languagetool_disable_style".into(),
                Json::Bool(self.languagetool_disable_style),
            ),
            ("language".into(), js(&self.language)),
        ])
    }

    fn from_json(value: Option<&Json>) -> Self {
        let mut settings = Self::default();
        let Some(Json::Object(pairs)) = value else {
            return settings;
        };
        for (key, value) in pairs {
            match (key.as_str(), value) {
                ("service", Json::String(s)) if s == "yandex" || s == "languagetool" => {
                    settings.service = s.clone();
                }
                ("languagetool_url", Json::String(s)) => {
                    settings.languagetool_url = s.clone();
                }
                ("languagetool_disable_style", Json::Bool(b)) => {
                    settings.languagetool_disable_style = *b;
                }
                ("language", Json::String(s)) if s == "auto" || s == "ru" || s == "en" => {
                    settings.language = s.clone();
                }
                _ => {}
            }
        }
        settings
    }
}

/// Подключение к OpenAI-совместимому серверу (Ollama/OpenRouter/Groq/свой).
#[derive(Clone, Debug, PartialEq)]
pub struct AiProfileSettings {
    /// Имя профиля (для быстрого переключения из трея/хоткеем).
    pub name: String,
    /// Провайдер: `ollama` | `openrouter` | `groq` | `custom`.
    pub provider: String,
    /// Базовый URL (пусто — из пресета провайдера).
    pub base_url: String,
    /// Модель по умолчанию (пусто — из пресета).
    pub model: String,
    /// Ключ API: base64(DPAPI-blob); открытый текст не хранится.
    pub api_key_encrypted: Option<String>,
    /// Запасные модели (параллельно, первый нормальный ответ).
    pub fallback_models: Vec<String>,
    /// Таймаут запроса, секунды.
    pub timeout_s: f64,
    /// Прокси HTTP/SOCKS5.
    pub proxy: Option<String>,
}

impl Default for AiProfileSettings {
    fn default() -> Self {
        Self {
            name: "Ollama".into(),
            provider: "ollama".into(),
            base_url: String::new(),
            model: String::new(),
            api_key_encrypted: None,
            fallback_models: Vec::new(),
            timeout_s: 30.0,
            proxy: None,
        }
    }
}

impl AiProfileSettings {
    fn to_json(&self) -> Json {
        Json::Object(vec![
            ("name".into(), js(&self.name)),
            ("provider".into(), js(&self.provider)),
            ("base_url".into(), js(&self.base_url)),
            ("model".into(), js(&self.model)),
            (
                "api_key_encrypted".into(),
                match &self.api_key_encrypted {
                    Some(s) => js(s),
                    None => Json::Null,
                },
            ),
            (
                "fallback_models".into(),
                Json::Array(self.fallback_models.iter().map(js).collect()),
            ),
            ("timeout_s".into(), Json::Number(self.timeout_s)),
            (
                "proxy".into(),
                match &self.proxy {
                    Some(p) => js(p),
                    None => Json::Null,
                },
            ),
        ])
    }

    fn from_json(value: Option<&Json>) -> Self {
        let mut profile = Self::default();
        let Some(Json::Object(pairs)) = value else {
            return profile;
        };
        for (key, value) in pairs {
            match (key.as_str(), value) {
                ("name", Json::String(s)) => profile.name = s.clone(),
                ("provider", Json::String(s)) => profile.provider = s.clone(),
                ("base_url", Json::String(s)) => profile.base_url = s.clone(),
                ("model", Json::String(s)) => profile.model = s.clone(),
                ("api_key_encrypted", Json::String(s)) => {
                    profile.api_key_encrypted = Some(s.clone());
                }
                ("api_key_encrypted", Json::Null) => profile.api_key_encrypted = None,
                ("fallback_models", Json::Array(items)) => {
                    profile.fallback_models = items
                        .iter()
                        .filter_map(|i| i.as_str().map(String::from))
                        .collect();
                }
                ("timeout_s", Json::Number(n)) if *n > 0.0 => profile.timeout_s = *n,
                ("proxy", Json::String(s)) => profile.proxy = Some(s.clone()),
                _ => {}
            }
        }
        profile
    }
}

/// Настройки AI-коррекции (этап 4).
#[derive(Clone, Debug, PartialEq)]
pub struct AiSettings {
    pub profiles: Vec<AiProfileSettings>,
    /// Активный профиль (быстрое переключение).
    pub active_profile: String,
    /// Предупреждение при числе правок ≥ порога.
    pub max_edits_warning: usize,
}

impl Default for AiSettings {
    fn default() -> Self {
        Self {
            profiles: vec![AiProfileSettings::default()],
            active_profile: "Ollama".into(),
            max_edits_warning: 10,
        }
    }
}

impl AiSettings {
    /// Активный профиль (по имени, иначе первый).
    pub fn active(&self) -> Option<&AiProfileSettings> {
        self.profiles
            .iter()
            .find(|p| p.name == self.active_profile)
            .or_else(|| self.profiles.first())
    }

    fn to_json(&self) -> Json {
        Json::Object(vec![
            (
                "profiles".into(),
                Json::Array(self.profiles.iter().map(|p| p.to_json()).collect()),
            ),
            ("active_profile".into(), js(&self.active_profile)),
            (
                "max_edits_warning".into(),
                Json::Number(self.max_edits_warning as f64),
            ),
        ])
    }

    fn from_json(value: Option<&Json>) -> Self {
        let mut settings = Self::default();
        let Some(Json::Object(pairs)) = value else {
            return settings;
        };
        for (key, value) in pairs {
            match (key.as_str(), value) {
                ("active_profile", Json::String(s)) => settings.active_profile = s.clone(),
                ("max_edits_warning", Json::Number(n)) if *n >= 0.0 && n.fract() == 0.0 => {
                    settings.max_edits_warning = *n as usize;
                }
                ("profiles", Json::Array(items)) => {
                    let profiles: Vec<AiProfileSettings> = items
                        .iter()
                        .map(|item| AiProfileSettings::from_json(Some(item)))
                        .collect();
                    if !profiles.is_empty() {
                        settings.profiles = profiles;
                    }
                }
                _ => {}
            }
        }
        settings
    }
}

/// Настройки P_Switcher (разделы добавляются по этапам плана).
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub autoreplace_enabled: bool,
    pub min_word_len: usize,
    pub hotkeys: HotkeySettings,
    /// Приложения-исключения (имена exe, lower, без .exe).
    pub excluded_apps: Vec<String>,
    /// Слова-исключения: детектор их не переключает.
    pub excluded_words: Vec<String>,
    pub spellcheck: SpellcheckSettings,
    pub ai: AiSettings,
    /// Каталог с пользовательскими частотными словарями (en.txt / ru.txt).
    pub dict_dir: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            autoreplace_enabled: true,
            min_word_len: 2,
            hotkeys: HotkeySettings::default(),
            excluded_apps: DEFAULT_EXCLUDED_APPS
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            excluded_words: Vec::new(),
            spellcheck: SpellcheckSettings::default(),
            ai: AiSettings::default(),
            dict_dir: String::new(),
        }
    }
}

impl Settings {
    /// Сериализовать в JSON.
    pub fn to_json(&self) -> Json {
        Json::Object(vec![
            (
                "autoreplace_enabled".into(),
                Json::Bool(self.autoreplace_enabled),
            ),
            (
                "min_word_len".into(),
                Json::Number(self.min_word_len as f64),
            ),
            ("hotkeys".into(), self.hotkeys.to_json()),
            (
                "excluded_apps".into(),
                Json::Array(self.excluded_apps.iter().map(js).collect()),
            ),
            (
                "excluded_words".into(),
                Json::Array(self.excluded_words.iter().map(js).collect()),
            ),
            ("spellcheck".into(), self.spellcheck.to_json()),
            ("ai".into(), self.ai.to_json()),
            ("dict_dir".into(), js(&self.dict_dir)),
        ])
    }

    /// Собрать настройки из JSON; неизвестные ключи игнорируются.
    pub fn from_json(value: &Json) -> Settings {
        let mut settings = Settings::default();
        let Json::Object(pairs) = value else {
            return settings;
        };
        for (key, value) in pairs {
            match (key.as_str(), value) {
                ("autoreplace_enabled", Json::Bool(b)) => settings.autoreplace_enabled = *b,
                ("min_word_len", Json::Number(n)) if *n >= 0.0 && n.fract() == 0.0 => {
                    settings.min_word_len = *n as usize;
                }
                ("hotkeys", _) => settings.hotkeys = HotkeySettings::from_json(Some(value)),
                ("spellcheck", _) => {
                    settings.spellcheck = SpellcheckSettings::from_json(Some(value))
                }
                ("ai", _) => settings.ai = AiSettings::from_json(Some(value)),
                ("dict_dir", Json::String(s)) => settings.dict_dir = s.clone(),
                ("excluded_apps", Json::Array(items)) => {
                    settings.excluded_apps = items
                        .iter()
                        .filter_map(|i| i.as_str().map(String::from))
                        .collect();
                }
                ("excluded_words", Json::Array(items)) => {
                    settings.excluded_words = items
                        .iter()
                        .filter_map(|i| i.as_str().map(String::from))
                        .collect();
                }
                _ => {}
            }
        }
        settings
    }

    /// Сохранить настройки в JSON-файл.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, self.to_json().to_json_string_pretty())
    }

    /// Загрузить настройки; при отсутствии/повреждении — дефолтные.
    pub fn load(path: &Path) -> Settings {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Settings::default();
        };
        match Json::parse(&text) {
            Ok(json) => Settings::from_json(&json),
            Err(_) => {
                eprintln!(
                    "pswitcher: настройки {} повреждены, использую дефолтные",
                    path.display()
                );
                Settings::default()
            }
        }
    }
}

/// Путь к настройкам по умолчанию: `%APPDATA%\P_Switcher\settings.json`
/// (Windows) или `~/.config/p_switch_rust/settings.json` (другие ОС).
pub fn default_settings_path() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        return PathBuf::from(appdata)
            .join("P_Switcher")
            .join("settings.json");
    }
    let base = std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."));
    base.join(".config")
        .join("p_switch_rust")
        .join("settings.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_hotkeys() {
        let hk = HotkeySettings::default();
        assert_eq!(hk.convert_last_word.as_deref(), Some("Pause"));
        assert_eq!(hk.convert_selection.as_deref(), Some("Shift+Pause"));
        assert_eq!(hk.switch_layout.as_deref(), Some("RControl"));
        assert_eq!(hk.toggle_autoreplace.as_deref(), Some("Ctrl+Alt+Insert"));
        assert_eq!(hk.check_spelling.as_deref(), Some("Ctrl+Alt+L"));
        assert_eq!(hk.ai_correct.as_deref(), Some("Ctrl+Shift+F"));
        assert!(hk.check_typos.is_none());
    }

    #[test]
    fn parse_invalid_falls_back_to_default() {
        let hk = HotkeySettings {
            convert_last_word: Some("Nonsense+".into()),
            ..HotkeySettings::default()
        };
        let parsed = hk.parse();
        // невалидный спек заменён дефолтным Pause
        assert!(
            parsed
                .iter()
                .any(|(a, h)| a == "convert_last_word" && h.to_spec() == "Pause")
        );
    }

    #[test]
    fn roundtrip() {
        let s = Settings {
            autoreplace_enabled: false,
            min_word_len: 3,
            excluded_words: vec!["GhbdtN".into()],
            hotkeys: HotkeySettings {
                check_typos: Some("Ctrl+Alt+T".into()),
                ..HotkeySettings::default()
            },
            spellcheck: SpellcheckSettings {
                service: "languagetool".into(),
                languagetool_url: "http://my-lt.local".into(),
                language: "ru".into(),
                ..SpellcheckSettings::default()
            },
            ai: AiSettings {
                profiles: vec![AiProfileSettings {
                    model: "qwen".into(),
                    ..AiProfileSettings::default()
                }],
                active_profile: "Ollama".into(),
                ..AiSettings::default()
            },
            dict_dir: "/tmp/dicts".into(),
            ..Settings::default()
        };

        let json = s.to_json();
        let restored = Settings::from_json(&json);
        assert_eq!(restored, s);
    }

    #[test]
    fn unknown_keys_and_bad_types_ignored() {
        let json = crate::core::json::Json::parse(
            r#"{"autoreplace_enabled": "не-bool", "min_word_len": -1,
                "unknown": 1, "spellcheck": {"service": 123, "extra": "x"}}"#,
        )
        .unwrap();
        let s = Settings::from_json(&json);
        assert!(s.autoreplace_enabled); // дефолт
        assert_eq!(s.min_word_len, 2); // дефолт
        assert_eq!(s.spellcheck.service, "yandex"); // неверный тип — дефолт
    }

    #[test]
    fn ai_active_profile_fallback_to_first() {
        let mut s = Settings::default();
        s.ai.profiles = vec![
            AiProfileSettings {
                name: "Groq".into(),
                ..AiProfileSettings::default()
            },
            AiProfileSettings {
                name: "Ollama".into(),
                ..AiProfileSettings::default()
            },
        ];
        s.ai.active_profile = "Нет такого".into();
        assert_eq!(s.ai.active().map(|p| p.name.as_str()), Some("Groq"));
        s.ai.active_profile = "Ollama".into();
        assert_eq!(s.ai.active().map(|p| p.name.as_str()), Some("Ollama"));
    }

    #[test]
    fn save_load_file_roundtrip() {
        let dir = std::env::temp_dir().join(format!("pswitcher-test-{}", std::process::id()));
        let path = dir.join("settings.json");
        let mut s = Settings::default();
        s.excluded_apps.push("mygame".into());
        s.save(&path).unwrap();
        let loaded = Settings::load(&path);
        assert_eq!(loaded, s);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_missing_file_gives_defaults() {
        let s = Settings::load(Path::new("/nonexistent/path/settings.json"));
        assert_eq!(s, Settings::default());
    }

    #[test]
    fn load_corrupted_file_gives_defaults() {
        let dir = std::env::temp_dir().join(format!("pswitcher-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        std::fs::write(&path, "{не json").unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
