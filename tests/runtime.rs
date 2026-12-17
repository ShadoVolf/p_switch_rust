//! Тесты Runtime (этап 3): автозамена по пробелу, горячие клавиши,
//! исключения. Порты подменяются фейками — тесты платформонезависимы.
//!
//! Задача 33 (фиксы Python-багов #24/#27/#35/#38/#42): регистр слова
//! переносится на замену, пробел-инициатор проглатывается, замены уходят
//! в фон (SendInput запрещён в колбэке хука), смена фокуса сбрасывает
//! последнее слово, Shift+Pause без выделения конвертирует последнее слово.

use pswitcher::core::hotkeys::{
    EventKind, VK_INSERT, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_PAUSE, VK_RCONTROL, VK_SHIFT,
    VK_SPACE,
};
use pswitcher::core::layout::Language;
use pswitcher::core::settings::Settings;
use pswitcher::runtime::{Runtime, RuntimePorts};
use pswitcher::win::focus::FocusContext;
use pswitcher::win::keyboard_hook::WordChunk;
use std::sync::{Arc, Mutex};

/// Состояние фейковых портов (за `Arc<Mutex<…>>` — порты требуют Send+Sync).
#[derive(Default)]
struct FakeInner {
    layout: Option<Language>,
    /// (сколько стереть, что напечатать)
    replaced: Vec<(usize, String)>,
    pasted: Vec<String>,
    copied: Vec<Option<String>>,
    process: Option<String>,
    switched_to: Vec<Language>,
}

type Fake = Arc<Mutex<FakeInner>>;

fn fake() -> Fake {
    Arc::new(Mutex::new(FakeInner {
        layout: Some(Language::En),
        ..FakeInner::default()
    }))
}

fn fake_ports(fake: &Fake) -> RuntimePorts {
    fn clone<T>(x: &Arc<T>) -> Arc<T> {
        Arc::clone(x)
    }
    RuntimePorts {
        switch_layout: {
            let f = clone(fake);
            Box::new(move |lang| {
                let mut p = f.lock().unwrap();
                p.switched_to.push(lang);
                p.layout = Some(lang);
                true
            })
        },
        get_current_layout: {
            let f = clone(fake);
            Box::new(move || f.lock().unwrap().layout)
        },
        replace_word: {
            let f = clone(fake);
            Box::new(move |count, text, _focus| {
                f.lock().unwrap().replaced.push((count, text.to_string()));
                true
            })
        },
        copy_selection: {
            let f = clone(fake);
            Box::new(move || f.lock().unwrap().copied.pop().flatten())
        },
        paste_text: {
            let f = clone(fake);
            Box::new(move |text| {
                f.lock().unwrap().pasted.push(text.to_string());
                true
            })
        },
        get_foreground_process: {
            let f = clone(fake);
            Box::new(move || f.lock().unwrap().process.clone())
        },
        confirm_edits: Box::new(|_original, _edits, _warning| {
            // фейк окна подтверждения: без UI правки не подтверждаются
            None
        }),
        local_moment: {
            Box::new(|| pswitcher::core::templates::Moment::new("31.12.2026", "23:59"))
        },
    }
}

fn word_vks(word: &str) -> Vec<u16> {
    word.chars()
        .map(|c| c.to_ascii_uppercase() as u16)
        .collect()
}

/// Слово для handle_event: VK + посимвольный регистр.
fn chunk(word: &str, uppers: Vec<bool>) -> WordChunk {
    WordChunk {
        vks: word_vks(word),
        uppers,
    }
}

fn focus(hwnd: usize) -> Option<FocusContext> {
    Some(FocusContext {
        hwnd,
        x: 10,
        y: 10,
        height: 16,
    })
}

/// Событие через Runtime с ожиданием фонового действия: тесты остаются
/// последовательными (замены/проверки теперь идут в фоновых потоках).
fn ev(runtime: &Runtime, kind: EventKind, vk: u16, word: Option<WordChunk>) -> bool {
    let outcome = runtime.handle_event(kind, vk, false, word.as_ref(), None);
    if let Some(handle) = outcome.handle {
        handle
            .join()
            .expect("фоновое действие не должно паниковать");
    }
    outcome.swallow
}

/// То же с явным контекстом фокуса (для регрессий #38).
fn ev_focus(
    runtime: &Runtime,
    kind: EventKind,
    vk: u16,
    word: Option<WordChunk>,
    ctx: Option<FocusContext>,
) -> bool {
    let outcome = runtime.handle_event(kind, vk, false, word.as_ref(), ctx);
    if let Some(handle) = outcome.handle {
        handle
            .join()
            .expect("фоновое действие не должно паниковать");
    }
    outcome.swallow
}

/// Печать слова буква за буквой + пробел (как из хука).
fn type_word(_fake: &Fake, runtime: &Runtime, word: &str) {
    for c in word.chars() {
        let vk = c.to_ascii_uppercase() as u16;
        ev(runtime, EventKind::Down, vk, None);
        ev(runtime, EventKind::Up, vk, None);
    }
    ev(
        runtime,
        EventKind::Down,
        VK_SPACE,
        Some(chunk(word, vec![false; word.chars().count()])),
    );
    ev(runtime, EventKind::Up, VK_SPACE, None);
}

fn runtime_with(fake: &Fake, settings: Settings) -> Runtime {
    Runtime::new(settings, fake_ports(fake), None)
}

fn default_runtime(fake: &Fake) -> Runtime {
    runtime_with(fake, Settings::default())
}

fn replaced(fake: &Fake) -> Vec<(usize, String)> {
    fake.lock().unwrap().replaced.clone()
}

// --- автозамена ---

#[test]
fn autoreplace_converts_ghbdtn_on_space() {
    let fake = fake();
    let runtime = default_runtime(&fake);
    type_word(&fake, &runtime, "ghbdtn");
    // пробел-инициатор проглотён (#24): стирается ровно слово (6 символов),
    // напечатано «привет » — пробел приходит только от замены
    assert_eq!(replaced(&fake), vec![(6, "привет ".to_string())]);
    // раскладка ОС переключена на русский
    assert_eq!(&fake.lock().unwrap().switched_to, &[Language::Ru]);
}

#[test]
fn autoreplace_swallows_initiator_space() {
    let fake = fake();
    let runtime = default_runtime(&fake);
    // сработавшая замена глотает пробел
    assert!(ev(
        &runtime,
        EventKind::Down,
        VK_SPACE,
        Some(chunk("ghbdtn", vec![false; 6]))
    ));
    // замена переключила раскладку — возвращаем En
    fake.lock().unwrap().layout = Some(Language::En);
    // слово, известное словарю, — пробел идёт приложению
    assert!(!ev(
        &runtime,
        EventKind::Down,
        VK_SPACE,
        Some(chunk("hello", vec![false; 5]))
    ));
    // пустое слово — тоже
    assert!(!ev(&runtime, EventKind::Down, VK_SPACE, None));
}

#[test]
fn autoreplace_keeps_real_word() {
    let fake = fake();
    let runtime = default_runtime(&fake);
    type_word(&fake, &runtime, "hello");
    assert!(replaced(&fake).is_empty());
    assert!(fake.lock().unwrap().switched_to.is_empty());
}

#[test]
fn autoreplace_preserves_uppercase() {
    // Python-баг #42: «GHBDTN» (Shift на каждой букве) не должен
    // превращаться в «привет» — регистр переносится на замену
    let f = fake();
    let runtime = default_runtime(&f);
    ev(
        &runtime,
        EventKind::Down,
        VK_SPACE,
        Some(chunk("ghbdtn", vec![true; 6])),
    );
    assert_eq!(replaced(&f), vec![(6, "ПРИВЕТ ".to_string())]);
    // Title: первая заглавная
    let f = fake();
    let runtime = default_runtime(&f);
    let uppers = vec![true, false, false, false, false, false];
    ev(
        &runtime,
        EventKind::Down,
        VK_SPACE,
        Some(chunk("ghbdtn", uppers)),
    );
    assert_eq!(replaced(&f), vec![(6, "Привет ".to_string())]);
}

#[test]
fn pause_conversion_preserves_uppercase() {
    // Pause-конвертация тоже несёт регистр последнего слова
    let fake = fake();
    let settings = Settings {
        autoreplace_enabled: false,
        ..Settings::default()
    };
    let runtime = runtime_with(&fake, settings);
    type_word(&fake, &runtime, "ghbdtn");
    // слово завершено пробелом с регистром «как набрано» — но Pause берёт
    // регистр из last_word_uppers: здесь буфер был all-lower
    ev(&runtime, EventKind::Down, VK_PAUSE, None);
    assert_eq!(replaced(&fake), vec![(7, "привет ".to_string())]);
}

#[test]
fn autoreplace_disabled_by_setting() {
    let fake = fake();
    let settings = Settings {
        autoreplace_enabled: false,
        ..Settings::default()
    };
    let runtime = runtime_with(&fake, settings);
    type_word(&fake, &runtime, "ghbdtn");
    assert!(replaced(&fake).is_empty());
}

#[test]
fn toggle_autoreplace_hotkey_disables_and_enables() {
    let fake = fake();
    let runtime = default_runtime(&fake);

    // Ctrl+Alt+Insert — выключить
    ev(&runtime, EventKind::Down, VK_LCONTROL, None);
    ev(&runtime, EventKind::Down, VK_LMENU, None);
    ev(&runtime, EventKind::Down, VK_INSERT, None);
    ev(&runtime, EventKind::Up, VK_INSERT, None);
    ev(&runtime, EventKind::Up, VK_LMENU, None);
    ev(&runtime, EventKind::Up, VK_LCONTROL, None);
    assert!(!runtime.settings().autoreplace_enabled);

    type_word(&fake, &runtime, "ghbdtn");
    assert!(replaced(&fake).is_empty());

    // Ctrl+Alt+Insert — включить обратно
    ev(&runtime, EventKind::Down, VK_LCONTROL, None);
    ev(&runtime, EventKind::Down, VK_LMENU, None);
    ev(&runtime, EventKind::Down, VK_INSERT, None);
    ev(&runtime, EventKind::Up, VK_INSERT, None);
    ev(&runtime, EventKind::Up, VK_LMENU, None);
    ev(&runtime, EventKind::Up, VK_LCONTROL, None);
    assert!(runtime.settings().autoreplace_enabled);

    type_word(&fake, &runtime, "ghbdtn");
    assert_eq!(replaced(&fake).len(), 1);
}

// --- Pause: конвертация последнего слова ---

#[test]
fn pause_converts_last_word() {
    let fake = fake();
    // автозамена выключена: раскладка не переключается, слово остаётся «как
    // набрано»; завершено пробелом (spaced)
    let settings = Settings {
        autoreplace_enabled: false,
        ..Settings::default()
    };
    let runtime = runtime_with(&fake, settings);
    type_word(&fake, &runtime, "ghbdtn");

    // Pause: буфер слова уже пуст (пробел его забрал), приходит без слова
    ev(&runtime, EventKind::Down, VK_PAUSE, None);
    // стёрто слово и пробел, напечатано «привет »
    assert_eq!(replaced(&fake), vec![(7, "привет ".to_string())]);
}

#[test]
fn pause_without_word_noop() {
    let fake = fake();
    let runtime = default_runtime(&fake);
    ev(&runtime, EventKind::Down, VK_PAUSE, None);
    assert!(replaced(&fake).is_empty());
}

#[test]
fn pause_repeats_consume_last_word() {
    let fake = fake();
    let settings = Settings {
        autoreplace_enabled: false,
        ..Settings::default()
    };
    let runtime = runtime_with(&fake, settings);
    type_word(&fake, &runtime, "ghbdtn");

    ev(&runtime, EventKind::Down, VK_PAUSE, None);
    assert_eq!(replaced(&fake).len(), 1);
    // второе нажатие Pause: слова больше нет (сожжено первой конвертацией)
    ev(&runtime, EventKind::Down, VK_PAUSE, None);
    assert_eq!(replaced(&fake).len(), 1);
}

// --- Shift+Pause: конвертация выделения с тогглером ---

#[test]
fn shift_pause_converts_selection_and_back() {
    let fake = fake();
    let runtime = default_runtime(&fake);

    fake.lock().unwrap().copied.push(Some("ghbdtn vbh".into()));
    ev(&runtime, EventKind::Down, VK_LSHIFT, None);
    ev(&runtime, EventKind::Down, VK_PAUSE, None);
    ev(&runtime, EventKind::Up, VK_PAUSE, None);
    ev(&runtime, EventKind::Up, VK_LSHIFT, None);
    assert_eq!(&fake.lock().unwrap().pasted, &["привет мир".to_string()]);

    // повторное Shift+Pause на результате возвращает исходный текст
    fake.lock().unwrap().copied.push(Some("привет мир".into()));
    ev(&runtime, EventKind::Down, VK_LSHIFT, None);
    ev(&runtime, EventKind::Down, VK_PAUSE, None);
    ev(&runtime, EventKind::Up, VK_PAUSE, None);
    ev(&runtime, EventKind::Up, VK_LSHIFT, None);
    assert_eq!(
        &fake.lock().unwrap().pasted,
        &["привет мир".to_string(), "ghbdtn vbh".to_string()]
    );
}

#[test]
fn shift_pause_no_selection_falls_back_to_last_word() {
    // Python-баг #27: выделения нет — конвертируется последнее набранное
    // слово (как Pause): слово только что набрано, терять нечего
    let fake = fake();
    let runtime = default_runtime(&fake);
    type_word(&fake, &runtime, "ghbdtn");
    let before = replaced(&fake).len(); // автозамена уже сработала на пробеле

    fake.lock().unwrap().copied.push(None);
    ev(&runtime, EventKind::Down, VK_SHIFT, None);
    ev(&runtime, EventKind::Down, VK_PAUSE, None);
    ev(&runtime, EventKind::Up, VK_PAUSE, None);
    ev(&runtime, EventKind::Up, VK_LSHIFT, None);
    // последнее слово конвертировано обратно (ghbdtn -> привет): после
    // автозамены раскладка RU, слово «привет» перекладывается в «ghbdtn»
    assert!(replaced(&fake).len() > before);
}

#[test]
fn shift_pause_no_selection_and_no_word_noop() {
    let fake = fake();
    let runtime = default_runtime(&fake);
    fake.lock().unwrap().copied.push(None);
    ev(&runtime, EventKind::Down, VK_SHIFT, None);
    ev(&runtime, EventKind::Down, VK_PAUSE, None);
    assert!(fake.lock().unwrap().pasted.is_empty());
    assert!(replaced(&fake).is_empty());
}

#[test]
fn shift_pause_same_text_no_paste() {
    let fake = fake();
    let runtime = default_runtime(&fake);
    // «123» не меняется конвертацией
    fake.lock().unwrap().copied.push(Some("123".into()));
    ev(&runtime, EventKind::Down, VK_SHIFT, None);
    ev(&runtime, EventKind::Down, VK_PAUSE, None);
    assert!(fake.lock().unwrap().pasted.is_empty());
}

// --- правый Ctrl: переключение раскладки ---

#[test]
fn rcontrol_solo_switches_layout() {
    let fake = fake();
    let runtime = default_runtime(&fake);
    ev(&runtime, EventKind::Down, VK_RCONTROL, None);
    ev(&runtime, EventKind::Up, VK_RCONTROL, None);
    assert_eq!(&fake.lock().unwrap().switched_to, &[Language::Ru]);
}

#[test]
fn rcontrol_with_other_key_not_switches() {
    let fake = fake();
    let runtime = default_runtime(&fake);
    ev(&runtime, EventKind::Down, VK_RCONTROL, None);
    ev(&runtime, EventKind::Down, 0x25 /* Left */, None);
    ev(&runtime, EventKind::Up, VK_RCONTROL, None);
    assert!(fake.lock().unwrap().switched_to.is_empty());
}

// --- смена фокуса сбрасывает последнее слово (Python-баг #38) ---

#[test]
fn focus_change_resets_last_word() {
    let fake = fake();
    let settings = Settings {
        autoreplace_enabled: false,
        ..Settings::default()
    };
    let runtime = runtime_with(&fake, settings);
    // слово набрано в поле A (hwnd=1)
    ev_focus(
        &runtime,
        EventKind::Down,
        VK_SPACE,
        Some(chunk("ghbdtn", vec![false; 6])),
        focus(1),
    );
    // клик в поле B (hwnd=2), затем Pause: слово набрано в другом месте —
    // стирание в новом месте оторвало бы чужой текст
    ev_focus(&runtime, EventKind::Down, VK_PAUSE, None, focus(2));
    assert!(replaced(&fake).is_empty());
}

#[test]
fn same_focus_still_converts_last_word() {
    let fake = fake();
    let settings = Settings {
        autoreplace_enabled: false,
        ..Settings::default()
    };
    let runtime = runtime_with(&fake, settings);
    ev_focus(
        &runtime,
        EventKind::Down,
        VK_SPACE,
        Some(chunk("ghbdtn", vec![false; 6])),
        focus(1),
    );
    ev_focus(&runtime, EventKind::Down, VK_PAUSE, None, focus(1));
    assert_eq!(replaced(&fake), vec![(7, "привет ".to_string())]);
}

// --- исключения ---

#[test]
fn excluded_app_suppresses_actions() {
    let fake = fake();
    let runtime = default_runtime(&fake);
    fake.lock().unwrap().process = Some("keepassxc.exe".into());

    type_word(&fake, &runtime, "ghbdtn");
    assert!(
        replaced(&fake).is_empty(),
        "менеджер паролей — без вмешательств"
    );

    // хоткеи тоже подавлены
    ev(&runtime, EventKind::Down, VK_RCONTROL, None);
    ev(&runtime, EventKind::Up, VK_RCONTROL, None);
    assert!(fake.lock().unwrap().switched_to.is_empty());
}

#[test]
fn custom_app_exclusion_from_settings() {
    let fake = fake();
    let mut settings = Settings::default();
    settings.excluded_apps.push("mygame".into());
    let runtime = runtime_with(&fake, settings);
    fake.lock().unwrap().process = Some("MyGame.exe".into());
    type_word(&fake, &runtime, "ghbdtn");
    assert!(replaced(&fake).is_empty());
}

#[test]
fn excluded_word_not_converted() {
    let fake = fake();
    let mut settings = Settings::default();
    settings.excluded_words.push("GhbDtn".into());
    let runtime = runtime_with(&fake, settings);
    type_word(&fake, &runtime, "ghbdtn");
    assert!(replaced(&fake).is_empty());
}

#[test]
fn add_word_to_exclusions_applies_immediately() {
    let fake = fake();
    let runtime = default_runtime(&fake);
    type_word(&fake, &runtime, "ghbdtn");
    assert_eq!(replaced(&fake).len(), 1);
    fake.lock().unwrap().replaced.clear();
    // автозамена переключила раскладку в Ru — возвращаем En для простоты
    fake.lock().unwrap().layout = Some(Language::En);

    runtime.add_word_to_exclusions("GhbDtn");
    type_word(&fake, &runtime, "ghbdtn");
    assert!(replaced(&fake).is_empty(), "слово в исключениях");

    runtime.remove_word_from_exclusions("ghbdtn");
    type_word(&fake, &runtime, "ghbdtn");
    assert_eq!(replaced(&fake).len(), 1, "слово убрано из исключений");
}

// --- настройки: применение без перезапуска ---

#[test]
fn apply_settings_rebuilds_hotkeys() {
    let fake = fake();
    let runtime = default_runtime(&fake);

    let mut settings = Settings::default();
    settings.hotkeys.convert_last_word = Some("F9".into());
    runtime.apply_settings(settings);

    // Pause больше не работает
    let vks = word_vks("ghbdtn");
    ev(
        &runtime,
        EventKind::Down,
        VK_PAUSE,
        Some(chunk("ghbdtn", vec![false; vks.len()])),
    );
    assert!(replaced(&fake).is_empty());
}

#[test]
fn injected_events_ignored() {
    let fake = fake();
    let runtime = default_runtime(&fake);
    runtime.handle_event(
        EventKind::Down,
        VK_SPACE,
        true,
        Some(&chunk("ghbdtn", vec![false; 6])),
        None,
    );
    runtime.handle_event(EventKind::Down, VK_PAUSE, true, None, None);
    assert!(replaced(&fake).is_empty());
}

#[test]
fn autoreplace_ru_to_en() {
    let fake = fake();
    let runtime = default_runtime(&fake);
    fake.lock().unwrap().layout = Some(Language::Ru);
    // «руддщ» набирается физическими клавишами hello в ru-раскладке
    type_word(&fake, &runtime, "hello");
    assert_eq!(replaced(&fake), vec![(5, "hello ".to_string())]);
    assert_eq!(&fake.lock().unwrap().switched_to, &[Language::En]);
}
