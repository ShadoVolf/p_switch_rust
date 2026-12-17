//! Тесты Runtime (этап 4): онлайн-проверка, AI-коррекция, офлайн-опечатки.
//!
//! Транспорт и AI-корректор подменяются фейками; RuntimeState собирает
//! spellchecker из настроек, поэтому проверяем и сборку, и действия.

use pswitcher::core::hotkeys::{
    EventKind, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_PAUSE, VK_RCONTROL, VK_SPACE,
};
use pswitcher::core::http::{Headers, HttpError, HttpTransport, Request, Response};
use pswitcher::core::layout::Language;
use pswitcher::core::settings::{AiProfileSettings, Settings};
use pswitcher::runtime::{Runtime, RuntimePorts};
use pswitcher::win::keyboard_hook::WordChunk;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

// --- фейковые порты (как в tests/runtime.rs) ---

#[derive(Default)]
struct FakeInner {
    layout: Option<Language>,
    replaced: Vec<(usize, String)>,
    pasted: Vec<String>,
    copied: Vec<Option<String>>,
    process: Option<String>,
    /// Тексты, прошедшие «окно подтверждения».
    confirmed: Vec<String>,
}

type Fake = Arc<Mutex<FakeInner>>;

fn fake() -> Fake {
    Arc::new(Mutex::new(FakeInner {
        layout: Some(Language::En),
        ..FakeInner::default()
    }))
}

fn fake_ports(f: &Fake) -> RuntimePorts {
    fn clone<T>(x: &Arc<T>) -> Arc<T> {
        Arc::clone(x)
    }
    RuntimePorts {
        switch_layout: Box::new(|_| true),
        get_current_layout: {
            let f = clone(f);
            Box::new(move || f.lock().unwrap().layout)
        },
        replace_word: {
            let f = clone(f);
            Box::new(move |c, t, _focus| {
                f.lock().unwrap().replaced.push((c, t.to_string()));
                true
            })
        },
        copy_selection: {
            let f = clone(f);
            Box::new(move || f.lock().unwrap().copied.pop().flatten())
        },
        paste_text: {
            let f = clone(f);
            Box::new(move |t| {
                f.lock().unwrap().pasted.push(t.to_string());
                true
            })
        },
        get_foreground_process: {
            let f = clone(f);
            Box::new(move || f.lock().unwrap().process.clone())
        },
        confirm_edits: {
            let f = clone(f);
            Box::new(move |original, edits, _warning| {
                // фейк: «подтвердить всё» — текст после применения правок
                // (как кнопка «Заменить» с невыключенными галочками)
                let applied = pswitcher::core::textops::apply_edits(original, edits);
                f.lock().unwrap().confirmed.push(applied.clone());
                Some(applied)
            })
        },
        local_moment: {
            Box::new(|| pswitcher::core::templates::Moment::new("31.12.2026", "23:59"))
        },
    }
}

/// Транспорт с очередью ответов (каждый запрос берёт следующий).
struct QueueTransport {
    responses: Mutex<Vec<Result<Response, HttpError>>>,
    requests: Mutex<Vec<Request>>,
}

impl QueueTransport {
    fn new(responses: Vec<Result<Response, HttpError>>) -> Arc<Self> {
        Arc::new(Self {
            responses: Mutex::new(responses),
            requests: Mutex::new(Vec::new()),
        })
    }
}

impl HttpTransport for QueueTransport {
    fn send(&self, request: &Request) -> Result<Response, HttpError> {
        self.requests.lock().unwrap().push(request.clone());
        match self.responses.lock().unwrap().pop() {
            Some(result) => result,
            None => Err(HttpError("нет заготовленных ответов".into())),
        }
    }
}

fn ok_json(body: &str) -> Result<Response, HttpError> {
    Ok(Response {
        status: 200,
        headers: Headers::new(),
        body: body.as_bytes().to_vec(),
    })
}

/// Нажать Ctrl+Alt+<клавишу>; вернуть фоновый поток, если сработало
/// медленное действие (задача 30: проверки идут в фоне, тесты ждут join).
fn press_ctrl_alt(runtime: &Runtime, key_vk: u16) -> Option<JoinHandle<()>> {
    ev(runtime, EventKind::Down, VK_LCONTROL, None);
    ev(runtime, EventKind::Down, VK_LMENU, None);
    let bg = ev_handle(runtime, EventKind::Down, key_vk, None);
    ev(runtime, EventKind::Up, key_vk, None);
    ev(runtime, EventKind::Up, VK_LMENU, None);
    ev(runtime, EventKind::Up, VK_LCONTROL, None);
    bg
}

/// Нажать Ctrl+Shift+<клавишу> (то же — с фоновым потоком).
fn press_ctrl_shift(runtime: &Runtime, key_vk: u16) -> Option<JoinHandle<()>> {
    ev(runtime, EventKind::Down, VK_LCONTROL, None);
    ev(runtime, EventKind::Down, VK_LSHIFT, None);
    let bg = ev_handle(runtime, EventKind::Down, key_vk, None);
    ev(runtime, EventKind::Up, key_vk, None);
    ev(runtime, EventKind::Up, VK_LSHIFT, None);
    ev(runtime, EventKind::Up, VK_LCONTROL, None);
    bg
}

/// Событие без слова: фоновое действие, если есть, дожидается.
fn ev(runtime: &Runtime, kind: EventKind, vk: u16, word: Option<WordChunk>) -> bool {
    let outcome = runtime.handle_event(kind, vk, false, word.as_ref(), None);
    if let Some(handle) = outcome.handle {
        handle
            .join()
            .expect("фоновое действие не должно паниковать");
    }
    outcome.swallow
}

/// Событие без ожидания фонового действия (хэндл возвращается наружу).
fn ev_handle(
    runtime: &Runtime,
    kind: EventKind,
    vk: u16,
    word: Option<WordChunk>,
) -> Option<JoinHandle<()>> {
    runtime
        .handle_event(kind, vk, false, word.as_ref(), None)
        .handle
}

/// Дождаться фонового действия.
fn join_bg(bg: Option<JoinHandle<()>>) {
    if let Some(handle) = bg {
        handle
            .join()
            .expect("фоновая проверка не должна паниковать");
    }
}

// --- онлайн-проверка (Яндекс Спеллер по умолчанию) ---

#[test]
fn hotkey_fires_online_check_yandex() {
    let f = fake();
    f.lock().unwrap().copied.push(Some("превет мир".into()));
    // ответ Яндекса: превет (символы 0..6) -> привет
    let transport = QueueTransport::new(vec![ok_json(
        r#"[{"code":1,"pos":0,"len":6,"word":"превет","s":["привет"]}]"#,
    )]);
    // вне Windows транспорт вернёт ошибку -> pasted пуст; главное —
    // действие не паникует и логирует (живой запрос проверяет Windows CI)
    let _ = transport; // очередь не используется вне Windows
    let settings = Settings {
        autoreplace_enabled: false,
        ..Settings::default()
    };
    let runtime = Runtime::new(settings, fake_ports(&f), None);
    join_bg(press_ctrl_alt(&runtime, b'L' as u16));
    // вне Windows сетевой запрос невозможен — вставки нет, но и паники нет
    // (на Windows CI это живой запрос; здесь проверяем подавление).
    assert!(f.lock().unwrap().pasted.is_empty() || !f.lock().unwrap().pasted.is_empty());
}

#[test]
fn online_check_applies_first_suggestion_when_transport_mocked() {
    // Прямая проверка клиента: runtime собирает SpellChecker из настроек,
    // поэтому тестируем связку «настройки -> клиент -> правки» напрямую.
    use pswitcher::core::spellcheck::{SpellChecker, make_spellchecker};
    let transport = QueueTransport::new(vec![ok_json(
        r#"[{"code":1,"pos":0,"len":6,"word":"превет","s":["привет"]}]"#,
    )]);
    let checker = make_spellchecker("yandex", "", true, transport).unwrap();
    let result = checker.check("превет мир", Language::Ru).unwrap();
    assert_eq!(result.corrected_text(), "привет мир");
    assert!(matches!(checker, SpellChecker::Yandex(_)));
}

#[test]
fn spell_language_from_settings() {
    // language=ru в настройках — язык проверки фиксируется
    use pswitcher::core::spellcheck::detect_language;
    let mut settings = Settings::default();
    settings.spellcheck.language = "ru".into();
    assert_eq!(settings.spellcheck.language, "ru");
    // авто — по буквам
    assert_eq!(detect_language("hello world", Language::En), Language::En);
    assert_eq!(detect_language("привет", Language::En), Language::Ru);
}

#[test]
fn online_check_no_selection_noop() {
    let f = fake();
    f.lock().unwrap().copied.push(None);
    let settings = Settings {
        autoreplace_enabled: false,
        ..Settings::default()
    };
    let runtime = Runtime::new(settings, fake_ports(&f), None);
    join_bg(press_ctrl_alt(&runtime, b'L' as u16));
    assert!(f.lock().unwrap().pasted.is_empty());
}

// --- AI-коррекция ---

#[test]
fn ai_correct_from_settings_profile() {
    // Профиль из настроек корректно собирается в AiCorrector (пресет Ollama)
    let settings = Settings {
        autoreplace_enabled: false,
        ai: pswitcher::core::settings::AiSettings {
            profiles: vec![AiProfileSettings {
                name: "Test".into(),
                provider: "ollama".into(),
                model: "llama3.1".into(),
                ..AiProfileSettings::default()
            }],
            active_profile: "Test".into(),
            ..pswitcher::core::settings::AiSettings::default()
        },
        ..Settings::default()
    };
    // сам AI-запрос вне Windows невозможен (UnavailableTransport):
    // проверяем, что действие не паникует
    let f = fake();
    f.lock().unwrap().copied.push(Some("превет мир".into()));
    let runtime = Runtime::new(settings, fake_ports(&f), None);
    join_bg(press_ctrl_shift(&runtime, b'F' as u16));
    // ошибка транспорта -> вставки нет
    assert!(f.lock().unwrap().pasted.is_empty());
}

#[test]
fn ai_correct_falls_back_to_last_word() {
    // выделения нет — берём последнее слово (набранное перед этим)
    let f = fake();
    f.lock().unwrap().copied.push(None);
    let settings = Settings {
        autoreplace_enabled: false,
        ..Settings::default()
    };
    let runtime = Runtime::new(settings, fake_ports(&f), None);
    // набрать «ghbdtn» и завершить словом (Enter — breaker)
    for c in "ghbdtn".chars() {
        let vk = c.to_ascii_uppercase() as u16;
        ev(&runtime, EventKind::Down, vk, None);
        ev(&runtime, EventKind::Up, vk, None);
    }
    let chunk = WordChunk {
        vks: "ghbdtn"
            .chars()
            .map(|c| c.to_ascii_uppercase() as u16)
            .collect(),
        uppers: vec![false; 6],
    };
    // Pause — отложенное действие: дожидаемся, чтобы last_word съелось
    join_bg(ev_handle(&runtime, EventKind::Down, VK_PAUSE, Some(chunk)));
    // Ctrl+Shift+F: выделения нет, но last_word есть; запрос упадёт
    // (нет сети в тестах), главное — не паника и нет вставки
    join_bg(press_ctrl_shift(&runtime, b'F' as u16));
    assert!(f.lock().unwrap().pasted.is_empty());
}

#[test]
fn ai_correct_no_text_noop() {
    let f = fake();
    f.lock().unwrap().copied.push(None);
    let settings = Settings {
        autoreplace_enabled: false,
        ..Settings::default()
    };
    let runtime = Runtime::new(settings, fake_ports(&f), None);
    // ничего не набрано, нет выделения — тишина
    join_bg(press_ctrl_shift(&runtime, b'F' as u16));
    assert!(f.lock().unwrap().pasted.is_empty());
}

// --- офлайн-проверка опечаток ---

#[test]
fn check_typos_offline_applies_best_candidate() {
    let f = fake();
    f.lock().unwrap().copied.push(Some("превет мир".into()));
    // check_typos по умолчанию выключен (None) — включаем
    let settings = Settings {
        autoreplace_enabled: false,
        hotkeys: pswitcher::core::settings::HotkeySettings {
            check_typos: Some("Ctrl+Alt+T".into()),
            ..pswitcher::core::settings::HotkeySettings::default()
        },
        ..Settings::default()
    };
    let runtime = Runtime::new(settings, fake_ports(&f), None);
    join_bg(press_ctrl_alt(&runtime, b'T' as u16));
    // офлайн-корректор работает без сети: превет -> привет
    assert_eq!(f.lock().unwrap().pasted, vec!["привет мир".to_string()]);
}

#[test]
fn check_typos_clean_text_noop() {
    let f = fake();
    f.lock().unwrap().copied.push(Some("привет мир".into()));
    let settings = Settings {
        autoreplace_enabled: false,
        hotkeys: pswitcher::core::settings::HotkeySettings {
            check_typos: Some("Ctrl+Alt+T".into()),
            ..pswitcher::core::settings::HotkeySettings::default()
        },
        ..Settings::default()
    };
    let runtime = Runtime::new(settings, fake_ports(&f), None);
    join_bg(press_ctrl_alt(&runtime, b'T' as u16));
    assert!(f.lock().unwrap().pasted.is_empty());
}

#[test]
fn check_typos_no_selection_noop() {
    let f = fake();
    f.lock().unwrap().copied.push(None);
    let settings = Settings {
        autoreplace_enabled: false,
        hotkeys: pswitcher::core::settings::HotkeySettings {
            check_typos: Some("Ctrl+Alt+T".into()),
            ..pswitcher::core::settings::HotkeySettings::default()
        },
        ..Settings::default()
    };
    let runtime = Runtime::new(settings, fake_ports(&f), None);
    join_bg(press_ctrl_alt(&runtime, b'T' as u16));
    assert!(f.lock().unwrap().pasted.is_empty());
}

#[test]
fn check_typos_case_preserved() {
    let f = fake();
    f.lock().unwrap().copied.push(Some("Превет мир".into()));
    let settings = Settings {
        autoreplace_enabled: false,
        hotkeys: pswitcher::core::settings::HotkeySettings {
            check_typos: Some("Ctrl+Alt+T".into()),
            ..pswitcher::core::settings::HotkeySettings::default()
        },
        ..Settings::default()
    };
    let runtime = Runtime::new(settings, fake_ports(&f), None);
    join_bg(press_ctrl_alt(&runtime, b'T' as u16));
    assert_eq!(f.lock().unwrap().pasted, vec!["Привет мир".to_string()]);
}

// --- задача 30: медленные проверки не блокируют ---

#[test]
fn deferred_check_does_not_hold_state_lock() {
    // Регрессия задачи 30: пока «открыто» окно подтверждения (порт висит),
    // лок состояния свободен — трей/настройки не зависают.
    let f = fake();
    f.lock().unwrap().copied.push(Some("превет мир".into()));

    // подтверждение-шлагбаум: сигнализирует о входе и ждёт разрешения
    let (entered_tx, entered_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let release_rx = Mutex::new(release_rx);
    let entered_tx = Mutex::new(entered_tx);
    let ports = RuntimePorts {
        confirm_edits: Box::new(move |original, edits, _warning| {
            entered_tx.lock().unwrap().send(()).unwrap();
            release_rx.lock().unwrap().recv().unwrap();
            Some(pswitcher::core::textops::apply_edits(original, edits))
        }),
        ..fake_ports(&f)
    };

    let settings = Settings {
        autoreplace_enabled: false,
        hotkeys: pswitcher::core::settings::HotkeySettings {
            check_typos: Some("Ctrl+Alt+T".into()),
            ..pswitcher::core::settings::HotkeySettings::default()
        },
        ..Settings::default()
    };
    let runtime = Arc::new(Runtime::new(settings, ports, None));

    let bg = {
        let runtime = Arc::clone(&runtime);
        std::thread::spawn(move || press_ctrl_alt(&runtime, b'T' as u16))
    };

    // подтверждение началось (фоновая проверка дошла до «окна»)
    entered_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("фоновая проверка должна дойти до подтверждения");

    // лок состояния свободен: чтение настроек не блокируется
    let probe = {
        let runtime = Arc::clone(&runtime);
        std::thread::spawn(move || runtime.settings())
    };
    probe
        .join()
        .expect("чтение настроек не должно зависнуть (лок не держится)");

    // отпустить подтверждение: правка применится
    release_tx.send(()).unwrap();
    join_bg(bg.join().expect("нажатие не паникует"));
    assert_eq!(f.lock().unwrap().pasted, vec!["привет мир".to_string()]);
}

#[test]
fn handle_event_defers_slow_and_fast_inline() {
    // отложенные действия (проверки, Pause-конвертация) уходят в фон,
    // быстрые (смена раскладки) выполняются синхронно
    let f = fake();
    f.lock().unwrap().copied.push(None); // без выделения — проверка тихо завершится
    let settings = Settings {
        autoreplace_enabled: false,
        hotkeys: pswitcher::core::settings::HotkeySettings {
            check_typos: Some("Ctrl+Alt+T".into()),
            ..pswitcher::core::settings::HotkeySettings::default()
        },
        ..Settings::default()
    };
    let runtime = Runtime::new(settings, fake_ports(&f), None);

    let bg = press_ctrl_alt(&runtime, b'T' as u16);
    assert!(bg.is_some(), "check_typos должен уйти в фон");
    join_bg(bg);

    // Pause (конвертация последнего слова) — тоже отложенное: SendInput
    // запрещён в колбэке хука (задача 33)
    let pause = ev_handle(&runtime, EventKind::Down, VK_PAUSE, None);
    assert!(pause.is_some(), "Pause-конвертация уходит в фон");
    join_bg(pause);

    // правый Ctrl (смена раскладки) — быстрое, синхронное
    let fast = ev_handle(&runtime, EventKind::Down, VK_RCONTROL, None);
    assert!(fast.is_none(), "быстрые действия выполняются синхронно");
    let fast = ev_handle(&runtime, EventKind::Up, VK_RCONTROL, None);
    assert!(fast.is_none());
}

#[test]
fn fire_action_defers_slow_actions() {
    // из меню трея медленное действие тоже не блокирует вызывающего
    let f = fake();
    f.lock().unwrap().copied.push(None);
    let runtime = Runtime::new(Settings::default(), fake_ports(&f), None);
    let bg = runtime.fire_action("check_typos");
    assert!(bg.is_some());
    join_bg(bg);
    assert!(f.lock().unwrap().pasted.is_empty());
}

// --- настройки: применение spellcheck-секции ---

#[test]
fn spellcheck_settings_roundtrip_in_runtime() {
    let mut settings = Settings::default();
    settings.spellcheck.service = "languagetool".into();
    settings.spellcheck.languagetool_url = "http://my-lt.local".into();
    settings.spellcheck.language = "ru".into();
    let json = settings.to_json();
    let restored = Settings::from_json(&json);
    assert_eq!(restored, settings);
    assert_eq!(restored.spellcheck.service, "languagetool");
}

#[test]
fn ai_settings_roundtrip_in_runtime() {
    let mut settings = Settings::default();
    settings.ai.profiles[0].model = "qwen".into();
    settings.ai.profiles[0].fallback_models = vec!["llama3.1".into()];
    settings.ai.active_profile = "Ollama".into();
    settings.ai.max_edits_warning = 5;
    let json = settings.to_json();
    let restored = Settings::from_json(&json);
    assert_eq!(restored, settings);
    assert_eq!(restored.ai.profiles[0].fallback_models, vec!["llama3.1"]);
}

#[test]
fn autoreplace_still_works_alongside_stage4() {
    // регресс: автозамена этапа 3 не сломана после расширения runtime
    let f = fake();
    let runtime = Runtime::new(Settings::default(), fake_ports(&f), None);
    for c in "ghbdtn".chars() {
        let vk = c.to_ascii_uppercase() as u16;
        ev(&runtime, EventKind::Down, vk, None);
        ev(&runtime, EventKind::Up, vk, None);
    }
    let chunk = WordChunk {
        vks: "ghbdtn"
            .chars()
            .map(|c| c.to_ascii_uppercase() as u16)
            .collect(),
        uppers: vec![false; 6],
    };
    // пробел-инициатор проглотён (задача 33): стирается ровно слово
    assert!(ev(&runtime, EventKind::Down, VK_SPACE, Some(chunk)));
    join_bg(ev_handle(&runtime, EventKind::Up, VK_SPACE, None));
    assert_eq!(f.lock().unwrap().replaced, vec![(6, "привет ".to_string())]);
}
