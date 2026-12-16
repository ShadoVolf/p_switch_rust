//! Онлайн-проверка орфографии: LanguageTool и Яндекс Спеллер.
//!
//! Оба сервиса подключаются на одну горячую клавишу (Ctrl+Alt+L), выбор —
//! в настройках. Ядро знает про HTTP только через
//! [`HttpTransport`](crate::core::http::HttpTransport); тесты подменяют
//! транспорт фейком.
//!
//! - LanguageTool: публичный лимит 20 запросов в минуту —
//!   [`RateLimiter`] со счётчиком ожидания; свой сервер (base_url) и
//!   отключение стилистических правил.
//! - Яндекс Спеллер: до 10 000 символов на запрос — длинный текст режется
//!   на части по границам слов.
//! - Из каждого замечания берётся первая подсказка; межалфавитные замены
//!   (кириллица ↔ латиница — результат переключённой раскладки)
//!   отбрасываются.
//! - Запросы уходят только по горячей клавише, никогда автоматически.

use crate::core::http::{HttpError, HttpTransport, Request, form_urlencode};
use crate::core::json::Json;
use crate::core::layout::Language;
use crate::core::textops::EditSpan;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

/// LanguageTool: до 20 запросов в минуту на публичный API.
pub const LT_RATE_LIMIT: usize = 20;
/// LanguageTool: окно лимита, секунды.
pub const LT_RATE_WINDOW: f64 = 60.0;
/// LanguageTool: тело запроса до 75 КБ — режем с запасом.
pub const LT_MAX_BYTES: usize = 70_000;
/// Яндекс Спеллер: до 10 000 символов на запрос.
pub const YANDEX_MAX_CHARS: usize = 10_000;

pub const DEFAULT_LT_URL: &str = "https://api.languagetool.org";
pub const DEFAULT_YANDEX_URL: &str =
    "https://speller.yandex.net/services/spellservice.json/checkText";

/// Ошибка онлайн-проверки (сеть, лимиты, формат ответа).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpellcheckError(pub String);

impl std::fmt::Display for SpellcheckError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SpellcheckError {}

/// Лимит запросов исчерпан и не освободился за таймаут.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RateLimitError;

impl std::fmt::Display for RateLimitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LanguageTool: лимит запросов не освободился за время ожидания")
    }
}

impl std::error::Error for RateLimitError {}

/// Язык по буквам: преобладание кириллицы/латиницы.
pub fn detect_language(text: &str, default: Language) -> Language {
    let lower = text.to_lowercase();
    let ru = lower
        .chars()
        .filter(|c| matches!(c, 'а'..='я' | 'ё'))
        .count();
    let en = lower.chars().filter(|c| c.is_ascii_lowercase()).count();
    if ru > en {
        Language::Ru
    } else if en > 0 {
        Language::En
    } else {
        default
    }
}

fn alpha_kind(s: &str) -> (bool, bool) {
    let mut ru = false;
    let mut en = false;
    for ch in s.to_lowercase().chars() {
        if matches!(ch, 'а'..='я' | 'ё') {
            ru = true;
        } else if ch.is_ascii_lowercase() {
            en = true;
        }
    }
    (ru, en)
}

/// `true`, если замена переводит слово в другой алфавит (межалфавитная).
///
/// «привет» → «ghbdtn» — результат неверно набранной раскладки; такая
/// подсказка отбрасывается. Смешанные и безбуквенные замены не трогаем.
pub fn is_cross_alphabet(word: &str, replacement: &str) -> bool {
    let src = alpha_kind(word);
    let dst = alpha_kind(replacement);
    let src_any = src.0 || src.1;
    let dst_any = dst.0 || dst.1;
    if !src_any || !dst_any {
        return false; // пунктуация/цифры — алфавит не меняется
    }
    src != dst
}

/// Одно замечание сервиса: слово и подсказки к нему.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpellIssue {
    /// Смещение в проверяемом тексте (байты).
    pub offset: usize,
    /// Длина фрагмента (байты).
    pub length: usize,
    /// Слово с ошибкой.
    pub word: String,
    /// Подсказки сервиса (первая — лучшая).
    pub suggestions: Vec<String>,
}

impl SpellIssue {
    /// Первая подсказка.
    pub fn first_suggestion(&self) -> Option<&str> {
        self.suggestions.first().map(String::as_str)
    }

    /// Правка для окна подтверждения; `None` — подсказок не осталось.
    pub fn to_edit(&self) -> Option<EditSpan> {
        let replacement = self.first_suggestion()?.to_string();
        Some(EditSpan::new(
            self.offset,
            self.offset + self.length,
            self.word.clone(),
            replacement,
        ))
    }
}

/// Результат проверки текста.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpellResult {
    pub text: String,
    pub issues: Vec<SpellIssue>,
}

impl SpellResult {
    /// Все правки с подсказками (для окна подтверждения).
    pub fn edits(&self) -> Vec<EditSpan> {
        self.issues.iter().filter_map(SpellIssue::to_edit).collect()
    }

    /// Текст с применённой первой подсказкой каждого замечания.
    pub fn corrected_text(&self) -> String {
        // справа налево, чтобы индексы предыдущих правок не съезжали
        let mut edits = self.edits();
        edits.sort_by_key(|e| std::cmp::Reverse(e.start));
        let mut result = self.text.clone();
        for edit in edits {
            if edit.end <= result.len() {
                result.replace_range(edit.start..edit.end, &edit.replacement);
            }
        }
        result
    }
}

/// Убрать межалфавитные подсказки; замечания без подсказок выпадают.
fn filter_cross_alphabet(issues: Vec<SpellIssue>) -> Vec<SpellIssue> {
    let mut filtered = Vec::new();
    for mut issue in issues {
        issue
            .suggestions
            .retain(|s| !is_cross_alphabet(&issue.word, s));
        if !issue.suggestions.is_empty() {
            filtered.push(issue);
        }
    }
    filtered
}

/// Скользящее окно: не более `limit` событий за `window` секунд.
///
/// Часы подменяются в тестах через `clock` (замкнутая функция, возвращающая
/// «текущее» монотонное время).
pub struct RateLimiter {
    limit: usize,
    window: f64,
    clock: Box<dyn Fn() -> f64 + Send + Sync>,
    events: Mutex<VecDeque<f64>>,
}

impl RateLimiter {
    /// Лимитер с реальными часами.
    pub fn new(limit: usize, window: f64) -> Self {
        Self::with_clock(limit, window, monotonic_secs)
    }

    /// Лимитер с подменёнными часами (тесты).
    pub fn with_clock(
        limit: usize,
        window: f64,
        clock: impl Fn() -> f64 + Send + Sync + 'static,
    ) -> Self {
        Self {
            limit,
            window,
            clock: Box::new(clock),
            events: Mutex::new(VecDeque::new()),
        }
    }

    /// Сколько ждать до свободного слота (0 — слот свободен).
    pub fn wait_seconds(&self) -> f64 {
        let now = (self.clock)();
        let mut events = self.events.lock().expect("rate limiter lock");
        Self::remove_expired(&mut events, now, self.window);
        if events.len() < self.limit {
            return 0.0;
        }
        events
            .front()
            .map(|oldest| (self.window - (now - oldest)).max(0.0))
            .unwrap_or(0.0)
    }

    /// Занять слот; при занятых — подождать (счётчик ожидания).
    ///
    /// Возвращает `Err(RateLimitError)`, если за `timeout` секунд слот не
    /// освободился. Сон подменяется в тестах через `sleep`.
    pub fn acquire(&self, timeout: f64, sleep: impl Fn(f64)) -> Result<(), RateLimitError> {
        let deadline = (self.clock)() + timeout;
        loop {
            let now = (self.clock)();
            let wait = {
                let mut events = self.events.lock().expect("rate limiter lock");
                Self::remove_expired(&mut events, now, self.window);
                if events.len() < self.limit {
                    events.push_back(now);
                    return Ok(());
                }
                let Some(&oldest) = events.front() else {
                    return Err(RateLimitError);
                };
                (self.window - (now - oldest)).max(0.0)
            };
            if now + wait > deadline {
                return Err(RateLimitError);
            }
            sleep(wait);
        }
    }

    fn remove_expired(events: &mut VecDeque<f64>, now: f64, window: f64) {
        while let Some(&oldest) = events.front() {
            if now - oldest >= window {
                events.pop_front();
            } else {
                break;
            }
        }
    }
}

/// Монотонное время в секундах.
pub fn monotonic_secs() -> f64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_secs_f64()
}

fn lt_lang(lang: Language) -> &'static str {
    match lang {
        Language::En => "en-US",
        Language::Ru => "ru-RU",
    }
}

fn err_detail(prefix: &str, err: HttpError) -> SpellcheckError {
    SpellcheckError(format!("{prefix}: сетевая ошибка: {err}"))
}

/// LanguageTool (публичный API или свой сервер).
///
/// Публичный API: 20 запросов в минуту; счётчик-ограничитель встроен.
/// Стилистические правила (категория STYLE) отключаются по умолчанию.
pub struct LanguageToolClient {
    url: String,
    disable_style: bool,
    limiter: Arc<RateLimiter>,
    transport: Arc<dyn HttpTransport>,
}

impl LanguageToolClient {
    /// Клиент с лимитером по умолчанию (20/мин).
    pub fn new(base_url: &str, disable_style: bool, transport: Arc<dyn HttpTransport>) -> Self {
        Self {
            url: format!("{}/v2/check", base_url.trim_end_matches('/')),
            disable_style,
            limiter: Arc::new(RateLimiter::new(LT_RATE_LIMIT, LT_RATE_WINDOW)),
            transport,
        }
    }

    /// Клиент со своим лимитером (тесты).
    pub fn with_limiter(
        base_url: &str,
        disable_style: bool,
        limiter: Arc<RateLimiter>,
        transport: Arc<dyn HttpTransport>,
    ) -> Self {
        Self {
            url: format!("{}/v2/check", base_url.trim_end_matches('/')),
            disable_style,
            limiter,
            transport,
        }
    }

    /// Проверить текст (до [`LT_MAX_BYTES`]). Блокируется до свободного слота.
    pub fn check(&self, text: &str, lang: Language) -> Result<SpellResult, SpellcheckError> {
        if text.trim().is_empty() {
            return Ok(SpellResult {
                text: text.to_string(),
                issues: Vec::new(),
            });
        }
        let mut text = text.to_string();
        let encoded_len = text.len();
        if encoded_len > LT_MAX_BYTES {
            eprintln!(
                "pswitcher: LanguageTool: текст {encoded_len} байт обрезан до лимита {LT_MAX_BYTES}"
            );
            let mut cut = text.as_bytes()[..LT_MAX_BYTES].to_vec();
            while std::str::from_utf8(&cut).is_err() && !cut.is_empty() {
                cut.pop();
            }
            text = String::from_utf8_lossy(&cut).into_owned();
        }
        self.limiter
            .acquire(LT_RATE_WINDOW + 1.0, |secs| {
                std::thread::sleep(std::time::Duration::from_secs_f64(secs.max(0.0)));
            })
            .map_err(|_| {
                SpellcheckError(
                    "LanguageTool: лимит запросов не освободился за время ожидания".into(),
                )
            })?;

        let mut body = format!("text={}&language={}", form_urlencode(&text), lt_lang(lang));
        if self.disable_style {
            body.push_str("&disabledCategories=STYLE");
        }
        let request = Request::post(&self.url, body.into_bytes())
            .header("Content-Type", "application/x-www-form-urlencoded");
        let response = self
            .transport
            .send(&request)
            .map_err(|e| err_detail("LanguageTool", e))?;
        if !response.is_success() {
            return Err(SpellcheckError(format!(
                "LanguageTool: HTTP {}",
                response.status
            )));
        }
        let payload = Json::parse(&response.text())
            .map_err(|e| SpellcheckError(format!("LanguageTool: битый JSON ответа: {e}")))?;
        let issues = Self::parse(&payload, &text);
        Ok(SpellResult {
            text,
            issues: filter_cross_alphabet(issues),
        })
    }

    fn parse(payload: &Json, text: &str) -> Vec<SpellIssue> {
        let mut issues = Vec::new();
        let Some(matches) = payload.get_array("matches") else {
            return issues;
        };
        for m in matches {
            // LanguageTool отдаёт offset/length в СИМВОЛАХ (Unicode code
            // points) — переводим в байтовые индексы для срезов Rust
            let Some((offset, length)) =
                char_span_to_byte_span(text, m.get_usize("offset"), m.get_usize("length"))
            else {
                continue;
            };
            let suggestions: Vec<String> = m
                .get_array("replacements")
                .map(|replacements| {
                    replacements
                        .iter()
                        .filter_map(|r| r.get_str("value").map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            issues.push(SpellIssue {
                offset,
                length,
                word: text[offset..offset + length].to_string(),
                suggestions,
            });
        }
        issues
    }
}

/// Яндекс Спеллер: до 10 000 символов на запрос, длинные тексты режутся.
pub struct YandexSpellerClient {
    url: String,
    transport: Arc<dyn HttpTransport>,
}

impl YandexSpellerClient {
    /// Клиент публичного API.
    pub fn new(transport: Arc<dyn HttpTransport>) -> Self {
        Self {
            url: DEFAULT_YANDEX_URL.to_string(),
            transport,
        }
    }

    /// Клиент со своим URL (тесты).
    pub fn with_url(url: &str, transport: Arc<dyn HttpTransport>) -> Self {
        Self {
            url: url.to_string(),
            transport,
        }
    }

    /// Проверить текст (длинный режется на части по границам слов).
    pub fn check(&self, text: &str, lang: Language) -> Result<SpellResult, SpellcheckError> {
        if text.trim().is_empty() {
            return Ok(SpellResult {
                text: text.to_string(),
                issues: Vec::new(),
            });
        }
        let mut issues = Vec::new();
        for (chunk, base_offset) in split_chunks(text, YANDEX_MAX_CHARS) {
            let url = format!(
                "{}?text={}&lang={}&format=plain",
                self.url,
                form_urlencode(chunk),
                lang
            );
            let request = Request::get(&url);
            let response = self
                .transport
                .send(&request)
                .map_err(|e| err_detail("Яндекс Спеллер", e))?;
            if !response.is_success() {
                return Err(SpellcheckError(format!(
                    "Яндекс Спеллер: HTTP {}",
                    response.status
                )));
            }
            let payload = Json::parse(&response.text())
                .map_err(|e| SpellcheckError(format!("Яндекс Спеллер: битый JSON ответа: {e}")))?;
            issues.extend(Self::parse_chunk(&payload, chunk, base_offset));
        }
        Ok(SpellResult {
            text: text.to_string(),
            issues: filter_cross_alphabet(issues),
        })
    }

    fn parse_chunk(payload: &Json, chunk: &str, base_offset: usize) -> Vec<SpellIssue> {
        let mut issues = Vec::new();
        let Some(items) = payload.as_array() else {
            return issues;
        };
        for item in items {
            // Яндекс отдаёт pos/len в СИМВОЛАХ — переводим в байтовые индексы
            let Some((pos, length)) =
                char_span_to_byte_span(chunk, item.get_usize("pos"), item.get_usize("len"))
            else {
                continue;
            };
            let suggestions: Vec<String> = item
                .get_array("s")
                .map(|s| {
                    s.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            issues.push(SpellIssue {
                offset: base_offset + pos,
                length,
                word: chunk[pos..pos + length].to_string(),
                suggestions,
            });
        }
        issues
    }
}

/// Символьные offset/length → байтовые (start, len); `None` — вне текста.
///
/// Сервисы отдают смещения в Unicode code points; срезы Rust-строк — байты.
fn char_span_to_byte_span(
    text: &str,
    char_offset: Option<usize>,
    char_len: Option<usize>,
) -> Option<(usize, usize)> {
    let char_offset = char_offset?;
    let char_len = char_len?;
    if char_len == 0 {
        return None;
    }
    let start = text.char_indices().nth(char_offset).map(|(byte, _)| byte)?;
    let end = text
        .char_indices()
        .nth(char_offset + char_len)
        .map(|(byte, _)| byte)
        .unwrap_or(text.len());
    Some((start, end - start))
}

/// Разрезать текст на части по границам слов: (часть, байтовое смещение).
///
/// Лимит Яндекса — 10 000 СИМВОЛОВ на запрос, считаем по code points,
/// а не по байтам (кириллица — 2 байта на символ).
fn split_chunks(text: &str, max_chars: usize) -> Vec<(&str, usize)> {
    let total_chars = text.chars().count();
    if total_chars <= max_chars {
        return vec![(text, 0)];
    }
    let mut chunks = Vec::new();
    let mut start_byte = 0usize;
    let mut start_char = 0usize;
    while start_char < total_chars {
        let end_char = (start_char + max_chars).min(total_chars);
        let mut end_byte = char_index_to_byte(text, end_char);
        if end_char < total_chars {
            // отступить к границе слова, чтобы замечания не резались
            let boundary = text[start_byte..end_byte]
                .rfind(' ')
                .map(|i| start_byte + i + 1)
                .unwrap_or(start_byte + 1)
                .max(start_byte + 1);
            end_byte = boundary;
        }
        if end_byte <= start_byte {
            end_byte = char_index_to_byte(text, end_char);
        }
        chunks.push((&text[start_byte..end_byte], start_byte));
        start_byte = end_byte;
        start_char = text[..start_byte].chars().count();
    }
    chunks
}

/// Байтовый индекс символьного (n-го) индекса; конец текста — `text.len()`.
fn char_index_to_byte(text: &str, char_index: usize) -> usize {
    text.char_indices()
        .nth(char_index)
        .map(|(byte, _)| byte)
        .unwrap_or(text.len())
}

/// Сервис онлайн-проверки (для Runtime и тестов).
pub enum SpellChecker {
    LanguageTool(LanguageToolClient),
    Yandex(YandexSpellerClient),
}

impl SpellChecker {
    /// Проверить текст.
    pub fn check(&self, text: &str, lang: Language) -> Result<SpellResult, SpellcheckError> {
        match self {
            SpellChecker::LanguageTool(client) => client.check(text, lang),
            SpellChecker::Yandex(client) => client.check(text, lang),
        }
    }
}

/// Собрать клиент выбранного сервиса (выбор в настройках).
///
/// `service`: `yandex` | `languagetool`; иначе — ошибка.
pub fn make_spellchecker(
    service: &str,
    languagetool_url: &str,
    disable_style: bool,
    transport: Arc<dyn HttpTransport>,
) -> Result<SpellChecker, SpellcheckError> {
    match service {
        "languagetool" => Ok(SpellChecker::LanguageTool(LanguageToolClient::new(
            languagetool_url,
            disable_style,
            transport,
        ))),
        "yandex" => Ok(SpellChecker::Yandex(YandexSpellerClient::new(transport))),
        other => Err(SpellcheckError(format!(
            "неизвестный сервис проверки: {other:?}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::http::Response;
    use std::sync::atomic::{AtomicUsize, Ordering};

    type FakeHandler = Box<dyn Fn(&Request) -> Result<Response, HttpError> + Send + Sync>;

    /// Фейковый транспорт: отвечает по замыканию; пишет увиденные запросы.
    struct FakeTransport {
        handler: FakeHandler,
        seen: Mutex<Vec<Request>>,
    }

    impl FakeTransport {
        fn new(
            handler: impl Fn(&Request) -> Result<Response, HttpError> + Send + Sync + 'static,
        ) -> Arc<Self> {
            Arc::new(Self {
                handler: Box::new(handler),
                seen: Mutex::new(Vec::new()),
            })
        }
    }

    impl HttpTransport for FakeTransport {
        fn send(&self, request: &Request) -> Result<Response, HttpError> {
            self.seen.lock().unwrap().push(request.clone());
            (self.handler)(request)
        }
    }

    fn ok_json(body: &str) -> Result<Response, HttpError> {
        Ok(Response {
            status: 200,
            headers: Headers::new(),
            body: body.as_bytes().to_vec(),
        })
    }

    use crate::core::http::{Headers, UnavailableTransport};

    // --- RateLimiter ---

    #[test]
    fn rate_limiter_under_limit_immediate() {
        // время стоит: 20 запросов подряд — все сразу
        let clock = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(1_000_000_000));
        let clock2 = std::sync::Arc::clone(&clock);
        let limiter = RateLimiter::with_clock(20, 60.0, move || {
            clock2.load(Ordering::SeqCst) as f64 / 1000.0
        });
        for _ in 0..20 {
            assert!(limiter.acquire(0.0, |_| {}).is_ok());
        }
    }

    #[test]
    fn rate_limiter_over_limit_requires_wait() {
        // 3 слота, время стоит
        let clock = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(1_000_000_000));
        let clock2 = std::sync::Arc::clone(&clock);
        let limiter = RateLimiter::with_clock(3, 60.0, move || {
            clock2.load(Ordering::SeqCst) as f64 / 1000.0
        });
        for _ in 0..3 {
            assert!(limiter.acquire(0.0, |_| {}).is_ok());
        }
        let wait = limiter.wait_seconds();
        assert!(wait > 0.0 && wait <= 60.0, "wait={wait}");
    }

    #[test]
    fn rate_limiter_acquire_fails_on_timeout() {
        let clock = std::sync::atomic::AtomicU64::new(1000);
        let limiter = RateLimiter::with_clock(1, 60.0, move || clock.load(Ordering::SeqCst) as f64);
        assert!(limiter.acquire(0.0, |_| {}).is_ok());
        // время не движется — слот не освобождается
        assert!(limiter.acquire(0.0, |_| {}).is_err());
    }

    #[test]
    fn rate_limiter_acquire_waits_until_free() {
        let clock = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(1000));
        let limiter = RateLimiter::with_clock(2, 60.0, || 1000.0);
        let clock2 = std::sync::Arc::clone(&clock);
        let limiter2 =
            RateLimiter::with_clock(2, 60.0, move || clock2.load(Ordering::SeqCst) as f64);
        assert!(limiter2.acquire(0.0, |_| {}).is_ok());
        assert!(limiter2.acquire(0.0, |_| {}).is_ok());
        // третий: спим, время идёт только когда спим
        let slept = std::sync::Arc::new(AtomicUsize::new(0));
        let slept2 = std::sync::Arc::clone(&slept);
        let clock3 = std::sync::Arc::clone(&clock);
        let result = limiter2.acquire(120.0, move |secs| {
            slept2.fetch_add(1, Ordering::SeqCst);
            clock3.fetch_add((secs * 1000.0) as u64, Ordering::SeqCst);
        });
        assert!(result.is_ok());
        assert!(slept.load(Ordering::SeqCst) > 0);
        let _ = limiter;
        let _ = clock;
    }

    #[test]
    fn monotonic_clock_advances() {
        let before = monotonic_secs();
        std::thread::sleep(std::time::Duration::from_millis(2));
        assert!(monotonic_secs() > before);
    }

    #[test]
    fn rate_limiter_reserves_slots_atomically() {
        let limiter = Arc::new(RateLimiter::with_clock(1, 60.0, || 1_000.0));
        let start = Arc::new(std::sync::Barrier::new(8));
        let workers: Vec<_> = (0..8)
            .map(|_| {
                let limiter = Arc::clone(&limiter);
                let start = Arc::clone(&start);
                std::thread::spawn(move || {
                    start.wait();
                    limiter.acquire(0.0, |_| {}).is_ok()
                })
            })
            .collect();
        let accepted = workers
            .into_iter()
            .map(|worker| worker.join().expect("rate-limit worker panicked"))
            .filter(|&accepted| accepted)
            .count();
        assert_eq!(accepted, 1);
    }

    // --- LanguageTool ---

    #[test]
    fn lt_parse_matches() {
        let transport = FakeTransport::new(|_| {
            ok_json(
                r#"{"matches":[{"offset":0,"length":6,
                     "replacements":[{"value":"привет"},{"value":"превет2"}],
                     "rule":{"id":"MORFOLOGIK_RULE"}}]}"#,
            )
        });
        let client = LanguageToolClient::new(DEFAULT_LT_URL, true, transport);
        let result = client.check("превет мир", Language::Ru).unwrap();
        assert_eq!(result.issues.len(), 1);
        let issue = &result.issues[0];
        assert_eq!(issue.word, "превет");
        assert_eq!(
            issue.suggestions,
            vec!["привет".to_string(), "превет2".to_string()]
        );
        assert_eq!(issue.first_suggestion(), Some("привет"));
        assert_eq!(result.corrected_text(), "привет мир");
    }

    #[test]
    fn lt_style_disabled_by_default() {
        let transport = FakeTransport::new(|_| ok_json(r#"{"matches":[]}"#));
        let client = LanguageToolClient::new(DEFAULT_LT_URL, true, transport.clone());
        client.check("текст", Language::Ru).unwrap();
        let seen = transport.seen.lock().unwrap();
        let body = String::from_utf8(seen[0].body.clone().unwrap()).unwrap();
        assert!(body.contains("disabledCategories=STYLE"));
    }

    #[test]
    fn lt_style_kept_when_enabled() {
        let transport = FakeTransport::new(|_| ok_json(r#"{"matches":[]}"#));
        let client = LanguageToolClient::new(DEFAULT_LT_URL, false, transport.clone());
        client.check("текст", Language::Ru).unwrap();
        let seen = transport.seen.lock().unwrap();
        let body = String::from_utf8(seen[0].body.clone().unwrap()).unwrap();
        assert!(!body.contains("STYLE"));
    }

    #[test]
    fn lt_custom_server_url() {
        let transport = FakeTransport::new(|req| {
            assert!(
                req.url.starts_with("http://my-lt.local/v2/check"),
                "{}",
                req.url
            );
            ok_json(r#"{"matches":[]}"#)
        });
        let client = LanguageToolClient::new("http://my-lt.local", true, transport);
        client.check("текст", Language::Ru).unwrap();
    }

    #[test]
    fn yandex_chunking_long_text() {
        // 15 слов по ~800 символов = ~12000 символов -> 2 части
        let word = format!("словоо{}", "а".repeat(794));
        let words: Vec<String> = (0..15).map(|_| word.clone()).collect();
        let text = words.join(" ");
        assert!(text.len() > 10_000);

        let transport = FakeTransport::new(|req| {
            // каждое «словоо» в чанке — опечатка: словоо -> слово;
            // pos — СИМВОЛЬНОЕ смещение (как присылает Яндекс)
            let chunk = req
                .url
                .split("text=")
                .nth(1)
                .and_then(|t| t.split('&').next())
                .map(percent_decode)
                .unwrap_or_default();
            let mut issues = String::from("[");
            let mut first = true;
            for (byte_pos, _) in chunk.char_indices() {
                if chunk[byte_pos..].starts_with("словоо") {
                    if !first {
                        issues.push(',');
                    }
                    issues.push_str(&format!(
                        r#"{{"code":1,"pos":{},"len":6,"word":"словоо","s":["слово"]}}"#,
                        chunk[..byte_pos].chars().count()
                    ));
                    first = false;
                }
            }
            issues.push(']');
            ok_json(&issues)
        });
        let client = YandexSpellerClient::new(transport.clone());
        let result = client.check(&text, Language::Ru).unwrap();
        let seen = transport.seen.lock().unwrap().clone();
        assert_eq!(seen.len(), 2, "должно быть 2 запроса");
        // смещения выпрямлены: все 15 замечаний на местах
        assert_eq!(result.issues.len(), 15);
        for issue in &result.issues {
            assert_eq!(issue.word, "словоо");
            assert_eq!(&text[issue.offset..issue.offset + issue.length], "словоо");
        }
        assert!(!result.corrected_text().contains("словоо"));
    }

    fn percent_decode(s: &str) -> String {
        let bytes = s.as_bytes();
        let mut out = Vec::new();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%' && i + 2 < bytes.len() {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("00");
                if let Ok(byte) = u8::from_str_radix(hex, 16) {
                    out.push(byte);
                    i += 3;
                    continue;
                }
            }
            out.push(bytes[i]);
            i += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    #[test]
    fn yandex_network_error() {
        let transport = FakeTransport::new(|_| Err(HttpError("нет сети".into())));
        let client = YandexSpellerClient::new(transport);
        assert!(client.check("текст", Language::Ru).is_err());
    }

    #[test]
    fn yandex_cross_alphabet_filtered() {
        let transport = FakeTransport::new(|_| {
            ok_json(r#"[{"code":1,"pos":0,"len":6,"word":"превет","s":["ghbdtn"]}]"#)
        });
        let client = YandexSpellerClient::new(transport);
        assert!(
            client
                .check("превет", Language::Ru)
                .unwrap()
                .issues
                .is_empty()
        );
    }

    // --- helpers ---

    #[test]
    fn detect_language_by_letters() {
        assert_eq!(detect_language("привет мир", Language::En), Language::Ru);
        assert_eq!(detect_language("hello world", Language::En), Language::En);
        // без букв — дефолт
        assert_eq!(detect_language("123", Language::En), Language::En);
        assert_eq!(detect_language("123", Language::Ru), Language::Ru);
    }

    #[test]
    fn cross_alphabet_kinds() {
        assert!(is_cross_alphabet("привет", "ghbdtn"));
        assert!(is_cross_alphabet("hello", "руддщ"));
        assert!(!is_cross_alphabet("превет", "привет"));
        assert!(!is_cross_alphabet("текст", "текст,")); // пунктуация
        assert!(!is_cross_alphabet("abc123", "abc")); // цифры
    }

    #[test]
    fn spell_result_edits() {
        let result = SpellResult {
            text: "превет мир".into(),
            issues: vec![
                SpellIssue {
                    offset: 0,
                    length: 6,
                    word: "превет".into(),
                    suggestions: vec!["привет".into()],
                },
                SpellIssue {
                    offset: 7,
                    length: 3,
                    word: "мир".into(),
                    suggestions: vec![],
                },
            ],
        };
        let edits = result.edits();
        assert_eq!(edits.len(), 1, "замечание без подсказок не даёт правку");
        assert_eq!(edits[0].replacement, "привет");
    }

    #[test]
    fn make_spellchecker_dispatch() {
        let transport: Arc<dyn HttpTransport> = Arc::new(UnavailableTransport);
        assert!(matches!(
            make_spellchecker("languagetool", DEFAULT_LT_URL, true, transport.clone()),
            Ok(SpellChecker::LanguageTool(_))
        ));
        assert!(matches!(
            make_spellchecker("yandex", DEFAULT_LT_URL, true, transport.clone()),
            Ok(SpellChecker::Yandex(_))
        ));
        assert!(make_spellchecker("unknown", DEFAULT_LT_URL, true, transport).is_err());
    }

    #[test]
    fn default_hotkey_ctrl_alt_l_parses() {
        let hk = crate::core::hotkeys::Hotkey::parse(
            crate::core::settings::HotkeySettings::default()
                .check_spelling
                .as_deref()
                .unwrap(),
        )
        .unwrap();
        // спек регистронезависим: 'L' — VK заглавной буквы (0x4C)
        assert_eq!(hk.vk, b'L' as u16);
    }
}
