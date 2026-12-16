//! Сборка ядра в работающее приложение: события хука → действия.
//!
//! Runtime держит настройки, детектор, автозамену и матчер хоткеев,
//! обрабатывает клавиатурные события и вызывает платформенные операции через
//! [`RuntimePorts`]. Логика решений — целиком в ядре; win-слой только
//! исполняет. Порты подменяются в тестах, поэтому сам Runtime
//! платформонезависим.
//!
//! Мутируемое состояние живёт в [`RuntimeState`] за `Arc<Mutex<…>>`: колбэк
//! хука работает в отдельном потоке и лочит состояние на каждое событие.

use crate::core::ai::{AiCorrector, AiProfile};
use crate::core::autoreplace::{Action, AutoReplace};
use crate::core::detector::{Detector, FrequencyTables};
use crate::core::exclusions::Exclusions;
use crate::core::hotkeys::{EventKind, Hotkey, HotkeyMatcher, SelectionToggler, VK_SPACE};
use crate::core::http::HttpTransport;
use crate::core::layout::Language;
use crate::core::settings::{Settings, default_settings_path};
use crate::core::spellcheck::{SpellChecker, detect_language, make_spellchecker};
use crate::core::spelling::{OfflineTypoCorrector, SpellingConfig};
use crate::core::textops::layout_convert_auto;
use crate::core::vk_map::vks_to_word;
use crate::win::keyboard_hook::KeyboardHook;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Платформенные операции (в тестах подменяются фейками).
#[allow(clippy::type_complexity)]
pub struct RuntimePorts {
    /// Переключить раскладку ОС на язык.
    pub switch_layout: Box<dyn Fn(Language) -> bool + Send + Sync>,
    /// Текущая раскладка активного окна (`None` — неизвестна).
    pub get_current_layout: Box<dyn Fn() -> Option<Language> + Send + Sync>,
    /// Стереть `char_count` символов Backspace и напечатать `text`.
    pub replace_word: Box<dyn Fn(usize, &str) -> bool + Send + Sync>,
    /// Ctrl+C и чтение выделенного (`None` — выделения нет).
    pub copy_selection: Box<dyn Fn() -> Option<String> + Send + Sync>,
    /// Заменить выделение вставкой `text` (Ctrl+V).
    pub paste_text: Box<dyn Fn(&str) -> bool + Send + Sync>,
    /// Имя exe активного окна (`None` — не определено).
    pub get_foreground_process: Box<dyn Fn() -> Option<String> + Send + Sync>,
}

impl RuntimePorts {
    /// Порты для Windows; на других платформах операции возвращают
    /// `None`/`false` (приложение там всё равно не запускается).
    #[cfg(windows)]
    pub fn default_windows() -> Self {
        Self {
            switch_layout: Box::new(crate::win::layout_switch::switch_layout),
            get_current_layout: Box::new(crate::win::keyboard_hook::foreground_layout),
            replace_word: Box::new(|count, text| {
                crate::win::send_input::replace_word(count, text, 0)
            }),
            copy_selection: Box::new(|| crate::win::manual_ops::copy_selection(300)),
            paste_text: Box::new(|text: &str| crate::win::manual_ops::paste_text(text)),
            get_foreground_process: Box::new(crate::win::clipboard::get_foreground_process_name),
        }
    }

    /// Заглушки портов вне Windows: хук там не запускается.
    #[cfg(not(windows))]
    pub fn default_windows() -> Self {
        fn none<T>() -> Option<T> {
            None
        }
        Self {
            switch_layout: Box::new(|_| false),
            get_current_layout: Box::new(none),
            replace_word: Box::new(|_, _| false),
            copy_selection: Box::new(none),
            paste_text: Box::new(|_| false),
            get_foreground_process: Box::new(none),
        }
    }
}

/// Мутируемое состояние Runtime (за `Arc<Mutex<…>>`).
struct RuntimeState {
    settings: Settings,
    matcher: HotkeyMatcher,
    toggler: SelectionToggler,
    detector: Detector,
    autoreplace: AutoReplace,
    exclusions: Exclusions,
    offline_corrector: OfflineTypoCorrector,
    spellchecker: Option<SpellChecker>,
    /// AI-корректор активного профиля (`None` — внешняя подмена в тестах).
    ai_corrector: Option<Arc<AiCorrector>>,
    /// Последнее слово (VK) и признак «завершено пробелом».
    last_word_vks: Option<Vec<u16>>,
    last_word_spaced: bool,
}

impl RuntimeState {
    fn rebuild(&mut self, settings: Settings, freq: FrequencyTables) {
        let hotkeys: HashMap<String, Hotkey> = settings.hotkeys.parse().into_iter().collect();
        let conflicts = self.matcher.set_hotkeys(hotkeys);
        for spec in conflicts {
            eprintln!("pswitcher: конфликт хоткеев: {spec}");
        }
        self.exclusions = Exclusions::from_settings(
            settings.excluded_apps.iter().map(String::as_str),
            settings.excluded_words.iter().map(String::as_str),
        );
        let detector_config = self.exclusions.detector_config(settings.min_word_len);
        self.detector = Detector::new(freq.clone(), detector_config.clone());
        self.autoreplace = AutoReplace::new(
            Detector::new(freq.clone(), detector_config),
            settings.autoreplace_enabled,
        );
        let transport: Arc<dyn HttpTransport> = self.transport();
        self.offline_corrector = OfflineTypoCorrector::new(
            freq,
            SpellingConfig {
                min_word_len: settings.min_word_len,
                ..SpellingConfig::default()
            },
        );
        self.spellchecker = make_spellchecker(
            &settings.spellcheck.service,
            &settings.spellcheck.languagetool_url,
            settings.spellcheck.languagetool_disable_style,
            transport,
        )
        .ok();
        self.ai_corrector = settings.ai.active().map(|profile_settings| {
            Arc::new(AiCorrector::new(
                AiProfile::from_settings(profile_settings),
                Some(Arc::new(crate::win::dpapi::DpapiKeyProtector)),
                self.transport(),
                settings.ai.max_edits_warning,
            ))
        });
        self.settings = settings;
    }

    fn app_excluded(&self, ports: &RuntimePorts) -> bool {
        self.exclusions
            .is_app_excluded((ports.get_foreground_process)().as_deref())
    }

    /// Последнее набранное слово как текст (fallback AI-проверки).
    fn last_word_text(&self, ports: &RuntimePorts) -> Option<String> {
        let vks = self.last_word_vks.as_deref()?;
        let lang = (ports.get_current_layout)()?;
        let word = vks_to_word(vks, lang, None);
        (!word.is_empty()).then_some(word)
    }

    /// Обработать событие клавиатуры (вызывается из колбэка хука).
    fn handle_event(
        &mut self,
        ports: &RuntimePorts,
        kind: EventKind,
        vk: u16,
        injected: bool,
        word_vks: Option<&[u16]>,
    ) {
        if injected {
            return;
        }
        // в приложениях-исключениях никаких вмешательств: события идут в
        // матчер (состояние не ломаем), но действия подавляем
        let app_excluded = self.app_excluded(ports);
        // слово завершилось: запомнить ДО хоткеев — Pause несёт свежее слово
        if kind == EventKind::Down {
            if let Some(vks) = word_vks {
                if !vks.is_empty() {
                    self.last_word_vks = Some(vks.to_vec());
                    self.last_word_spaced = vk == VK_SPACE;
                }
            }
        }

        if self.settings.autoreplace_enabled
            && !app_excluded
            && kind == EventKind::Down
            && vk == VK_SPACE
        {
            if let Some(vks) = word_vks {
                if !vks.is_empty() {
                    self.autoreplace_word(ports, vks);
                }
            }
        }

        if let Some(action) = self.matcher.on_key(kind, vk) {
            if !app_excluded {
                self.fire_action(ports, &action);
            }
        }
    }

    fn autoreplace_word(&mut self, ports: &RuntimePorts, vks: &[u16]) {
        let Some(lang) = (ports.get_current_layout)() else {
            return;
        };
        let result = self.autoreplace.evaluate(vks, lang, None);
        if result.action == Action::None {
            return;
        }
        let Some(replacement) = result.replacement else {
            return;
        };
        // стереть слово и завершивший его пробел, напечатать замену и пробел
        let ok = (ports.replace_word)(result.typed.chars().count() + 1, &format!("{replacement} "));
        if !ok {
            eprintln!(
                "pswitcher: автозамена отменена пользователем ({} символов)",
                result.typed.chars().count()
            );
            return;
        }
        if result.action == Action::Convert {
            if let Some(target) = result.target_lang {
                (ports.switch_layout)(target);
            }
        }
    }

    fn fire_action(&mut self, ports: &RuntimePorts, action: &str) {
        match action {
            "toggle_autoreplace" => self.toggle_autoreplace(),
            "convert_last_word" => self.convert_last_word(ports),
            "convert_selection" => self.convert_selection(ports),
            "switch_layout" => self.switch_layout(ports),
            "check_spelling" => self.check_spelling_online(ports),
            "ai_correct" => self.ai_correct(ports),
            "check_typos" => self.check_typos_offline(ports),
            other => eprintln!("pswitcher: неизвестное действие хоткея: {other}"),
        }
    }

    /// HTTP-транспорт: WinHTTP на Windows, недоступный — вне её.
    fn transport(&self) -> Arc<dyn HttpTransport> {
        #[cfg(windows)]
        {
            Arc::new(crate::win::http::WinHttpTransport::new())
        }
        #[cfg(not(windows))]
        {
            Arc::new(crate::core::http::UnavailableTransport)
        }
    }

    /// Вкл/выкл автопереключения.
    fn toggle_autoreplace(&mut self) {
        let mut settings = self.settings.clone();
        settings.autoreplace_enabled = !settings.autoreplace_enabled;
        let state = if settings.autoreplace_enabled {
            "включено"
        } else {
            "выключено"
        };
        // частоты не меняются — пересобираем только настройки
        let freq = FrequencyTables::bundled();
        self.rebuild(settings, freq);
        eprintln!("pswitcher: автопереключение {state}");
    }

    /// Pause: конвертировать последнее слово в другой раскладке.
    fn convert_last_word(&mut self, ports: &RuntimePorts) {
        let Some(vks) = self.last_word_vks.clone() else {
            return;
        };
        let Some(lang) = (ports.get_current_layout)() else {
            return;
        };
        let word = vks_to_word(&vks, lang, None);
        if word.is_empty() {
            return;
        }
        let converted =
            crate::core::case::apply_case_from_source(&word, &layout_convert_auto(&word));
        if converted == word {
            return;
        }
        let spaced = self.last_word_spaced;
        if spaced {
            // стереть слово и пробел, напечатать замену и пробел
            (ports.replace_word)(word.chars().count() + 1, &format!("{converted} "));
        } else {
            (ports.replace_word)(word.chars().count(), &converted);
        }
        self.last_word_vks = None;
    }

    /// Shift+Pause: конвертировать выделение (повтор — вернуть обратно).
    fn convert_selection(&mut self, ports: &RuntimePorts) {
        let Some(text) = (ports.copy_selection)() else {
            self.toggler.reset();
            return;
        };
        if text.is_empty() {
            self.toggler.reset();
            return;
        }
        let converted = self.toggler.convert(&text, &layout_convert_auto(&text));
        if converted == text {
            return;
        }
        (ports.paste_text)(&converted);
    }

    /// Правый Ctrl: EN ↔ RU.
    fn switch_layout(&mut self, ports: &RuntimePorts) {
        let Some(current) = (ports.get_current_layout)() else {
            return;
        };
        (ports.switch_layout)(current.other());
    }

    /// Ctrl+Alt+L: онлайн-проверка выделенного текста.
    ///
    /// Первая подсказка каждого замечания применяется автоматически,
    /// межалфавитные замены сервис отфильтровал ранее. Запрос уходит только
    /// по горячей клавише.
    fn check_spelling_online(&mut self, ports: &RuntimePorts) {
        let Some(checker) = &self.spellchecker else {
            eprintln!("pswitcher: сервис онлайн-проверки не настроен");
            return;
        };
        let Some(text) = (ports.copy_selection)() else {
            return;
        };
        if text.trim().is_empty() {
            return;
        }
        let lang = self.spell_language(&text);
        match checker.check(&text, lang) {
            Ok(result) => {
                let corrected = result.corrected_text();
                if corrected != text {
                    (ports.paste_text)(&corrected);
                }
            }
            Err(err) => eprintln!("pswitcher: онлайн-проверка не удалась: {err}"),
        }
    }

    /// Язык проверки: из настроек или по буквам.
    fn spell_language(&self, text: &str) -> Language {
        match self.settings.spellcheck.language.as_str() {
            "ru" => Language::Ru,
            "en" => Language::En,
            _ => detect_language(text, Language::En),
        }
    }

    /// Ctrl+Shift+F: AI-коррекция выделенного (или последнего слова).
    ///
    /// Жёсткий промпт допускает только орфографию/пунктуацию/явную
    /// грамматику; без UI правки применяются сразу, предупреждение о
    /// слишком многих правках — в лог.
    fn ai_correct(&mut self, ports: &RuntimePorts) {
        let Some(corrector) = self.ai_corrector.clone() else {
            eprintln!("pswitcher: AI не настроен");
            return;
        };
        let text = match (ports.copy_selection)() {
            Some(text) if !text.trim().is_empty() => text,
            _ => match self.last_word_text(ports) {
                Some(word) => word,
                None => {
                    eprintln!("pswitcher: ai_correct: текста нет");
                    return;
                }
            },
        };
        // Запрос к модели может занять секунды: не держим лок состояния
        // дольше необходимого — отпускаем его на время ask.
        match corrector.check(&text, &self.settings.spellcheck.language) {
            Ok(correction) => {
                if correction.corrected == text {
                    return;
                }
                if correction.too_many_edits {
                    eprintln!(
                        "pswitcher: AI: слишком много правок ({})",
                        correction.edits().len()
                    );
                }
                (ports.paste_text)(&correction.corrected);
            }
            Err(err) => eprintln!("pswitcher: AI-коррекция не удалась: {err}"),
        }
    }

    /// Офлайн-проверка выделенного текста по словарю (без интернета).
    ///
    /// В консольном режиме (окна подтверждения нет — оно появится в этапе 5)
    /// применяется лучший кандидат каждого слова.
    fn check_typos_offline(&mut self, ports: &RuntimePorts) {
        let Some(text) = (ports.copy_selection)() else {
            return;
        };
        if text.trim().is_empty() {
            return;
        }
        let lang = detect_language(&text, Language::En);
        let edits = self.offline_corrector.check_text(&text, lang);
        if edits.is_empty() {
            return;
        }
        let fallback = self.offline_corrector.apply_text(&text, &edits);
        (ports.paste_text)(&fallback);
    }
}

/// Живое приложение без UI: хук → автозамена/хоткеи → win-операции.
pub struct Runtime {
    state: Arc<Mutex<RuntimeState>>,
    ports: Arc<RuntimePorts>,
    settings_path: Option<PathBuf>,
    hook: Option<KeyboardHook>,
}

impl Runtime {
    /// Runtime с настройками и портами; путь `settings_path` используется
    /// для автосохранения при изменениях.
    pub fn new(settings: Settings, ports: RuntimePorts, settings_path: Option<PathBuf>) -> Self {
        let freq = load_frequencies(&settings);
        let mut state = RuntimeState {
            settings: Settings::default(),
            matcher: HotkeyMatcher::new(HashMap::new()),
            toggler: SelectionToggler::new(),
            detector: Detector::new(FrequencyTables::new(), Default::default()),
            autoreplace: AutoReplace::new(
                Detector::new(FrequencyTables::new(), Default::default()),
                settings.autoreplace_enabled,
            ),
            exclusions: Exclusions::default(),
            offline_corrector: OfflineTypoCorrector::new(
                FrequencyTables::new(),
                SpellingConfig::default(),
            ),
            spellchecker: None,
            ai_corrector: None,
            last_word_vks: None,
            last_word_spaced: false,
        };
        state.rebuild(settings, freq);
        Self {
            state: Arc::new(Mutex::new(state)),
            ports: Arc::new(ports),
            settings_path,
            hook: None,
        }
    }

    /// Runtime с настройками по умолчанию и Windows-портами.
    pub fn with_defaults() -> Self {
        let path = default_settings_path();
        let settings = Settings::load(&path);
        Self::new(settings, RuntimePorts::default_windows(), Some(path))
    }

    /// Применить новые настройки без перезапуска (с сохранением на диск).
    pub fn apply_settings(&mut self, settings: Settings) {
        let freq = load_frequencies(&settings);
        if let Ok(mut state) = self.state.lock() {
            state.rebuild(settings, freq);
            if let Some(path) = &self.settings_path {
                if let Err(err) = state.settings.save(path) {
                    eprintln!("pswitcher: не удалось сохранить настройки: {err}");
                }
            }
        }
    }

    /// Текущие настройки (клон).
    pub fn settings(&self) -> Settings {
        self.state
            .lock()
            .map(|s| s.settings.clone())
            .unwrap_or_default()
    }

    /// Добавить слово в исключения (из меню трея): в любом регистре,
    /// дубликаты игнорируются, применяется сразу.
    pub fn add_word_to_exclusions(&mut self, word: &str) {
        let word = crate::core::exclusions::normalize_word(word);
        if word.is_empty() {
            return;
        }
        let mut settings = self.settings();
        if settings.excluded_words.iter().any(|w| w == &word) {
            return;
        }
        settings.excluded_words.push(word);
        self.apply_settings(settings);
    }

    /// Убрать слово из исключений.
    pub fn remove_word_from_exclusions(&mut self, word: &str) {
        let word = crate::core::exclusions::normalize_word(word);
        let mut settings = self.settings();
        let before = settings.excluded_words.len();
        settings.excluded_words.retain(|w| w != &word);
        if settings.excluded_words.len() != before {
            self.apply_settings(settings);
        }
    }

    /// Последнее набранное слово как текст (для меню трея и fallback AI).
    pub fn last_word(&self) -> Option<String> {
        let state = self.state.lock().ok()?;
        let vks = state.last_word_vks.as_deref()?;
        let lang = (self.ports.get_current_layout)()?;
        let word = vks_to_word(vks, lang, None);
        (!word.is_empty()).then_some(word)
    }

    /// Раскладка активного окна (`None` — не определена).
    pub fn current_layout(&self) -> Option<Language> {
        (self.ports.get_current_layout)()
    }

    /// Обработать событие клавиатуры вручную (тесты и диагностика).
    pub fn handle_event(&self, kind: EventKind, vk: u16, injected: bool, word_vks: Option<&[u16]>) {
        if let Ok(mut state) = self.state.lock() {
            state.handle_event(&self.ports, kind, vk, injected, word_vks);
        }
    }

    // --- запуск хука ---

    /// Запустить хук клавиатуры (только Windows).
    pub fn start(&mut self) -> Result<(), crate::win::keyboard_hook::HookError> {
        if self.is_running() {
            return Ok(());
        }
        #[cfg(windows)]
        {
            use crate::win::keyboard_hook::KeyEvent;
            let state = Arc::clone(&self.state);
            let ports = Arc::clone(&self.ports);
            let mut hook =
                KeyboardHook::new().on_event(move |event: &KeyEvent, word_vks: Option<&[u16]>| {
                    if let Ok(mut state) = state.lock() {
                        state.handle_event(&ports, event.kind, event.vk, event.injected, word_vks);
                    }
                });
            hook.start()?;
            self.hook = Some(hook);
            Ok(())
        }
        #[cfg(not(windows))]
        {
            // Хук работает только на Windows: сообщаем и не «запускаем».
            Err(crate::win::keyboard_hook::HookError::Install(
                "хук клавиатуры доступен только на Windows".into(),
            ))
        }
    }

    /// Остановить хук.
    pub fn stop(&mut self) {
        self.hook = None; // Drop хука корректно снимает его
    }

    /// Хук запущен?
    pub fn is_running(&self) -> bool {
        self.hook.as_ref().is_some_and(|h| h.is_running())
    }
}

fn load_frequencies(settings: &Settings) -> FrequencyTables {
    let mut freq = FrequencyTables::bundled();
    if !settings.dict_dir.is_empty() {
        freq.merge_user_dir(Path::new(&settings.dict_dir));
    }
    freq
}
