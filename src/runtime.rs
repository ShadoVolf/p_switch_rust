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
use crate::core::logging;
#[cfg(windows)]
use crate::core::logging::Level;
use crate::core::settings::{Settings, default_settings_path};
use crate::core::spellcheck::{SpellChecker, detect_language, make_spellchecker};
use crate::core::spelling::{OfflineTypoCorrector, SpellingConfig};
use crate::core::templates::{Moment, TemplateEntry, parse_template_action};
use crate::core::textops::layout_convert_auto;
use crate::core::vk_map::vks_to_word;
#[cfg(windows)]
use crate::win::clipboard::ClipKind;
use crate::win::clipboard::ClipboardHistory;
use crate::win::focus::{FocusChangeDetector, FocusContext};
use crate::win::keyboard_hook::{KeyboardHook, WordChunk};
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
    ///
    /// `expected_focus` — контекст фокуса в момент триггера: перед стиранием
    /// проверяется, что фокус/каретка не ушли (иначе Backspace стирали бы
    /// чужой текст). `None` — проверка выключена.
    pub replace_word: Box<dyn Fn(usize, &str, Option<FocusContext>) -> bool + Send + Sync>,
    /// Ctrl+C и чтение выделенного (`None` — выделения нет).
    pub copy_selection: Box<dyn Fn() -> Option<String> + Send + Sync>,
    /// Заменить выделение вставкой `text` (Ctrl+V).
    pub paste_text: Box<dyn Fn(&str) -> bool + Send + Sync>,
    /// Имя exe активного окна (`None` — не определено).
    pub get_foreground_process: Box<dyn Fn() -> Option<String> + Send + Sync>,
    /// Окно подтверждения правок: показать «исходный ↔ исправленный»,
    /// вернуть текст с отмеченными правками (`None` — отмена).
    /// `None`-порт — правки применяются без подтверждения (консольный режим).
    pub confirm_edits:
        Box<dyn Fn(&str, &[crate::core::textops::EditSpan], bool) -> Option<String> + Send + Sync>,
    /// Локальное время для подстановок шаблонов.
    pub local_moment: Box<dyn Fn() -> Moment + Send + Sync>,
}

impl RuntimePorts {
    /// Порты для Windows; на других платформах операции возвращают
    /// `None`/`false` (приложение там всё равно не запускается).
    #[cfg(windows)]
    pub fn default_windows() -> Self {
        Self {
            switch_layout: Box::new(crate::win::layout_switch::switch_layout),
            get_current_layout: Box::new(crate::win::keyboard_hook::foreground_layout),
            replace_word: Box::new(|count, text, focus| {
                crate::win::send_input::replace_word(count, text, 0, focus)
            }),
            copy_selection: Box::new(|| crate::win::manual_ops::copy_selection(300)),
            paste_text: Box::new(|text: &str| crate::win::manual_ops::paste_text(text)),
            get_foreground_process: Box::new(crate::win::clipboard::get_foreground_process_name),
            confirm_edits: Box::new(|original, edits, warning| {
                let model = crate::ui::ConfirmationModel::new(original, edits.to_vec(), warning);
                crate::win::dialogs::confirm_edits(&model)
            }),
            local_moment: Box::new(crate::win::tray::local_moment),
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
            replace_word: Box::new(|_, _, _| false),
            copy_selection: Box::new(none),
            paste_text: Box::new(|_| false),
            get_foreground_process: Box::new(none),
            // окно подтверждения недоступно — применяется автоматически
            confirm_edits: Box::new(|_, _, _| None),
            local_moment: Box::new(Moment::now_utc),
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
    /// `Arc`: фоновая проверка берёт снимок корректора и работает без лока
    /// состояния (сеть/окно подтверждения могут длиться секунды).
    offline_corrector: Arc<OfflineTypoCorrector>,
    spellchecker: Option<Arc<SpellChecker>>,
    /// AI-корректор активного профиля (`None` — внешняя подмена в тестах).
    ai_corrector: Option<Arc<AiCorrector>>,
    /// Последнее слово (VK), посимвольный регистр и признак «завершено пробелом».
    last_word_vks: Option<Vec<u16>>,
    last_word_uppers: Option<Vec<bool>>,
    last_word_spaced: bool,
    /// Детектор смены фокуса/каретки: слово, набранное до клика в другое
    /// поле, не должно заменяться в новом месте (Outlook 2016, #38).
    focus: FocusChangeDetector,
    /// История копирований (текст и изображения).
    clipboard_history: ClipboardHistory,
    /// Окно подтверждения недоступно (порт-заглушка): правки применяются
    /// автоматически — консольный режим до этапа 5.
    ui_fallback: bool,
}

/// Отложенное действие: выполняется в фоновом потоке, колбэк хука
/// освобождается сразу (SendInput из потока хука блокирует ввод всей
/// системы, Python-баг #35).
#[derive(Clone)]
pub enum Deferred {
    /// Медленная проверка (онлайн-спеллчек/AI/опечатки/выделение).
    Slow(String),
    /// Стереть `erase` символов и напечатать `text` (+ сменить раскладку).
    Replace(ReplacePlan),
    /// Конвертация последнего набранного слова (Pause или fallback
    /// Shift+Pause без выделения). Контекст фокуса — момент триггера.
    LastWord(Option<FocusContext>),
}

/// Готовый план замены: вычисляется в потоке хука (быстро, без SendInput),
/// исполняется в фоне.
#[derive(Clone)]
pub struct ReplacePlan {
    erase: usize,
    text: String,
    target_lang: Option<Language>,
    expected_focus: Option<FocusContext>,
}

/// Результат обработки одного события клавиатуры.
pub struct EventOutcome {
    /// Проглотить событие (не отдавать приложению): пробел, запустивший
    /// автозамену, доставляется только нашей заменой.
    pub swallow: bool,
    /// Хэндл фонового потока, если событие породило отложенное действие.
    pub handle: Option<std::thread::JoinHandle<()>>,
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
        self.offline_corrector = Arc::new(OfflineTypoCorrector::new(
            freq,
            SpellingConfig {
                min_word_len: settings.min_word_len,
                ..SpellingConfig::default()
            },
        ));
        self.spellchecker = make_spellchecker(
            &settings.spellcheck.service,
            &settings.spellcheck.languagetool_url,
            settings.spellcheck.languagetool_disable_style,
            transport,
        )
        .ok()
        .map(Arc::new);
        self.ai_corrector = settings.ai.active().map(|profile_settings| {
            Arc::new(AiCorrector::new(
                AiProfile::from_settings(profile_settings),
                Some(Arc::new(crate::win::dpapi::DpapiKeyProtector)),
                self.transport(),
                settings.ai.max_edits_warning,
            ))
        });
        self.settings = settings;
        self.clipboard_history =
            ClipboardHistory::with_max_entries(self.settings.clipboard.max_entries.max(1))
                .exclude_password_managers(self.settings.clipboard.exclude_password_managers);
    }

    fn app_excluded(&self, ports: &RuntimePorts) -> bool {
        self.exclusions
            .is_app_excluded((ports.get_foreground_process)().as_deref())
    }

    /// Последнее набранное слово как текст (fallback AI-проверки).
    fn last_word_text(&self, ports: &RuntimePorts) -> Option<String> {
        let vks = self.last_word_vks.as_deref()?;
        let uppers = self.last_word_uppers.as_deref();
        let lang = (ports.get_current_layout)()?;
        let word = vks_to_word(vks, lang, uppers);
        (!word.is_empty()).then_some(word)
    }

    /// Обработать событие клавиатуры (вызывается из колбэка хука).
    ///
    /// Возврат: проглотить ли событие (пробел, запустивший автозамену,
    /// не доходит до приложения — нет гонки «исходный пробел vs Backspace»,
    /// Python-баг #24) и отложенное действие для фонового потока.
    ///
    /// `word` — слово по разделителю (VK + регистр); `focus_ctx` — контекст
    /// фокуса на keydown (`None` на keyup): смена поля/прыжок каретки
    /// сбрасывает «последнее слово» — Pause не должен стирать слово,
    /// набранное в другом месте (Outlook 2016, #38).
    fn handle_event(
        &mut self,
        ports: &RuntimePorts,
        kind: EventKind,
        vk: u16,
        injected: bool,
        word: Option<&WordChunk>,
        focus_ctx: Option<FocusContext>,
    ) -> (bool, Option<Deferred>) {
        if injected {
            return (false, None);
        }
        // keydown — «живой ввод»: смена фокуса/каретки между нажатиями
        // сбрасывает последнее слово (набранное до клика)
        if kind == EventKind::Down && self.focus.note(focus_ctx) {
            self.last_word_vks = None;
            self.last_word_uppers = None;
            self.last_word_spaced = false;
        }
        // в приложениях-исключениях никаких вмешательств: события идут в
        // матчер (состояние не ломаем), но действия подавляем
        let app_excluded = self.app_excluded(ports);
        // слово завершилось: запомнить ДО хоткеев — Pause несёт свежее слово
        if kind == EventKind::Down {
            if let Some(chunk) = word {
                if !chunk.is_empty() {
                    self.last_word_vks = Some(chunk.vks.clone());
                    self.last_word_uppers = Some(chunk.uppers.clone());
                    self.last_word_spaced = vk == VK_SPACE;
                }
            }
        }

        let mut swallow = false;
        let mut deferred: Option<Deferred> = None;
        if self.settings.autoreplace_enabled
            && !app_excluded
            && kind == EventKind::Down
            && vk == VK_SPACE
        {
            if let Some(chunk) = word {
                if !chunk.is_empty() {
                    // решение — здесь (быстро), замена — в фоне; пробел
                    // проглатывается, замена печатает свой пробел
                    if let Some(plan) = self.autoreplace_plan(ports, chunk, focus_ctx) {
                        deferred = Some(Deferred::Replace(plan));
                        swallow = true;
                    }
                }
            }
        }

        if let Some(action) = self.matcher.on_key(kind, vk) {
            if !app_excluded {
                if deferred.is_some() {
                    // замена по пробелу уже запланирована: хоткей на тот же
                    // event игнорируем (конфликт спеков, берём замену)
                } else {
                    match self.deferred_for_action(&action, focus_ctx) {
                        Some(d) => deferred = Some(d),
                        // быстрые действия (toggle/раскладка/шаблоны) —
                        // синхронно: это микросекунды, не SendInput
                        None => self.fire_action(ports, &action),
                    }
                }
            }
        }
        (swallow, deferred)
    }

    /// Отложенное действие для имени из матчера/меню.
    ///
    /// Медленные проверки и конвертация выделения (Ctrl+C + опрос буфера,
    /// сотни миллисекунд) всегда уходят в фон; Pause-конвертация тоже —
    /// она печатает через SendInput, а тот запрещён в колбэке хука (#35).
    fn deferred_for_action(
        &self,
        action: &str,
        focus_ctx: Option<FocusContext>,
    ) -> Option<Deferred> {
        if is_deferred_action(action) {
            return Some(Deferred::Slow(action.to_string()));
        }
        match action {
            "convert_last_word" => Some(Deferred::LastWord(focus_ctx)),
            // быстрые действия (toggle/switch_layout/шаблоны) остаются
            // синхронными — вызывающий код исполняет их сам
            _ => None,
        }
    }

    /// Решение автозамены по набранному слову: план замены без исполнения.
    ///
    /// Пробел-инициатор проглатывается, поэтому стирается ровно слово
    /// (без пробела), а замена печатается с завершающим пробелом —
    /// гонки «исходный пробел vs Backspace» нет в принципе (#24).
    fn autoreplace_plan(
        &mut self,
        ports: &RuntimePorts,
        chunk: &WordChunk,
        focus_ctx: Option<FocusContext>,
    ) -> Option<ReplacePlan> {
        let lang = (ports.get_current_layout)()?;
        let result = self
            .autoreplace
            .evaluate(&chunk.vks, lang, Some(&chunk.uppers));
        if result.action == Action::None {
            return None;
        }
        let replacement = result.replacement?;
        let target_lang = match result.action {
            Action::Convert => result.target_lang,
            _ => None,
        };
        Some(ReplacePlan {
            erase: result.typed.chars().count(),
            text: format!("{replacement} "),
            target_lang,
            expected_focus: focus_ctx,
        })
    }

    fn fire_action(&mut self, ports: &RuntimePorts, action: &str) {
        // шаблоны: вставка по хоткею (template:<имя>)
        if let Some(name) = parse_template_action(action) {
            self.insert_template(ports, name);
            return;
        }
        match action {
            "toggle_autoreplace" => self.toggle_autoreplace(),
            "switch_layout" => self.switch_layout(ports),
            // convert_last_word / convert_selection и медленные проверки —
            // отложенные действия: выполняются в фоне (Deferred), сюда
            // не доходят — SendInput и Ctrl+C запрещены в колбэке хука
            other => logging::global().warn(&format!("неизвестное действие хоткея: {other}")),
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
        logging::global().info(&format!("автопереключение {state}"));
    }

    /// Правый Ctrl: EN ↔ RU.
    fn switch_layout(&mut self, ports: &RuntimePorts) {
        let Some(current) = (ports.get_current_layout)() else {
            return;
        };
        (ports.switch_layout)(current.other());
    }

    /// Вставить шаблон по имени (хоткей или окно буфера обмена).
    ///
    /// Подстановки {date}/{time}/{datetime} — на момент вставки; имя
    /// регистронезависимо; вставка — как paste_text.
    fn insert_template(&mut self, ports: &RuntimePorts, name: &str) {
        let Some(entry) = self
            .settings
            .templates
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(name))
            .cloned()
        else {
            logging::global().warn(&format!("шаблон {name:?} не найден"));
            return;
        };
        let moment = (ports.local_moment)();
        let rendered = entry.render(&moment);
        (ports.paste_text)(&rendered);
    }
}

// --- фоновые действия (задачи 30, 33) ---
//
// Медленные проверки (онлайн/AI/опечатки), конвертация выделения (Ctrl+C +
// опрос буфера — сотни миллисекунд) и любая замена (SendInput) выполняются
// в фоновом потоке: колбэк хука обязан завершиться быстро
// (LowLevelHooksTimeout), иначе Windows перестаёт звать хук и может
// молча снять его; SendInput из потока хука, кроме того, блокирует ввод
// всей системы на время прохождения инжектированных событий через цепочку
// хуков (Python-баг #35).

/// Действия, выполняемые в фоновом потоке (без лока состояния).
fn is_deferred_action(action: &str) -> bool {
    matches!(
        action,
        "check_spelling" | "ai_correct" | "check_typos" | "convert_selection"
    )
}

/// Стереть слово по плану и переключить раскладку (фоновое исполнение).
fn execute_replace(ports: &RuntimePorts, plan: ReplacePlan) {
    if !(ports.replace_word)(plan.erase, &plan.text, plan.expected_focus) {
        logging::global().debug(&format!(
            "замена отменена (живой ввод или смена фокуса), символов: {}",
            plan.erase
        ));
        return;
    }
    if let Some(target) = plan.target_lang {
        (ports.switch_layout)(target);
    }
}

/// План конвертации последнего набранного слова (Pause / fallback Shift+Pause).
///
/// Регистр набранного слова переносится на замену («ПРИВЕТ» остаётся
/// «ПРИВЕТ», Python-баг #42). Для слова, завершённого пробелом, стирается
/// и пробел; для Pause после клика в другое поле план не строится —
/// устаревшее слово уже сброшено сменой фокуса (#38).
fn last_word_plan(
    state: &RuntimeState,
    ports: &RuntimePorts,
    expected_focus: Option<FocusContext>,
) -> Option<ReplacePlan> {
    let vks = state.last_word_vks.as_ref()?;
    let uppers = state.last_word_uppers.as_deref().unwrap_or(&[]);
    let lang = (ports.get_current_layout)()?;
    let word = vks_to_word(vks, lang, Some(uppers));
    if word.is_empty() {
        return None;
    }
    let converted = crate::core::case::apply_case_from_source(&word, &layout_convert_auto(&word));
    if converted == word {
        return None;
    }
    let (erase, text) = if state.last_word_spaced {
        (word.chars().count() + 1, format!("{converted} "))
    } else {
        (word.chars().count(), converted)
    };
    Some(ReplacePlan {
        erase,
        text,
        target_lang: None,
        expected_focus,
    })
}

/// Shift+Pause в фоне: конвертировать выделение (повтор — вернуть обратно).
///
/// Выделения нет — конвертируется последнее набранное слово (как Pause):
/// буфер после Ctrl+C пуст, слово точно только что набрано. Решение
/// тогглера — под коротким локом состояния; конвертация и вставка — без
/// лока (вставка занимает сотни миллисекунд).
fn convert_selection_bg(state: &Arc<Mutex<RuntimeState>>, ports: &RuntimePorts) {
    let text = match (ports.copy_selection)() {
        Some(text) if !text.trim().is_empty() => text,
        _ => {
            logging::global().debug("выделения нет — конвертация последнего слова");
            let plan = state
                .lock()
                .ok()
                .and_then(|s| last_word_plan(&s, ports, None));
            if let Some(plan) = plan {
                execute_replace(ports, plan);
            }
            return;
        }
    };
    let base = layout_convert_auto(&text);
    let converted = match state.lock() {
        Ok(mut s) => s.toggler.convert(&text, &base),
        Err(_) => return,
    };
    if converted == text {
        return;
    }
    (ports.paste_text)(&converted);
}

/// Снимок состояния для фоновой проверки: берётся под коротким локом,
/// дальше проверка идёт без лока (сеть, окно подтверждения, вставка).
struct CheckContext {
    settings: Settings,
    spellchecker: Option<Arc<SpellChecker>>,
    ai_corrector: Option<Arc<AiCorrector>>,
    offline_corrector: Arc<OfflineTypoCorrector>,
    /// Последнее слово (fallback AI-проверки без выделения).
    last_word: Option<String>,
    /// Порт-заглушка подтверждения (вне UI): применять правки автоматически.
    ui_fallback: bool,
}

impl CheckContext {
    fn snapshot(state: &Arc<Mutex<RuntimeState>>, ports: &RuntimePorts) -> Option<Self> {
        let s = state.lock().ok()?;
        Some(Self {
            settings: s.settings.clone(),
            spellchecker: s.spellchecker.clone(),
            ai_corrector: s.ai_corrector.clone(),
            offline_corrector: Arc::clone(&s.offline_corrector),
            last_word: s.last_word_text(ports),
            ui_fallback: s.ui_fallback,
        })
    }
}

/// Язык проверки: из настроек или по буквам.
fn spell_language(settings: &Settings, text: &str) -> Language {
    match settings.spellcheck.language.as_str() {
        "ru" => Language::Ru,
        "en" => Language::En,
        _ => detect_language(text, Language::En),
    }
}

/// Окно подтверждения правок `original -> corrected` для фоновой проверки.
///
/// `None` — отменено или UI недоступен и правки не применяются.
fn confirm_from_ctx(
    ports: &RuntimePorts,
    ctx: &CheckContext,
    original: &str,
    corrected: &str,
) -> Option<String> {
    if original == corrected {
        return None;
    }
    let edits = crate::core::textops::compute_edits(original, corrected);
    let warning = edits.len() >= ctx.settings.ai.max_edits_warning;
    let confirmed = (ports.confirm_edits)(original, &edits, warning);
    match confirmed {
        Some(text) => (text != original).then_some(text),
        // порт-заглушка (вне Windows): применить всё — консольный режим
        None if ctx.ui_fallback => Some(corrected.to_string()),
        None => None,
    }
}

/// Выполнить отложенное действие в фоне (без лока состояния).
fn run_deferred_action(
    state: &Arc<Mutex<RuntimeState>>,
    ports: &Arc<RuntimePorts>,
    deferred: Deferred,
) {
    match deferred {
        Deferred::Replace(plan) => execute_replace(ports, plan),
        Deferred::LastWord(focus) => {
            // слово «сгорает» при конвертации: повторное Pause не должно
            // перекладывать его снова (как и раньше — last_word очищался)
            let plan = state.lock().ok().and_then(|mut s| {
                let plan = last_word_plan(&s, ports, focus);
                if plan.is_some() {
                    s.last_word_vks = None;
                    s.last_word_uppers = None;
                    s.last_word_spaced = false;
                }
                plan
            });
            if let Some(plan) = plan {
                execute_replace(ports, plan);
            }
        }
        Deferred::Slow(action) => {
            let Some(ctx) = CheckContext::snapshot(state, ports) else {
                return;
            };
            match action.as_str() {
                "check_spelling" => check_spelling_bg(&ctx, ports),
                "ai_correct" => ai_correct_bg(&ctx, ports),
                "check_typos" => check_typos_bg(&ctx, ports),
                "convert_selection" => convert_selection_bg(state, ports),
                other => logging::global().warn(&format!("неизвестное фоновое действие: {other}")),
            }
        }
    }
}

/// Запустить отложенное действие в фоновом потоке.
///
/// Возврат `None` — поток не создался (действие выполнено синхронно как
/// запасной путь, чтобы не терять его).
fn spawn_deferred(
    state: &Arc<Mutex<RuntimeState>>,
    ports: &Arc<RuntimePorts>,
    deferred: Deferred,
) -> Option<std::thread::JoinHandle<()>> {
    let bg_state = Arc::clone(state);
    let bg_ports = Arc::clone(ports);
    let bg_deferred = deferred.clone();
    match std::thread::Builder::new()
        .name("pswitch-check".into())
        .spawn(move || run_deferred_action(&bg_state, &bg_ports, bg_deferred))
    {
        Ok(handle) => Some(handle),
        Err(err) => {
            logging::global().warn(&format!(
                "фон действия не создан: {err}; выполняю синхронно"
            ));
            run_deferred_action(state, ports, deferred);
            None
        }
    }
}

/// Ctrl+Alt+L: онлайн-проверка выделенного текста.
///
/// Правки проходят окно подтверждения (этап 5): «исходный — исправленный»,
/// галочка на каждую. Вне UI (порт-заглушка) — применяется первая подсказка
/// автоматически, как до этапа 5.
fn check_spelling_bg(ctx: &CheckContext, ports: &RuntimePorts) {
    let Some(checker) = &ctx.spellchecker else {
        logging::global().warn("сервис онлайн-проверки не настроен");
        return;
    };
    let Some(text) = (ports.copy_selection)() else {
        return;
    };
    if text.trim().is_empty() {
        return;
    }
    let lang = spell_language(&ctx.settings, &text);
    match checker.check(&text, lang) {
        Ok(result) => {
            let corrected = result.corrected_text();
            if corrected == text {
                return;
            }
            if let Some(applied) = confirm_from_ctx(ports, ctx, &text, &corrected) {
                (ports.paste_text)(&applied);
            }
        }
        Err(err) => logging::global().warn(&format!("онлайн-проверка не удалась: {err}")),
    }
}

/// Ctrl+Shift+F: AI-коррекция выделенного (или последнего слова).
///
/// Жёсткий промпт допускает только орфографию/пунктуацию/явную грамматику;
/// правки проходят окно подтверждения (этап 5). Запрос к модели может занять
/// секунды — идёт в фоновом потоке, лок состояния не держится.
fn ai_correct_bg(ctx: &CheckContext, ports: &RuntimePorts) {
    let Some(corrector) = ctx.ai_corrector.clone() else {
        logging::global().warn("AI не настроен");
        return;
    };
    let text = match (ports.copy_selection)() {
        Some(text) if !text.trim().is_empty() => text,
        _ => match ctx.last_word.clone() {
            Some(word) => word,
            None => {
                logging::global().warn("ai_correct: текста нет");
                return;
            }
        },
    };
    match corrector.check(&text, &ctx.settings.spellcheck.language) {
        Ok(correction) => {
            if correction.corrected == text {
                return;
            }
            if correction.too_many_edits {
                logging::global().warn(&format!(
                    "AI: слишком много правок ({})",
                    correction.edits().len()
                ));
            }
            if let Some(applied) = confirm_from_ctx(ports, ctx, &text, &correction.corrected) {
                (ports.paste_text)(&applied);
            }
        }
        Err(err) => logging::global().warn(&format!("AI-коррекция не удалась: {err}")),
    }
}

/// Офлайн-проверка выделенного текста по словарю (без интернета).
///
/// Правки проходят окно подтверждения (этап 5); без UI — лучший кандидат
/// каждого слова, как до этапа 5.
fn check_typos_bg(ctx: &CheckContext, ports: &RuntimePorts) {
    let Some(text) = (ports.copy_selection)() else {
        return;
    };
    if text.trim().is_empty() {
        return;
    }
    let lang = detect_language(&text, Language::En);
    let edits = ctx.offline_corrector.check_text(&text, lang);
    if edits.is_empty() {
        return;
    }
    let corrected = ctx.offline_corrector.apply_text(&text, &edits);
    if let Some(applied) = confirm_from_ctx(ports, ctx, &text, &corrected) {
        (ports.paste_text)(&applied);
    }
}

static UI_FALLBACK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Включить авто-применение правок без окна подтверждения (консоль).
///
/// UI (этап 5) отключает это перед запуском: подтверждение берёт на себя
/// окно. По умолчанию включено — CLI-режим.
pub fn set_ui_fallback(enabled: bool) {
    UI_FALLBACK.store(enabled, std::sync::atomic::Ordering::Relaxed);
}

/// Живое приложение без UI: хук → автозамена/хоткеи → win-операции.
pub struct Runtime {
    state: Arc<Mutex<RuntimeState>>,
    ports: Arc<RuntimePorts>,
    settings_path: Option<PathBuf>,
    /// Хук за мьютексом: [`Runtime::stop`] работает по `&self` — на выходе
    /// не нужно вытаскивать владение из `Arc` (поток опроса и окна-диалоги
    /// держат свои клоны Arc до самого конца процесса).
    hook: std::sync::Mutex<Option<KeyboardHook>>,
}

impl Runtime {
    /// Runtime с настройками и портами; путь `settings_path` используется
    /// для автосохранения при изменениях.
    pub fn new(settings: Settings, ports: RuntimePorts, settings_path: Option<PathBuf>) -> Self {
        let freq = load_frequencies(&settings);
        // порт подтверждения None-результата по умолчанию = заглушка?
        // различаем: заглушка (вне Windows) — авто-применение правок.
        let ui_fallback = UI_FALLBACK.load(std::sync::atomic::Ordering::Relaxed);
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
            offline_corrector: Arc::new(OfflineTypoCorrector::new(
                FrequencyTables::new(),
                SpellingConfig::default(),
            )),
            spellchecker: None,
            ai_corrector: None,
            last_word_vks: None,
            last_word_uppers: None,
            last_word_spaced: false,
            focus: FocusChangeDetector::default(),
            clipboard_history: ClipboardHistory::with_max_entries(50),
            ui_fallback,
        };
        state.rebuild(settings, freq);
        Self {
            state: Arc::new(Mutex::new(state)),
            ports: Arc::new(ports),
            settings_path,
            hook: std::sync::Mutex::new(None),
        }
    }

    /// Runtime с настройками по умолчанию и Windows-портами.
    pub fn with_defaults() -> Self {
        let path = default_settings_path();
        let settings = Settings::load(&path);
        Self::new(settings, RuntimePorts::default_windows(), Some(path))
    }

    /// Применить новые настройки без перезапуска (с сохранением на диск).
    ///
    /// `&self` (не `&mut`): хук не трогается, всё пересобирается внутри
    /// `state`-лока — вызывается и из трея (`Arc<Runtime>`).
    pub fn apply_settings(&self, settings: Settings) {
        let freq = load_frequencies(&settings);
        let path = self.settings_path.clone();
        if let Ok(mut state) = self.state.lock() {
            state.rebuild(settings, freq);
            if let Some(path) = &path {
                if let Err(err) = state.settings.save(path) {
                    logging::global().warn(&format!("не удалось сохранить настройки: {err}"));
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
    pub fn add_word_to_exclusions(&self, word: &str) {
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
    pub fn remove_word_from_exclusions(&self, word: &str) {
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
        let uppers = state.last_word_uppers.as_deref();
        let lang = (self.ports.get_current_layout)()?;
        let word = vks_to_word(vks, lang, uppers);
        (!word.is_empty()).then_some(word)
    }

    // --- история буфера обмена и шаблоны (этап 5) ---

    /// История копирований (записи для окна буфера обмена).
    pub fn clipboard_history(&self) -> Vec<crate::win::clipboard::HistoryEntry> {
        self.state
            .lock()
            .map(|s| s.clipboard_history.entries())
            .unwrap_or_default()
    }

    /// Записать текущий буфер в историю (опрос UI; только Windows).
    pub fn record_clipboard(&self) {
        #[cfg(windows)]
        {
            let entry = self
                .state
                .lock()
                .ok()
                .and_then(|s| s.clipboard_history.record_current());
            if let Some(entry) = entry {
                // журнал: только длина/тип, без текста пользователя
                if entry.kind == ClipKind::Text {
                    logging::global().log_user_len(
                        Level::Info,
                        "в историю: текст, символов:",
                        entry_text_len(&entry),
                    );
                } else {
                    logging::global().info("в историю: изображение");
                }
            }
        }
        #[cfg(not(windows))]
        {
            // опрос буфера обмена вне Windows недоступен — тишина
        }
    }

    /// Вставить запись истории: текст — в буфер, изображение — CF_DIB;
    /// затем Ctrl+V (вставка в активное окно).
    pub fn paste_clipboard_entry(&self, id: u64) -> bool {
        let entry = self.state.lock().ok().and_then(|s| {
            s.clipboard_history
                .entries()
                .into_iter()
                .find(|e| e.id == id)
        });
        let Some(entry) = entry else {
            return false;
        };
        #[cfg(windows)]
        {
            let ok = match entry.kind {
                ClipKind::Text => {
                    let text = entry.text.unwrap_or_default();
                    crate::win::clipboard::set_text(&text)
                }
                ClipKind::Image => entry
                    .image_dib
                    .as_deref()
                    .map(crate::win::clipboard::set_image)
                    .unwrap_or(false),
                _ => false,
            };
            if ok {
                crate::win::manual_ops::paste_text("");
            }
            ok
        }
        #[cfg(not(windows))]
        {
            // буфер обмена вне Windows не записывается и не вставляется
            drop(entry);
            false
        }
    }

    /// Удалить запись истории (в т.ч. закреплённую — явное действие UI).
    pub fn delete_clipboard_entry(&self, id: u64) -> bool {
        self.state
            .lock()
            .map(|s| s.clipboard_history.delete_entry(id))
            .unwrap_or(false)
    }

    /// Переключить закрепление записи истории.
    pub fn toggle_clipboard_pin(&self, id: u64) -> Option<bool> {
        self.state
            .lock()
            .ok()
            .and_then(|s| s.clipboard_history.toggle_pin(id))
    }

    /// Поиск по истории (пустой запрос — всё).
    pub fn search_clipboard(&self, query: &str) -> Vec<crate::win::clipboard::HistoryEntry> {
        self.state
            .lock()
            .map(|s| s.clipboard_history.search(query))
            .unwrap_or_default()
    }

    /// Очистить историю (кроме закреплённых).
    pub fn clear_clipboard_history(&self) {
        if let Ok(state) = self.state.lock() {
            state.clipboard_history.clear();
        }
    }

    /// Шаблоны (для окна буфера обмена).
    pub fn templates(&self) -> Vec<TemplateEntry> {
        self.settings().templates
    }

    /// Вставить шаблон по имени (см. [`RuntimeState::insert_template`]).
    pub fn insert_template_by_name(&self, name: &str) {
        if let Ok(mut state) = self.state.lock() {
            state.insert_template(&self.ports, name);
        }
    }

    /// Переключить активный AI-профиль (меню трея) с сохранением.
    pub fn set_active_ai_profile(&self, name: &str) {
        let mut settings = self.settings();
        if settings.ai.profiles.iter().any(|p| p.name == name) {
            settings.ai.active_profile = name.to_string();
            self.apply_settings(settings);
        }
    }

    /// Раскладка активного окна (`None` — не определена).
    pub fn current_layout(&self) -> Option<Language> {
        (self.ports.get_current_layout)()
    }

    /// Обработать событие клавиатуры вручную (тесты и диагностика).
    ///
    /// Отложенные действия запускаются здесь же в фоновом потоке: тесты
    /// могут дождаться их через `join` возвращённого хэндла. `swallow` —
    /// проглотить ли событие (пробел, запустивший автозамену).
    pub fn handle_event(
        &self,
        kind: EventKind,
        vk: u16,
        injected: bool,
        word: Option<&WordChunk>,
        focus_ctx: Option<FocusContext>,
    ) -> EventOutcome {
        let (swallow, deferred) = self
            .state
            .lock()
            .ok()
            .map(|mut s| s.handle_event(&self.ports, kind, vk, injected, word, focus_ctx))
            .unwrap_or((false, None));
        let handle = deferred.and_then(|d| spawn_deferred(&self.state, &self.ports, d));
        EventOutcome { swallow, handle }
    }

    /// Выполнить действие по имени (меню трея; хоткеи идут через
    /// `handle_event` → тот же путь).
    ///
    /// Отложенные действия (конвертация слова/выделения, проверки)
    /// выполняются в фоновом потоке: возвращается `Some(JoinHandle)`.
    /// Быстрые (toggle, смена раскладки, шаблоны) — синхронно, `None`.
    pub fn fire_action(&self, action: &str) -> Option<std::thread::JoinHandle<()>> {
        let deferred = self
            .state
            .lock()
            .ok()
            .and_then(|s| s.deferred_for_action(action, None));
        if let Some(d) = deferred {
            return spawn_deferred(&self.state, &self.ports, d);
        }
        if let Ok(mut state) = self.state.lock() {
            state.fire_action(&self.ports, action);
        }
        None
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
            let mut hook = KeyboardHook::new().on_event(
                move |event: &KeyEvent, word: Option<&WordChunk>, focus: Option<FocusContext>| {
                    // решение — под коротким локом; замены/проверки уходят
                    // в фоновый поток: колбэк хука обязан завершиться быстро
                    // (LowLevelHooksTimeout, SendInput из хука блокирует
                    // ввод всей системы — задачи 30, 33)
                    let (swallow, deferred) = state
                        .lock()
                        .ok()
                        .map(|mut s| {
                            s.handle_event(
                                &ports,
                                event.kind,
                                event.vk,
                                event.injected,
                                word,
                                focus,
                            )
                        })
                        .unwrap_or((false, None));
                    if let Some(d) = deferred {
                        spawn_deferred(&state, &ports, d);
                    }
                    swallow
                },
            );
            hook.start()?;
            if let Ok(mut hook_slot) = self.hook.lock() {
                *hook_slot = Some(hook);
            }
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

    /// Остановить хук (безопасно вызывать и без запуска). Работает по `&self`:
    /// `Arc<Runtime>` может одновременно держать окно буфера обмена, и
    /// вытаскивать владение на выходе (try_unwrap) нельзя.
    pub fn stop(&self) {
        if let Ok(mut hook_slot) = self.hook.lock() {
            // Drop KeyboardHook корректно снимает низкоуровневый хук
            *hook_slot = None;
        }
    }

    /// Хук запущен?
    pub fn is_running(&self) -> bool {
        self.hook
            .lock()
            .map(|h| h.as_ref().is_some_and(|hook| hook.is_running()))
            .unwrap_or(false)
    }
}

fn load_frequencies(settings: &Settings) -> FrequencyTables {
    let mut freq = FrequencyTables::bundled();
    if !settings.dict_dir.is_empty() {
        freq.merge_user_dir(Path::new(&settings.dict_dir));
    }
    freq
}

/// Длина текста записи истории (для журнала без содержимого).
#[cfg(windows)]
fn entry_text_len(entry: &crate::win::clipboard::HistoryEntry) -> usize {
    entry.text.as_deref().map(str::len).unwrap_or(0)
}
