//! Тесты Runtime (этап 3): автозамена по пробелу, горячие клавиши,
//! исключения. Порты подменяются фейками — тесты платформонезависимы.

use pswitcher::core::hotkeys::{
    EventKind, VK_INSERT, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_PAUSE, VK_RCONTROL, VK_SHIFT,
    VK_SPACE,
};
use pswitcher::core::layout::Language;
use pswitcher::core::settings::Settings;
use pswitcher::runtime::{Runtime, RuntimePorts};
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
            Box::new(move |count, text| {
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

/// Печать слова буква за буквой + пробел (как из хука).
fn type_word(_fake: &Fake, runtime: &Runtime, word: &str) {
    for c in word.chars() {
        let vk = c.to_ascii_uppercase() as u16;
        runtime.handle_event(EventKind::Down, vk, false, None);
        runtime.handle_event(EventKind::Up, vk, false, None);
    }
    let vks = word_vks(word);
    runtime.handle_event(EventKind::Down, VK_SPACE, false, Some(&vks));
    runtime.handle_event(EventKind::Up, VK_SPACE, false, None);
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
    // стёрто 7 символов (слово + пробел), напечатано «привет »
    assert_eq!(replaced(&fake), vec![(7, "привет ".to_string())]);
    // раскладка ОС переключена на русский
    assert_eq!(&fake.lock().unwrap().switched_to, &[Language::Ru]);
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
    runtime.handle_event(EventKind::Down, VK_LCONTROL, false, None);
    runtime.handle_event(EventKind::Down, VK_LMENU, false, None);
    runtime.handle_event(EventKind::Down, VK_INSERT, false, None);
    runtime.handle_event(EventKind::Up, VK_INSERT, false, None);
    runtime.handle_event(EventKind::Up, VK_LMENU, false, None);
    runtime.handle_event(EventKind::Up, VK_LCONTROL, false, None);
    assert!(!runtime.settings().autoreplace_enabled);

    type_word(&fake, &runtime, "ghbdtn");
    assert!(replaced(&fake).is_empty());

    // Ctrl+Alt+Insert — включить обратно
    runtime.handle_event(EventKind::Down, VK_LCONTROL, false, None);
    runtime.handle_event(EventKind::Down, VK_LMENU, false, None);
    runtime.handle_event(EventKind::Down, VK_INSERT, false, None);
    runtime.handle_event(EventKind::Up, VK_INSERT, false, None);
    runtime.handle_event(EventKind::Up, VK_LMENU, false, None);
    runtime.handle_event(EventKind::Up, VK_LCONTROL, false, None);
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
    runtime.handle_event(EventKind::Down, VK_PAUSE, false, None);
    // стёрто слово и пробел, напечатано «привет »
    assert_eq!(replaced(&fake), vec![(7, "привет ".to_string())]);
}

#[test]
fn pause_without_word_noop() {
    let fake = fake();
    let runtime = default_runtime(&fake);
    runtime.handle_event(EventKind::Down, VK_PAUSE, false, None);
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

    let vks = word_vks("ghbdtn");
    runtime.handle_event(EventKind::Down, VK_PAUSE, false, Some(&vks));
    fake.lock().unwrap().replaced.clear();
    // второе нажатие Pause: слова больше нет
    runtime.handle_event(EventKind::Down, VK_PAUSE, false, None);
    assert!(replaced(&fake).is_empty());
}

// --- Shift+Pause: конвертация выделения с тогглером ---

#[test]
fn shift_pause_converts_selection_and_back() {
    let fake = fake();
    let runtime = default_runtime(&fake);

    fake.lock().unwrap().copied.push(Some("ghbdtn vbh".into()));
    runtime.handle_event(EventKind::Down, VK_LSHIFT, false, None);
    runtime.handle_event(EventKind::Down, VK_PAUSE, false, None);
    runtime.handle_event(EventKind::Up, VK_PAUSE, false, None);
    runtime.handle_event(EventKind::Up, VK_LSHIFT, false, None);
    assert_eq!(&fake.lock().unwrap().pasted, &["привет мир".to_string()]);

    // повторное Shift+Pause на результате возвращает исходный текст
    fake.lock().unwrap().copied.push(Some("привет мир".into()));
    runtime.handle_event(EventKind::Down, VK_LSHIFT, false, None);
    runtime.handle_event(EventKind::Down, VK_PAUSE, false, None);
    runtime.handle_event(EventKind::Up, VK_PAUSE, false, None);
    runtime.handle_event(EventKind::Up, VK_LSHIFT, false, None);
    assert_eq!(
        &fake.lock().unwrap().pasted,
        &["привет мир".to_string(), "ghbdtn vbh".to_string()]
    );
}

#[test]
fn shift_pause_no_selection_resets_toggler() {
    let fake = fake();
    let runtime = default_runtime(&fake);
    fake.lock().unwrap().copied.push(None);
    runtime.handle_event(EventKind::Down, VK_SHIFT, false, None);
    runtime.handle_event(EventKind::Down, VK_PAUSE, false, None);
    assert!(fake.lock().unwrap().pasted.is_empty());
}

#[test]
fn shift_pause_same_text_no_paste() {
    let fake = fake();
    let runtime = default_runtime(&fake);
    // «123» не меняется конвертацией
    fake.lock().unwrap().copied.push(Some("123".into()));
    runtime.handle_event(EventKind::Down, VK_SHIFT, false, None);
    runtime.handle_event(EventKind::Down, VK_PAUSE, false, None);
    assert!(fake.lock().unwrap().pasted.is_empty());
}

// --- правый Ctrl: переключение раскладки ---

#[test]
fn rcontrol_solo_switches_layout() {
    let fake = fake();
    let runtime = default_runtime(&fake);
    runtime.handle_event(EventKind::Down, VK_RCONTROL, false, None);
    runtime.handle_event(EventKind::Up, VK_RCONTROL, false, None);
    assert_eq!(&fake.lock().unwrap().switched_to, &[Language::Ru]);
}

#[test]
fn rcontrol_with_other_key_not_switches() {
    let fake = fake();
    let runtime = default_runtime(&fake);
    runtime.handle_event(EventKind::Down, VK_RCONTROL, false, None);
    runtime.handle_event(EventKind::Down, 0x25 /* Left */, false, None);
    runtime.handle_event(EventKind::Up, VK_RCONTROL, false, None);
    assert!(fake.lock().unwrap().switched_to.is_empty());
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
    runtime.handle_event(EventKind::Down, VK_RCONTROL, false, None);
    runtime.handle_event(EventKind::Up, VK_RCONTROL, false, None);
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
    runtime.handle_event(EventKind::Down, VK_PAUSE, false, Some(&vks));
    assert!(replaced(&fake).is_empty());
}

#[test]
fn injected_events_ignored() {
    let fake = fake();
    let runtime = default_runtime(&fake);
    runtime.handle_event(EventKind::Down, VK_SPACE, true, Some(&word_vks("ghbdtn")));
    runtime.handle_event(EventKind::Down, VK_PAUSE, true, None);
    assert!(replaced(&fake).is_empty());
}

#[test]
fn autoreplace_ru_to_en() {
    let fake = fake();
    let runtime = default_runtime(&fake);
    fake.lock().unwrap().layout = Some(Language::Ru);
    // «руддщ» набирается физическими клавишами hello в ru-раскладке
    type_word(&fake, &runtime, "hello");
    assert_eq!(replaced(&fake), vec![(6, "hello ".to_string())]);
    assert_eq!(&fake.lock().unwrap().switched_to, &[Language::En]);
}
