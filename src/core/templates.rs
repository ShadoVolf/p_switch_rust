//! Шаблоны текста с подстановками `{date}`, `{time}`, `{datetime}`.
//!
//! Шаблон — имя + текст + необязательный хоткей (спек «Ctrl+Alt+D»).
//! Подстановки распознаются регистронезависимо и заменяются на момент
//! вставки; неизвестные `{плейсхолдеры}` остаются как есть. Форматы:
//! `{date}` — 31.12.2026, `{time}` — 23:59, `{datetime}` — 31.12.2026 23:59.
//!
//! Момент передаётся извне ([`Moment`]): ядро платформонезависимо и
//! часовых поясов в std не знает; Windows-слой подставляет локальное время
//! (`GetLocalTime`), вне его используется UTC (тесты конструируют момент
//! напрямую).

use crate::core::json::{Json, js};
use std::time::{SystemTime, UNIX_EPOCH};

/// Момент подстановки: уже отформатированные дата и время.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Moment {
    /// Дата в формате `31.12.2026`.
    pub date: String,
    /// Время в формате `23:59`.
    pub time: String,
}

impl Moment {
    /// Конкретный момент (для тестов).
    pub fn new(date: impl Into<String>, time: impl Into<String>) -> Self {
        Self {
            date: date.into(),
            time: time.into(),
        }
    }

    /// Текущий момент по UTC (вне Windows локальный пояс недоступен в std).
    pub fn now_utc() -> Self {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        Self::from_unix_utc(secs)
    }

    /// Момент из Unix-времени (секунды, UTC).
    pub fn from_unix_utc(unix_secs: i64) -> Self {
        let days = unix_secs.div_euclid(86_400);
        let secs_of_day = unix_secs.rem_euclid(86_400);
        let (year, month, day) = civil_from_days(days);
        let hour = secs_of_day / 3_600;
        let minute = (secs_of_day % 3_600) / 60;
        Self {
            date: format!("{day:02}.{month:02}.{year}"),
            time: format!("{hour:02}:{minute:02}"),
        }
    }
}

/// Алгоритм Howard Hinnant `civil_from_days`: дни с 1970-01-01 → (год, месяц, день).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097; // [0, 146096]
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32; // [1, 31]
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32; // [1, 12]
    (if month <= 2 { year + 1 } else { year }, month, day)
}

/// Является ли символ частью имени плейсхолдера (`[A-Za-z_]`).
fn is_placeholder_char(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

/// Заменить `{date}`/`{time}`/`{datetime}` (регистронезависимо); остальное — как есть.
///
/// Неизвестные плейсхолдеры (например `{user}`) и незакрытые скобки остаются
/// в тексте без изменений.
pub fn render_template_body(body: &str, moment: &Moment) -> String {
    let mut out = String::with_capacity(body.len());
    let bytes = body.as_bytes();
    let mut i = 0;
    while i < body.len() {
        let ch = body[i..].chars().next().expect("char boundary");
        if ch != '{' {
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        // найти имя плейсхолдера и закрывающую скобку
        let mut j = i + 1;
        let mut name_end = None;
        while j < body.len() {
            let nc = body[j..].chars().next().expect("char boundary");
            if nc == '}' {
                name_end = Some(j);
                break;
            }
            if !is_placeholder_char(nc) {
                break; // не плейсхолдер: '{' уходит в вывод как есть
            }
            j += nc.len_utf8();
        }
        match name_end {
            Some(end) if end > i + 1 => {
                let name = &body[i + 1..end];
                match name.to_ascii_lowercase().as_str() {
                    "date" => out.push_str(&moment.date),
                    "time" => out.push_str(&moment.time),
                    "datetime" => {
                        let _ = bytes; // (байты не нужны; переменная для читаемости)
                        out.push_str(&moment.date);
                        out.push(' ');
                        out.push_str(&moment.time);
                    }
                    _ => out.push_str(&body[i..=end]), // неизвестный — как есть
                }
                i = end + 1;
            }
            _ => {
                out.push('{');
                i += 1;
            }
        }
    }
    out
}

/// Шаблон текста (хранится в настройках).
#[derive(Clone, Debug, PartialEq)]
pub struct TemplateEntry {
    /// Имя в списках/меню (уникальность не обязательна, но желательна).
    pub name: String,
    /// Текст с плейсхолдерами `{date}`/`{time}`/`{datetime}`.
    pub body: String,
    /// Хоткей вставки («Ctrl+Alt+D») или `None`.
    pub hotkey: Option<String>,
}

impl TemplateEntry {
    /// Шаблон по умолчанию (пустой).
    pub fn new(name: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            body: body.into(),
            hotkey: None,
        }
    }

    /// Текст с подставленными значениями на момент вставки.
    pub fn render(&self, moment: &Moment) -> String {
        render_template_body(&self.body, moment)
    }

    pub(crate) fn to_json(&self) -> Json {
        Json::Object(vec![
            ("name".into(), js(&self.name)),
            ("body".into(), js(&self.body)),
            (
                "hotkey".into(),
                match &self.hotkey {
                    Some(s) => js(s),
                    None => Json::Null,
                },
            ),
        ])
    }

    pub(crate) fn from_json(value: &Json) -> Self {
        let mut entry = Self::new("", "");
        if let Json::Object(pairs) = value {
            for (key, value) in pairs {
                match (key.as_str(), value) {
                    ("name", Json::String(s)) => entry.name = s.clone(),
                    ("body", Json::String(s)) => entry.body = s.clone(),
                    ("hotkey", Json::String(s)) => entry.hotkey = Some(s.clone()),
                    ("hotkey", Json::Null) => entry.hotkey = None,
                    _ => {}
                }
            }
        }
        entry
    }
}

/// Имя действия матчера хоткеев для шаблона (`template:Имя`).
pub fn template_action(name: &str) -> String {
    format!("template:{name}")
}

/// Имя шаблона из действия матчера (`None` — действие не про шаблон).
pub fn parse_template_action(action: &str) -> Option<&str> {
    action.strip_prefix("template:")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m() -> Moment {
        Moment::new("31.12.2026", "23:59")
    }

    #[test]
    fn render_known_placeholders() {
        let moment = m();
        assert_eq!(render_template_body("{date}", &moment), "31.12.2026");
        assert_eq!(render_template_body("{time}", &moment), "23:59");
        assert_eq!(
            render_template_body("{datetime}", &moment),
            "31.12.2026 23:59"
        );
        assert_eq!(
            render_template_body("Сегодня {date} в {time}.", &moment),
            "Сегодня 31.12.2026 в 23:59."
        );
    }

    #[test]
    fn render_case_insensitive() {
        let moment = m();
        assert_eq!(render_template_body("{DATE}", &moment), "31.12.2026");
        assert_eq!(render_template_body("{Time}", &moment), "23:59");
        assert_eq!(
            render_template_body("{DateTime}", &moment),
            "31.12.2026 23:59"
        );
    }

    #[test]
    fn unknown_placeholder_kept() {
        let moment = m();
        assert_eq!(render_template_body("{user}}", &moment), "{user}}");
        assert_eq!(render_template_body("{date_time}", &moment), "{date_time}");
        assert_eq!(render_template_body("{}", &moment), "{}");
    }

    #[test]
    fn unclosed_brace_kept() {
        let moment = m();
        assert_eq!(render_template_body("{date", &moment), "{date");
        assert_eq!(render_template_body("{123}", &moment), "{123}");
    }

    #[test]
    fn empty_body() {
        assert_eq!(render_template_body("", &m()), "");
    }

    #[test]
    fn template_entry_render() {
        let t = TemplateEntry::new("Приветствие", "Дата: {date}");
        assert_eq!(t.render(&m()), "Дата: 31.12.2026");
    }

    #[test]
    fn template_action_roundtrip() {
        assert_eq!(template_action("Подпись"), "template:Подпись");
        assert_eq!(parse_template_action("template:Подпись"), Some("Подпись"));
        assert_eq!(parse_template_action("toggle_autoreplace"), None);
    }

    #[test]
    fn civil_from_days_known_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(11_516), (2001, 7, 13)); // 2001-07-13
        assert_eq!(civil_from_days(20_635), (2026, 7, 1)); // 2026-07-01
    }

    #[test]
    fn from_unix_utc() {
        // 1_798_761_599 = 2026-12-31 23:59:59 UTC
        let moment = Moment::from_unix_utc(1_798_761_599);
        assert_eq!(moment.date, "31.12.2026");
        assert_eq!(moment.time, "23:59");
    }

    #[test]
    fn json_roundtrip() {
        let t = TemplateEntry {
            name: "Подпись".into(),
            body: "{date} — {time}".into(),
            hotkey: Some("Ctrl+Alt+D".into()),
        };
        let restored = TemplateEntry::from_json(&t.to_json());
        assert_eq!(restored, t);
        let no_hotkey = TemplateEntry { hotkey: None, ..t };
        assert_eq!(TemplateEntry::from_json(&no_hotkey.to_json()), no_hotkey);
    }
}
