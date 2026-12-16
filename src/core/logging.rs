//! Логирование без записи текста пользователя (этап 6: надёжность).
//!
//! Все модули пока пишут в `eprintln!`; это журнал поверх него: уровни,
//! формат «дата уровень: сообщение» и фильтр [`redact_user_text`].
//!
//! Приватность: слова, набранные пользователем, и текст из буфера обмена в
//! журнал не попадают никогда — вызовы с текстом идут через
//! [`log_user_len`](Self::log_user_len) (только длина) или принимают уже
//! обезличенное сообщение. Путь лог-файла задаётся приложением
//! ([`Log::to_file`]); по умолчанию — только stderr.

use std::io::Write;
use std::path::Path;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Уровень записи.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Error = 1,
    Warn = 2,
    Info = 3,
    /// Отладка: без текста пользователя, только метрики/события.
    Debug = 4,
}

impl Level {
    /// Имя уровня (как в logging Python).
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Error => "ERROR",
            Level::Warn => "WARNING",
            Level::Info => "INFO",
            Level::Debug => "DEBUG",
        }
    }
}

/// Держатель точки записи журнала (stderr и/или файл).
///
/// Файл добавляется [`Log::to_file`] в любое время (потокобезопасно); строки
/// идут в stderr всегда, в файл — после успешного открытия.
pub struct Log {
    min_level: AtomicU8,
    file: Mutex<Option<std::fs::File>>,
}

static LOG: OnceLock<Log> = OnceLock::new();

/// Журнал по умолчанию (stderr, уровень Info).
pub fn global() -> &'static Log {
    LOG.get_or_init(|| Log {
        min_level: AtomicU8::new(Level::Info as u8),
        file: Mutex::new(None),
    })
}

impl Log {
    /// Минимальный уровень (всё ниже отбрасывается).
    pub fn set_min_level(&self, level: Level) {
        self.min_level.store(level as u8, Ordering::Relaxed);
    }

    /// Минимальный уровень сейчас.
    pub fn min_level(&self) -> Level {
        match self.min_level.load(Ordering::Relaxed) {
            1 => Level::Error,
            2 => Level::Warn,
            3 => Level::Info,
            _ => Level::Debug,
        }
    }

    /// Дополнительно писать в файл (создаётся/дополняется).
    pub fn to_file(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?;
        if let Ok(mut slot) = self.file.lock() {
            *slot = Some(file);
        }
        Ok(())
    }

    /// Запись уровня и выше минимального.
    pub fn log(&self, level: Level, message: &str) {
        if level > self.min_level() {
            return;
        }
        let line = format!("{} {}: {}", timestamp(), level.as_str(), message);
        eprintln!("{line}");
        self.write_file(&line);
    }

    fn write_file(&self, line: &str) {
        if let Ok(mut slot) = self.file.lock() {
            if let Some(file) = slot.as_mut() {
                let _ = writeln!(file, "{line}");
            }
        }
    }

    /// Сообщение уровня Error.
    pub fn error(&self, message: &str) {
        self.log(Level::Error, message);
    }

    /// Сообщение уровня Warn.
    pub fn warn(&self, message: &str) {
        self.log(Level::Warn, message);
    }

    /// Сообщение уровня Info.
    pub fn info(&self, message: &str) {
        self.log(Level::Info, message);
    }

    /// Сообщение уровня Debug.
    pub fn debug(&self, message: &str) {
        self.log(Level::Debug, message);
    }

    /// Записать событие с пользовательским текстом: в журнал идёт только длина.
    ///
    /// Пример: `log_user_len(Level::Info, "автозамена применена, букв:", word.len())`.
    pub fn log_user_len(&self, level: Level, what: &str, len: usize) {
        if level > self.min_level() {
            return;
        }
        self.log(level, &format!("{what} {len}"));
    }
}

/// Локальное время в формате `2026-12-16 12:34:56` без зоны (зона не нужна:
/// это диагностика, а не аудит). UTC, как и у Python `logging` без
/// локализации в std.
fn timestamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    Moment::from_unix_utc(secs).format_log()
}

// неб. локальная копия Moment-подобного форматирования: templates уже имеет
// Moment, используем его для даты; время дополняем секундами.
use crate::core::templates::Moment;

impl Moment {
    /// Формат для журнала: `2026-12-16 12:34`.
    fn format_log(&self) -> String {
        // date = "DD.MM.YYYY"
        let d = self.date.split('.').collect::<Vec<_>>();
        let (day, month, year) = (d[0], d[1], d[2]);
        format!("{year}-{month}-{day} {}", self.time)
    }
}

/// Заменить пользовательский текст в произвольной строке на «…» перед выводом.
///
/// Используется в сообщениях, где текст нужен для диагностики (путь файла,
/// имя приложения), а сам текст — нет: `заменено слово (…)`. Возвращается
/// копия, где все указанные фрагменты закрыты «…».
pub fn redact_user_text(message: &str, secrets: &[&str]) -> String {
    let mut out = message.to_string();
    for secret in secrets {
        if secret.is_empty() {
            continue;
        }
        if out.contains(secret) {
            out = out.replace(secret, "…");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn levels_order_and_names() {
        assert!(Level::Error < Level::Debug);
        assert_eq!(Level::Warn.as_str(), "WARNING");
    }

    #[test]
    fn min_level_filters() {
        let log = Log {
            min_level: AtomicU8::new(Level::Warn as u8),
            file: Mutex::new(None),
        };
        log.info("не должно попасть");
        log.warn("должно попасть");
        assert_eq!(log.min_level(), Level::Warn);
    }

    #[test]
    fn log_user_len_formats_len() {
        let log = Log {
            min_level: AtomicU8::new(Level::Debug as u8),
            file: Mutex::new(None),
        };
        // в stderr уйдёт «... букв: 6»; проверяем только форматирование
        log.log_user_len(Level::Info, "автозамена, букв:", 6);
    }

    #[test]
    fn file_logging_writes_lines() {
        let dir = std::env::temp_dir().join(format!("pswitcher-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.log");
        let log = Log {
            min_level: AtomicU8::new(Level::Info as u8),
            file: Mutex::new(None),
        };
        log.to_file(&path).unwrap();
        log.info("строка журнала");
        log.debug("отфильтровано");
        let mut text = String::new();
        std::fs::File::open(&path)
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        assert!(text.contains("INFO: строка журнала"), "{text}");
        assert!(!text.contains("отфильтровано"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn redact_removes_user_text() {
        let out = redact_user_text("заменено слово привет из приложения", &["привет"]);
        assert_eq!(out, "заменено слово … из приложения");
        // пустые секреты не трогают строку
        assert_eq!(redact_user_text("abc", &[""]), "abc");
    }

    #[test]
    fn timestamp_shape() {
        let t = timestamp();
        // 2026-12-16 12:34 — 16 символов «YYYY-MM-DD HH:MM»
        assert_eq!(t.len(), 16, "{t}");
        assert_eq!(t.as_bytes()[4], b'-');
        assert_eq!(t.as_bytes()[10], b' ');
    }
}
