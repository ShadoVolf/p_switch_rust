//! `pswitch` — диагностический CLI ядра pswitcher: раскладка, детектор,
//! текстовые операции. Работает на любой платформе.

use pswitcher::core::detector::{Decision, Detector, DetectorConfig};
use pswitcher::core::layout::{Language, convert};
use pswitcher::core::textops::{
    CaseMode, TranslitDirection, apply_edits, change_case, compute_edits, layout_convert_auto,
    transliterate,
};

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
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
        print_usage();
        return Ok(());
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
            println!("convert: {word} → {converted}");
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
        return Err("укажите ОРИГИНАЛ и ИСПРАВЛЕННЫЙ (каждый — в кавычках)".into());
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
            "{}. [{}..{}] {:?} → {:?}",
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
/// ошибке). Работает до Ctrl+C.
fn cmd_run(args: &[String]) -> Result<(), String> {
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
    println!("pswitch: запущено (Ctrl+C — выход)");
    loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}

fn usage_text() -> String {
    format!(
        "pswitch {} — ядро P_Switcher (Rust): раскладка, детектор, текстовые операции\n\
         \n\
         Использование: pswitch <КОМАНДА> [АРГУМЕНТЫ]\n\
         \n\
         Команды:\n\
         \x20 convert <ТЕКСТ> [--to en|ru]     Переложить в другую раскладку (авто по алфавиту)\n\
         \x20 detect <СЛОВО> [--lang en|ru]     Решение детектора: keep/convert\n\
         \x20 case <РЕЖИМ> <ТЕКСТ>              Регистр: upper|lower|sentence|title|invert\n\
         \x20 translit <ТЕКСТ> [--to en|ru]     Транслит ГОСТ 7.79-2000 (система Б)\n\
         \x20 diff <ОРИГИНАЛ> <ИСПРАВЛЕННЫЙ>    Пословный дифф правок\n\
         \x20 run [--default-settings]          Запустить приложение (только Windows)\n\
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
