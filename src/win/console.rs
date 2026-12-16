//! Консоль и подсистема Windows (этап надёжности): релизный `pswitch.exe`
//! собирается как GUI-приложение (`windows_subsystem = "windows"`) и не
//! открывает чёрное консольное окно при старте из Проводника; CLI-команды
//! (`convert`, `detect`, `run --no-ui`, …) прицепляются к консоли родительского
//! терминала, чтобы печатать диагностику как раньше.
//!
//! Почему это нужно: бинарник «консольной» подсистемы при запуске из Проводника
//! всегда создаёт консольное окно. После перехода на запуск GUI по умолчанию
//! (`pswitch` без аргументов) это окно стало висеть рядом с треем. Переключение
//! подсистемы убирает окно, но лишает CLI stdout/stderr — их восстанавливает
//! [`attach_parent_console`]; а в GUI-режиме отсутствующие хэндлы подменяются
//! на `\\.\NUL` ([`redirect_missing_std_handles`]), чтобы `println!`/`eprintln!`
//! из журнала и обработчиков ошибок (клипборд, хук, настройки) не паниковали
//! на записи в несуществующий поток.
//!
//! Всё — `#[cfg(windows)]`: модуль подключён только в win-слое.

use crate::win::ffi::*;

/// Настроить потоки под тип запуска. Вызывается первым делом в `main` до
/// любой печати (Rust лениво берёт `GetStdHandle` при первом использовании).
///
/// - GUI-запуск (без аргументов или `run` без `--no-ui`): консоль не нужна,
///   отсутствующие хэндлы подменяются на NUL;
/// - CLI-запуск: прицепиться к консоли родителя (терминала) — вывод виден.
pub fn init_console(args: &[String]) {
    if !is_gui_invocation(args) {
        attach_parent_console();
    }
    redirect_missing_std_handles();
}

/// GUI-запуск? Запуск без аргументов или `run` без `--no-ui` — режим трея.
pub fn is_gui_invocation(args: &[String]) -> bool {
    if args.is_empty() {
        return true;
    }
    if args.first().map(String::as_str) == Some("run") {
        return !args.iter().any(|a| a == "--no-ui");
    }
    false
}

/// CLI-режим GUI-подсистемы: прицепиться к консоли родительского процесса
/// (терминала, из которого запущена команда) и подключить к ней stdout/stderr
/// (`CONOUT$`) и stdin (`CONIN$`).
///
/// При запуске из Проводника родитель без консоли — `AttachConsole` вернёт
/// ошибку, остаёмся в тихом режиме (хэндлы подменит
/// [`redirect_missing_std_handles`]).
pub fn attach_parent_console() {
    unsafe {
        if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
            return;
        }
        let share = FILE_SHARE_READ | FILE_SHARE_WRITE;
        let out = CreateFileW(
            to_wide("CONOUT$").as_ptr(),
            GENERIC_WRITE,
            share,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        );
        if !out.is_null() && out != INVALID_HANDLE_VALUE {
            SetStdHandle(STD_OUTPUT_HANDLE, out);
            SetStdHandle(STD_ERROR_HANDLE, out);
        }
        let inp = CreateFileW(
            to_wide("CONIN$").as_ptr(),
            GENERIC_READ | share,
            share,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        );
        if !inp.is_null() && inp != INVALID_HANDLE_VALUE {
            SetStdHandle(STD_INPUT_HANDLE, inp);
        }
    }
}

/// Подменить отсутствующие (NULL) std-хэндлы на `\\.\NUL`: в GUI-режиме без
/// консоли запись в stdout/stderr из любой точки программы становится
/// безопасной no-op вместо паники «failed printing to stdout/stderr».
///
/// Существующие хэндлы не трогаем: в debug-сборке (консольная подсистема) и
/// при унаследованных хэндлах печать работает как раньше.
pub fn redirect_missing_std_handles() {
    unsafe {
        for id in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            let current = GetStdHandle(id);
            if current.is_null() || current == INVALID_HANDLE_VALUE {
                let nul = CreateFileW(
                    to_wide("NUL").as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    0,
                    std::ptr::null_mut(),
                );
                if !nul.is_null() && nul != INVALID_HANDLE_VALUE {
                    SetStdHandle(id, nul);
                }
            }
        }
    }
}

/// UTF-16 с NUL-терминатором для имён устройств (живёт до конца вызова).
fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Перечисление стандартных хэндлов (для покрытия тестами логики выбора).
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gui_invocation_matrix() {
        let run: Vec<String> = vec!["run".into()];
        let run_ui: Vec<String> = vec!["run".into(), "--default-settings".into()];
        let run_noui: Vec<String> = vec!["run".into(), "--no-ui".into()];
        let convert: Vec<String> = vec!["convert".into(), "GHBDTN".into()];
        let empty: Vec<String> = Vec::new();
        assert!(is_gui_invocation(&empty));
        assert!(is_gui_invocation(&run));
        assert!(is_gui_invocation(&run_ui));
        assert!(!is_gui_invocation(&run_noui));
        assert!(!is_gui_invocation(&convert));
    }
}
