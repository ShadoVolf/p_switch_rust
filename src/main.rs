//! `pswitch` — диагностический CLI ядра pswitcher: раскладка, детектор,
//! текстовые операции. Работает на любой платформе.

// В release-сборке на Windows — GUI-подсистема: никакого консольного окна при
// старте exe (раньше оно появлялось рядом с треем, т.к. бинарник был консольным,
// а запуск без аргументов стал открывать GUI). CLI-команды не теряют вывод:
// console::init_console прицепляется к консоли родительского терминала
// (AttachConsole), а в GUI-режиме отсутствующие std-хэндлы подменяются на NUL,
// чтобы журнал/обработчики ошибок не паниковали на печати. В debug-сборке
// консольная подсистема сохраняется — диагностика разработчика как раньше.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use pswitcher::core::detector::{Decision, Detector, DetectorConfig};
use pswitcher::core::layout::{Language, convert};
use pswitcher::core::textops::{
    CaseMode, TranslitDirection, apply_edits, change_case, compute_edits, layout_convert_auto,
    transliterate,
};

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // До любой печати: GUI-запуск — тишина (std → NUL), CLI-запуск — вывод
    // в терминал (attach к консоли родителя). Безопасность потоков печати:
    // Rust лениво кэширует хэндл при первом println!/eprintln!.
    #[cfg(windows)]
    pswitcher::win::console::init_console(&args);
    match run(&args) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("pswitch: {err}");
            eprint_usage();
            std::process::ExitCode::from(2)
        }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let Some(cmd) = args.first() else {
        #[cfg(windows)]
        {
            return cmd_run(&[]);
        }
        #[cfg(not(windows))]
        {
            print_usage();
            return Ok(());
        }
    };
    let rest = &args[1..];
    match cmd.as_str() {
        "convert" => cmd_convert(rest),
        "detect" => cmd_detect(rest),
        "case" => cmd_case(rest),
        "translit" => cmd_translit(rest),
        "diff" => cmd_diff(rest),
        "run" => cmd_run(rest),
        "help" | "--help" | "-h" => {
            print_usage();
            Ok(())
        }
        "version" | "--version" | "-V" => {
            println!("pswitch {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        other => Err(format!("неизвестная команда: {other}")),
    }
}

/// Разделить аргументы на позиционные и значение флага (`--to`, `--lang`).
fn positional<'a>(
    args: &'a [String],
    flag: &str,
) -> Result<(Vec<&'a str>, Option<String>), String> {
    let mut pos = Vec::new();
    let mut value = None;
    let mut i = 0;
    while i < args.len() {
        if args[i] == flag {
            if i + 1 >= args.len() {
                return Err(format!("флаг {flag} требует значение (en|ru)"));
            }
            if value.is_some() {
                return Err(format!("флаг {flag} указан дважды"));
            }
            value = Some(args[i + 1].clone());
            i += 2;
        } else {
            pos.push(args[i].as_str());
            i += 1;
        }
    }
    Ok((pos, value))
}

/// Язык по преобладанию алфавита (для `--to`/`--lang` по умолчанию).
fn script_language(text: &str) -> Language {
    let ru = text
        .chars()
        .filter(|c| matches!(c, 'а'..='я' | 'ё' | 'А'..='Я' | 'Ё'))
        .count();
    let en = text.chars().filter(|c| c.is_ascii_alphabetic()).count();
    if ru >= en { Language::Ru } else { Language::En }
}

fn cmd_convert(args: &[String]) -> Result<(), String> {
    let (pos, to) = positional(args, "--to")?;
    let text = pos.join(" ");
    if text.is_empty() {
        return Err("укажите ТЕКСТ".into());
    }
    let Some(target) = to else {
        println!("{}", layout_convert_auto(&text));
        return Ok(());
    };
    let target = Language::parse(&target).ok_or("неверное значение --to (en|ru)")?;
    let source = script_language(&text);
    if source == target {
        println!("{text}");
    } else {
        println!("{}", convert(&text, source, target));
    }
    Ok(())
}

fn cmd_detect(args: &[String]) -> Result<(), String> {
    let (pos, lang) = positional(args, "--lang")?;
    let word = pos.join(" ");
    if word.is_empty() {
        return Err("укажите СЛОВО".into());
    }
    let current = match lang.as_deref() {
        None => script_language(&word),
        Some(s) => Language::parse(s).ok_or("неверное значение --lang (en|ru)")?,
    };
    let detector = Detector::with_bundled(DetectorConfig::default());
    match detector.decide(&word, current) {
        Decision::Keep => println!("keep: {word}"),
        Decision::Convert => {
            let converted = convert(&word, current, current.other());
            println!("convert: {word} -> {converted}");
        }
    }
    Ok(())
}

fn cmd_case(args: &[String]) -> Result<(), String> {
    let Some(mode_s) = args.first() else {
        return Err("укажите режим: upper|lower|sentence|title|invert".into());
    };
    let mode =
        CaseMode::parse(mode_s).ok_or_else(|| format!("неизвестный режим регистра: {mode_s}"))?;
    let text = args[1..].join(" ");
    if text.is_empty() {
        return Err("укажите ТЕКСТ".into());
    }
    println!("{}", change_case(&text, mode));
    Ok(())
}

fn cmd_translit(args: &[String]) -> Result<(), String> {
    let (pos, to) = positional(args, "--to")?;
    let text = pos.join(" ");
    if text.is_empty() {
        return Err("укажите ТЕКСТ".into());
    }
    let direction = match to.as_deref() {
        None => TranslitDirection::Auto,
        Some(s) => TranslitDirection::parse(s).ok_or("неверное значение --to (en|ru)")?,
    };
    println!("{}", transliterate(&text, direction));
    Ok(())
}

fn cmd_diff(args: &[String]) -> Result<(), String> {
    let Some(original) = args.first() else {
        return Err("укажите ОРИГИНАЛ и ИСПРАВЛЕННЫЙ (каждый - в кавычках)".into());
    };
    let corrected = args[1..].join(" ");
    if corrected.is_empty() {
        return Err("укажите ИСПРАВЛЕННЫЙ текст".into());
    }
    let edits = compute_edits(original, &corrected);
    if edits.is_empty() {
        println!("правок нет: тексты совпадают");
        return Ok(());
    }
    for (i, edit) in edits.iter().enumerate() {
        println!(
            "{}. [{}..{}] {:?} -> {:?}",
            i + 1,
            edit.start,
            edit.end,
            edit.original,
            edit.replacement
        );
    }
    println!(
        "результат применения всех правок: {}",
        apply_edits(original, &edits)
    );
    Ok(())
}

/// Запустить приложение: хук клавиатуры + автозамена + горячие клавиши.
///
/// Только Windows (на других платформах хук запустить нельзя — сообщение об
/// ошибке). Работает до выхода из трея или Ctrl+C. `--no-ui` — консольный
/// режим без трея (правки применяются без окна подтверждения).
fn cmd_run(args: &[String]) -> Result<(), String> {
    #[cfg(not(windows))]
    {
        let _ = args;
        Err("хук клавиатуры доступен только на Windows".into())
    }
    #[cfg(windows)]
    {
        use std::sync::Arc;

        // журнал дублируется в файл (%APPDATA%\P_Switcher\pswitch.log):
        // в GUI-режиме stderr — NUL, без файла падения/отмены замен и
        // проблемы окон не диагностировать (содержимое текстов не пишется)
        let mut log_path = pswitcher::core::settings::default_settings_path();
        log_path.set_file_name("pswitch.log");
        if let Err(err) = pswitcher::core::logging::global().to_file(&log_path) {
            eprintln!("pswitcher: файл журнала недоступен: {err}");
        }

        let no_ui = args.iter().any(|a| a == "--no-ui");
        let settings_path = if args.iter().any(|a| a == "--default-settings") {
            None // не сохранять ничего на диск
        } else {
            Some(pswitcher::core::settings::default_settings_path())
        };
        let settings = match &settings_path {
            Some(path) => pswitcher::core::settings::Settings::load(path),
            None => pswitcher::core::settings::Settings::default(),
        };
        let mut runtime = pswitcher::runtime::Runtime::new(
            settings,
            pswitcher::runtime::RuntimePorts::default_windows(),
            settings_path,
        );
        runtime.start().map_err(|e| e.to_string())?;
        if no_ui {
            println!("pswitch: запущено (Ctrl+C - выход, без UI)");
            loop {
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
        }
        // UI (этап 5): трей + опрос буфера обмена; правки — через окно
        // подтверждения, авто-применение выключаем
        pswitcher::runtime::set_ui_fallback(false);
        println!("pswitch: запущено (трей; пункт \"Выход\" в меню - остановка)");

        // Трей за Arc: поток опроса буфера обращается к нему параллельно
        // циклу трея; трей крутится в главном потоке. Поток опроса держит
        // только Weak: главный Arc освобождается на выходе без try_unwrap
        // (раньше try_unwrap падал: поток опроса держал свою Arc вечно).
        let runtime = Arc::new(runtime);

        // --- опрос буфера обмена (история копирований) ---
        {
            let runtime = Arc::downgrade(&runtime);
            std::thread::Builder::new()
                .name("pswitch-clipboard-poll".into())
                .spawn(move || {
                    loop {
                        // Weak: когда главный Arc освобождён (выход), поток
                        // завершается сам и не держит Runtime
                        let Some(runtime) = runtime.upgrade() else {
                            break;
                        };
                        let ms = runtime.settings().clipboard.poll_interval_ms;
                        if runtime.settings().clipboard.history_enabled {
                            runtime.record_clipboard();
                        }
                        drop(runtime);
                        std::thread::sleep(std::time::Duration::from_millis(u64::from(
                            ms.max(250),
                        )));
                    }
                })
                .map_err(|e| e.to_string())?;
        }

        // --- трей: message loop в главном потоке, до «Выход» ---
        let sources = pswitcher::win::tray::TraySources {
            layout: {
                let r = Arc::clone(&runtime);
                Box::new(move || r.current_layout())
            },
            enabled: {
                let r = Arc::clone(&runtime);
                Box::new(move || r.settings().autoreplace_enabled)
            },
            settings: {
                let r = Arc::clone(&runtime);
                Box::new(move || r.settings())
            },
            last_word: {
                let r = Arc::clone(&runtime);
                Box::new(move || r.last_word())
            },
            action: {
                let r = Arc::clone(&runtime);
                Box::new(move |action: &str| tray_action(&r, action))
            },
        };
        let _quit = pswitcher::win::tray::Tray::run(sources, 700);

        // аккуратная остановка: снять хук и отпустить значок; фоновые потоки
        // (опрос буфера, отложенные проверки) завершаются сами при выходе
        // процесса — Runtime::stop больше не требует владения (задача 30)
        runtime.stop();
        println!("pswitch: остановлено");
        Ok(())
    }
}

/// Действия меню трея (только Windows).
#[cfg(windows)]
fn tray_action(runtime: &std::sync::Arc<pswitcher::runtime::Runtime>, action: &str) {
    match action {
        "tray:toggle_autoreplace" => {
            let mut settings = runtime.settings();
            settings.autoreplace_enabled = !settings.autoreplace_enabled;
            runtime.apply_settings(settings);
        }
        "tray:exclude_word" => {
            if let Some(word) = runtime.last_word() {
                runtime.add_word_to_exclusions(&word);
            }
        }
        "tray:settings" => {
            // окно настроек (задача 16) — в выделенном потоке: трей не блокируется,
            // применяем изменённые настройки после «Сохранить» (задача 29)
            let runtime = std::sync::Arc::clone(runtime);
            let _opened = pswitcher::win::dialogs::edit_settings_detached(
                &runtime.settings(),
                move |new_settings| runtime.apply_settings(new_settings),
            );
            // повторный клик, пока окно открыто, игнорируется
        }
        "tray:clipboard" => {
            // окно буфера обмена и шаблонов (задача 18) — в выделенном потоке;
            // Arc держит Runtime живым на время работы окна (задача 29)
            let _opened =
                pswitcher::win::dialogs::clipboard_window_detached(std::sync::Arc::clone(runtime));
        }
        // действия ядра (как хоткеи): конвертация, смена раскладки, проверки
        _ => {
            runtime.fire_action(action);
        }
    }
}

fn usage_text() -> String {
    format!(
        "pswitch {} - ядро P_Switcher (Rust): раскладка, детектор, текстовые операции\n\
         \n\
         Использование: pswitch <КОМАНДА> [АРГУМЕНТЫ]\n\
         \n\
         Команды:\n\
         \x20 convert <ТЕКСТ> [--to en|ru]     Переложить в другую раскладку (авто по алфавиту)\n\
         \x20 detect <СЛОВО> [--lang en|ru]     Решение детектора: keep/convert\n\
         \x20 case <РЕЖИМ> <ТЕКСТ>              Регистр: upper|lower|sentence|title|invert\n\
         \x20 translit <ТЕКСТ> [--to en|ru]     Транслит ГОСТ 7.79-2000 (система Б)\n\
         \x20 diff <ОРИГИНАЛ> <ИСПРАВЛЕННЫЙ>    Пословный дифф правок\n\
         \x20 run [--no-ui] [--default-settings]   Запустить приложение (только Windows);\
         без --no-ui - трей-UI
         \x20 help | version                    Справка | версия\n",
        env!("CARGO_PKG_VERSION")
    )
}

fn print_usage() {
    print!("{}", usage_text());
}

fn eprint_usage() {
    eprint!("{}", usage_text());
}
