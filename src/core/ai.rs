//! AI-коррекция текста через OpenAI-совместимые API.
//!
//! Подключения (профили): Ollama (локально), OpenRouter, Groq, свой сервер —
//! все говорят на `/chat/completions`. Основная и запасные модели
//! запускаются параллельно; побеждает первый нормальный ответ.
//!
//! Системный промпт жёсткий: только орфография, пунктуация и явная
//! грамматика — без перефразирования и изменения стиля.
//!
//! Ключи API хранятся только зашифрованными (DPAPI, base64-blob в
//! настройках); расшифровываются в памяти при запросе. Прокси HTTP/SOCKS5 и
//! таймауты — на профиль. Проверка подключения — из настроек.
//!
//! Ctrl+Shift+F: проверка выделенного текста; результат — дифф правок
//! для окна подтверждения, с предупреждением при слишком многих правках.

use crate::core::http::{HttpError, HttpTransport, Request};
use crate::core::json::{Json, js};
use crate::core::textops::{EditSpan, compute_edits};
use std::sync::Arc;

/// Жёсткий системный промпт: только орфография/пунктуация/явная грамматика.
pub const SYSTEM_PROMPT: &str = "Ты коректор текста. Исправляй ТОЛЬКО орфографические ошибки, \
пунктуацию и явные грамматические ошибки. Не перефразируй, не меняй стиль, формулировки и порядок \
слов, не добавляй и не удаляй слова и пояснения. Если ошибок нет — верни текст без изменений. В \
ответе должен быть только исправленный текст, без комментариев.";
// Примечание: в промпте выше сохранена орфография оригинала P_Switcher.

/// Пресеты подключений (base_url и модель по умолчанию).
pub fn profile_preset(provider: &str) -> (&'static str, &'static str) {
    match provider {
        "ollama" => ("http://localhost:11434/v1", "llama3.1"),
        "openrouter" => (
            "https://openrouter.ai/api/v1",
            "meta-llama/llama-3.1-8b-instruct:free",
        ),
        "groq" => ("https://api.groq.com/openai/v1", "llama-3.1-8b-instant"),
        // свой сервер
        _ => ("http://localhost:8000/v1", ""),
    }
}

/// Шифрование ключей (win-реализация: DPAPI; в тестах — подмена).
pub trait KeyProtector: Send + Sync {
    fn protect(&self, data: &[u8]) -> Result<Vec<u8>, String>;
    fn unprotect(&self, data: &[u8]) -> Result<Vec<u8>, String>;
}

/// Кодирование base64 (стандартный алфавит с padding).
pub fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// Декодирование base64; `None` при посторонних символах.
pub fn base64_decode(text: &str) -> Option<Vec<u8>> {
    fn value(c: u8) -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some(u32::from(c - b'A')),
            b'a'..=b'z' => Some(u32::from(c - b'a') + 26),
            b'0'..=b'9' => Some(u32::from(c - b'0') + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let bytes: Vec<u8> = text
        .bytes()
        .filter(|b| !matches!(b, b'\r' | b'\n'))
        .collect();
    if bytes.iter().any(|&b| b != b'=' && value(b).is_none()) {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    let mut i = 0;
    while i < bytes.len() {
        let chunk = &bytes[i..(i + 4).min(bytes.len())];
        if chunk.len() < 2 {
            break;
        }
        let mut n: u32 = 0;
        for (k, &b) in chunk.iter().enumerate() {
            let v = if b == b'=' {
                // padding учитывается позицией
                match k {
                    2 => 0,
                    3 => 0,
                    _ => return None,
                }
            } else {
                value(b)?
            };
            n |= v << (18 - 6 * k);
        }
        out.push(((n >> 16) & 0xFF) as u8);
        if chunk.len() > 2 && chunk[2] != b'=' {
            out.push(((n >> 8) & 0xFF) as u8);
        }
        if chunk.len() > 3 && chunk[3] != b'=' {
            out.push((n & 0xFF) as u8);
        }
        i += 4;
    }
    Some(out)
}

/// Зашифровать ключ и закодировать в base64 для хранения в настройках.
pub fn encrypt_api_key(api_key: &str, protector: &dyn KeyProtector) -> Result<String, String> {
    Ok(base64_encode(&protector.protect(api_key.as_bytes())?))
}

/// Расшифровать ключ из настроек (base64 DPAPI-blob).
pub fn decrypt_api_key(
    encrypted_b64: &str,
    protector: &dyn KeyProtector,
) -> Result<String, String> {
    let data = base64_decode(encrypted_b64).ok_or("битый base64 в ключе API")?;
    let plain = protector.unprotect(&data)?;
    String::from_utf8(plain).map_err(|_| "ключ API не является UTF-8".into())
}

/// Подключение к OpenAI-совместимому серверу.
#[derive(Clone, Debug, PartialEq)]
pub struct AiProfile {
    pub name: String,
    pub base_url: String,
    pub model: String,
    /// Ключ API: base64(DPAPI-blob) — открытый текст не хранится.
    pub api_key_encrypted: Option<String>,
    /// Запасные модели: параллельный запрос, первый нормальный ответ.
    pub fallback_models: Vec<String>,
    /// Таймаут запроса, секунды (транспорт применяет по возможности).
    pub timeout_s: f64,
    /// Прокси HTTP/SOCKS5 (используется прод-транспортом).
    pub proxy: Option<String>,
}

impl AiProfile {
    /// Профиль из настроек с пресетом провайдера по умолчанию.
    pub fn from_settings(settings: &crate::core::settings::AiProfileSettings) -> Self {
        let (preset_url, preset_model) = profile_preset(&settings.provider);
        Self {
            name: settings.name.clone(),
            base_url: if settings.base_url.is_empty() {
                preset_url.to_string()
            } else {
                settings.base_url.clone()
            },
            model: if settings.model.is_empty() {
                preset_model.to_string()
            } else {
                settings.model.clone()
            },
            api_key_encrypted: settings.api_key_encrypted.clone(),
            fallback_models: settings.fallback_models.clone(),
            timeout_s: settings.timeout_s,
            proxy: settings.proxy.clone(),
        }
    }
}

/// Результат проверки подключения из настроек.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiConnectionTest {
    pub ok: bool,
    pub model: String,
    pub detail: String,
}

/// Результат AI-коррекции: исходный, исправленный текст и дифф правок.
#[derive(Clone, Debug, PartialEq)]
pub struct AiCorrection {
    pub text: String,
    pub corrected: String,
    pub model: String,
    /// Предупреждение: слишком много правок
    /// (см. [`AiCorrector::max_edits_warning`]).
    pub too_many_edits: bool,
}

impl AiCorrection {
    /// Дифф правок для окна подтверждения.
    pub fn edits(&self) -> Vec<EditSpan> {
        compute_edits(&self.text, &self.corrected)
    }
}

/// Ошибка AI-коррекции (нет моделей, все модели не ответили).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiCorrectionError(pub String);

impl std::fmt::Display for AiCorrectionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for AiCorrectionError {}

/// Коррекция текста через OpenAI-совместимый API выбранного профиля.
pub struct AiCorrector {
    /// Профиль подключения.
    pub profile: AiProfile,
    protector: Option<Arc<dyn KeyProtector>>,
    transport: Arc<dyn HttpTransport>,
    /// Предупреждение при числе правок ≥ порога.
    pub max_edits_warning: usize,
}

impl AiCorrector {
    /// Корректор на профиле, протекторе ключей и транспорте (подменяемый).
    pub fn new(
        profile: AiProfile,
        protector: Option<Arc<dyn KeyProtector>>,
        transport: Arc<dyn HttpTransport>,
        max_edits_warning: usize,
    ) -> Self {
        Self {
            profile,
            protector,
            transport,
            max_edits_warning,
        }
    }

    /// Поверхностный клон для передачи в рабочие потоки ask.
    fn clone_shallow(&self) -> Self {
        Self {
            profile: self.profile.clone(),
            protector: self.protector.clone(),
            transport: Arc::clone(&self.transport),
            max_edits_warning: self.max_edits_warning,
        }
    }

    /// Заголовок Authorization (расшифровка ключа; при неудаче — без него).
    fn authorization(&self) -> Option<String> {
        let encrypted = self.profile.api_key_encrypted.as_deref()?;
        let protector = self.protector.as_deref()?;
        match decrypt_api_key(encrypted, protector) {
            Ok(key) => Some(format!("Bearer {key}")),
            Err(err) => {
                eprintln!("pswitcher: не удалось расшифровать ключ API: {err}");
                None
            }
        }
    }

    /// Один запрос к модели; возвращает текст ответа.
    fn request_one(
        &self,
        model: &str,
        system_prompt: &str,
        user_prompt: &str,
    ) -> Result<String, AiCorrectionError> {
        let payload = Json::Object(vec![
            ("model".into(), js(model)),
            ("temperature".into(), Json::Number(0.0)),
            (
                "messages".into(),
                Json::Array(vec![
                    Json::Object(vec![
                        ("role".into(), js("system")),
                        ("content".into(), js(system_prompt)),
                    ]),
                    Json::Object(vec![
                        ("role".into(), js("user")),
                        ("content".into(), js(user_prompt)),
                    ]),
                ]),
            ),
        ]);
        let url = format!(
            "{}/chat/completions",
            self.profile.base_url.trim_end_matches('/')
        );
        let mut request = Request::post(&url, payload.to_json_string().into_bytes())
            .header("Content-Type", "application/json");
        if let Some(auth) = self.authorization() {
            request = request.header("Authorization", &auth);
        }
        let response = self
            .transport
            .send(&request)
            .map_err(|e: HttpError| AiCorrectionError(format!("{model}: {e}")))?;
        if !response.is_success() {
            return Err(AiCorrectionError(format!(
                "{model}: HTTP {}",
                response.status
            )));
        }
        let data = Json::parse(&response.text())
            .map_err(|e| AiCorrectionError(format!("{model}: неожиданный формат ответа: {e}")))?;
        let content = data
            .get_array("choices")
            .and_then(|c| c.first())
            .and_then(|c| c.get_object("message"))
            .and_then(|m| {
                m.iter()
                    .find(|(k, _)| k == "content")
                    .and_then(|(_, v)| v.as_str())
            })
            .map(str::trim)
            .filter(|c| !c.is_empty());
        match content {
            Some(text) => Ok(text.to_string()),
            None => Err(AiCorrectionError(format!("{model}: пустой ответ"))),
        }
    }

    /// Спросить модели профиля с произвольным промптом.
    ///
    /// Основная и запасные модели опрашиваются параллельно; побеждает первый
    /// нормальный ответ. Возвращает (ответ, имя модели). Общий вход для
    /// коррекции, перевода и отбора слов для словаря.
    pub fn ask(
        &self,
        system_prompt: &str,
        user_prompt: &str,
    ) -> Result<(String, String), AiCorrectionError> {
        let mut models: Vec<String> = vec![self.profile.model.clone()];
        models.extend(self.profile.fallback_models.iter().cloned());
        models.retain(|m| !m.is_empty());
        if models.is_empty() {
            return Err(AiCorrectionError(
                "в профиле не указана ни одна модель".into(),
            ));
        }
        // Параллельность через потоки: первый нормальный ответ побеждает.
        // WinHTTP-транспорт синхронный, поэтому запросы расходятся по
        // потокам; ошибочный ответ не останавливает остальные.
        let this = Arc::new(Self::clone_shallow(self));
        let system = system_prompt.to_string();
        let user = user_prompt.to_string();
        let mut handles = Vec::new();
        for model in models {
            let model = model.clone();
            let this = Arc::clone(&this);
            let system = system.clone();
            let user = user.clone();
            handles.push((
                model.clone(),
                std::thread::spawn(move || this.request_one(&model, &system, &user)),
            ));
        }
        let mut errors: Vec<String> = Vec::new();
        let mut answer: Option<String> = None;
        let mut winner: Option<String> = None;
        // join в порядке моделей: быстрее собрать все, но первый успешный
        // запоминаем; остальные потоки короткоживущие (HTTP уже завершён)
        for (model, handle) in handles {
            match handle.join() {
                Ok(Ok(text)) => {
                    if answer.is_none() {
                        answer = Some(text);
                        winner = Some(model.clone());
                    }
                }
                Ok(Err(err)) => errors.push(err.0),
                Err(_) => errors.push(format!("{model}: паника потока")),
            }
        }
        match (answer, winner) {
            (Some(text), Some(model)) => Ok((text, model)),
            _ => Err(AiCorrectionError(format!(
                "ни одна модель не ответила: {}",
                errors.join("; ")
            ))),
        }
    }

    /// Исправить текст (язык — подсказка промпта).
    pub fn check(&self, text: &str, lang: &str) -> Result<AiCorrection, AiCorrectionError> {
        if text.trim().is_empty() {
            return Ok(AiCorrection {
                text: text.to_string(),
                corrected: text.to_string(),
                model: self.profile.model.clone(),
                too_many_edits: false,
            });
        }
        let (corrected, model) = self.ask(
            SYSTEM_PROMPT,
            &format!("Проверь текст (язык: {lang}):\n{text}"),
        )?;
        let edits = compute_edits(text, &corrected);
        Ok(AiCorrection {
            text: text.to_string(),
            corrected,
            too_many_edits: edits.len() >= self.max_edits_warning,
            model,
        })
    }

    /// Проверка подключения из настроек: короткий запрос «пиши ok».
    pub fn test_connection(&self) -> AiConnectionTest {
        match self.request_one(
            &self.profile.model,
            SYSTEM_PROMPT,
            "Проверка подключения: напиши ok.",
        ) {
            Ok(reply) => AiConnectionTest {
                ok: true,
                model: self.profile.model.clone(),
                detail: reply.chars().take(100).collect(),
            },
            Err(err) => AiConnectionTest {
                ok: false,
                model: self.profile.model.clone(),
                detail: err.0,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::http::Response;
    use crate::core::settings::AiProfileSettings;
    use std::sync::Mutex;

    /// Простой протектор для тестов (xor).
    struct XorProtector;

    impl KeyProtector for XorProtector {
        fn protect(&self, data: &[u8]) -> Result<Vec<u8>, String> {
            Ok(data.iter().map(|b| b ^ 0x5A).collect())
        }
        fn unprotect(&self, data: &[u8]) -> Result<Vec<u8>, String> {
            Ok(data.iter().map(|b| b ^ 0x5A).collect())
        }
    }

    struct BrokenProtector;

    impl KeyProtector for BrokenProtector {
        fn protect(&self, _data: &[u8]) -> Result<Vec<u8>, String> {
            Ok(Vec::new())
        }
        fn unprotect(&self, _data: &[u8]) -> Result<Vec<u8>, String> {
            Err("DPAPI не смог расшифровать".into())
        }
    }

    type FakeHandler = Box<dyn Fn(&Request) -> Result<Response, HttpError> + Send + Sync>;

    /// Фейковый транспорт: замыкание на каждый запрос.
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

    fn chat_response(text: &str) -> Result<Response, HttpError> {
        let body = format!(
            r#"{{"choices":[{{"message":{{"role":"assistant","content":{}}}}}]}}"#,
            Json::String(text.into()).to_json_string()
        );
        Ok(Response {
            status: 200,
            headers: crate::core::http::Headers::new(),
            body: body.into_bytes(),
        })
    }

    fn profile_config() -> AiProfile {
        AiProfile {
            name: "Ollama".into(),
            base_url: "http://localhost:11434/v1".into(),
            model: "llama3.1".into(),
            api_key_encrypted: None,
            fallback_models: Vec::new(),
            timeout_s: 30.0,
            proxy: None,
        }
    }

    fn corrector_with(transport: Arc<FakeTransport>, profile: AiProfile) -> AiCorrector {
        AiCorrector::new(profile, Some(Arc::new(XorProtector)), transport, 10)
    }

    // --- ключи ---

    #[test]
    fn encrypt_decrypt_roundtrip() {
        let protector = XorProtector;
        let encrypted = encrypt_api_key("sk-secret-123", &protector).unwrap();
        assert_ne!(encrypted, "sk-secret-123");
        assert!(!encrypted.contains("sk-secret-123"));
        assert_eq!(
            decrypt_api_key(&encrypted, &protector).unwrap(),
            "sk-secret-123"
        );
    }

    #[test]
    fn base64_vectors() {
        assert_eq!(base64_encode(b"hello"), "aGVsbG8=");
        assert_eq!(base64_encode(b"he"), "aGU=");
        assert_eq!(base64_encode(b"h"), "aA==");
        assert_eq!(base64_decode("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(base64_decode("aGU=").unwrap(), b"he");
        assert_eq!(base64_decode("aA==").unwrap(), b"h");
        assert!(base64_decode("привет!!").is_none());
    }

    #[test]
    fn plaintext_key_never_in_settings() {
        let protector = XorProtector;
        let settings = AiProfileSettings {
            api_key_encrypted: Some(encrypt_api_key("sk-secret-123", &protector).unwrap()),
            ..AiProfileSettings::default()
        };
        let dumped = format!("{settings:?}");
        assert!(!dumped.contains("sk-secret-123"));
        assert!(settings.api_key_encrypted.is_some());
    }

    // --- профили ---

    #[test]
    fn presets() {
        assert!(
            profile_preset("ollama")
                .0
                .starts_with("http://localhost:11434")
        );
        assert!(profile_preset("openrouter").0.contains("openrouter"));
        assert!(profile_preset("groq").0.contains("groq"));
        assert_eq!(profile_preset("custom").1, "");
    }

    #[test]
    fn from_settings_uses_preset() {
        let settings = AiProfileSettings {
            name: "Groq".into(),
            provider: "groq".into(),
            ..AiProfileSettings::default()
        };
        let profile = AiProfile::from_settings(&settings);
        assert_eq!(profile.base_url, profile_preset("groq").0);
        assert_eq!(profile.model, profile_preset("groq").1);
    }

    #[test]
    fn from_settings_override() {
        let settings = AiProfileSettings {
            name: "Свой".into(),
            provider: "custom".into(),
            base_url: "http://my-server/v1".into(),
            model: "qwen".into(),
            ..AiProfileSettings::default()
        };
        let profile = AiProfile::from_settings(&settings);
        assert_eq!(profile.base_url, "http://my-server/v1");
        assert_eq!(profile.model, "qwen");
    }

    // --- корректор ---

    #[test]
    fn system_prompt_sent() {
        let transport = FakeTransport::new(|req| {
            let body = req.body.clone().unwrap_or_default();
            let json = Json::parse(&String::from_utf8_lossy(&body)).unwrap();
            let saved = json.get_array("messages").unwrap()[0].clone();
            assert_eq!(saved.get_str("role"), Some("system"));
            assert_eq!(saved.get_str("content"), Some(SYSTEM_PROMPT));
            assert_eq!(json.get_f64("temperature"), Some(0.0));
            chat_response("текст")
        });
        corrector_with(transport, profile_config())
            .check("текст", "ru")
            .unwrap();
    }

    #[test]
    fn corrected_and_edits() {
        let transport = FakeTransport::new(|_| chat_response("привет мир"));
        let correction = corrector_with(transport, profile_config())
            .check("превет мир", "ru")
            .unwrap();
        assert_eq!(correction.corrected, "привет мир");
        assert_eq!(
            correction.edits(),
            compute_edits("превет мир", "привет мир")
        );
    }

    #[test]
    fn authorization_header() {
        let transport = FakeTransport::new(|req| {
            assert_eq!(
                req.headers.get("authorization"),
                Some("Bearer sk-test"),
                "заголовок Authorization должен подставляться"
            );
            chat_response("ok")
        });
        let mut profile = profile_config();
        profile.api_key_encrypted = Some(encrypt_api_key("sk-test", &XorProtector).unwrap());
        corrector_with(transport, profile)
            .check("текст", "ru")
            .unwrap();
    }

    #[test]
    fn bad_key_does_not_crash() {
        let transport = FakeTransport::new(|req| {
            assert!(req.headers.get("authorization").is_none());
            chat_response("ok")
        });
        let mut profile = profile_config();
        profile.api_key_encrypted = Some(base64_encode(b"garbage"));
        let corrector = AiCorrector::new(profile, Some(Arc::new(BrokenProtector)), transport, 10);
        corrector.check("текст", "ru").unwrap(); // ключ не расшифровался — запрос без него
    }

    #[test]
    fn fallback_model_wins_when_primary_fails() {
        let transport = FakeTransport::new(|req| {
            let body = req.body.clone().unwrap_or_default();
            let json = Json::parse(&String::from_utf8_lossy(&body)).unwrap();
            if json.get_str("model") == Some("bad-model") {
                Ok(Response {
                    status: 500,
                    headers: crate::core::http::Headers::new(),
                    body: b"boom".to_vec(),
                })
            } else {
                chat_response("исправлено")
            }
        });
        let mut profile = profile_config();
        profile.model = "bad-model".into();
        profile.fallback_models = vec!["good-model".into()];
        let correction = corrector_with(transport, profile)
            .check("текст", "ru")
            .unwrap();
        assert_eq!(correction.corrected, "исправлено");
        assert_eq!(correction.model, "good-model");
    }

    #[test]
    fn all_models_failed() {
        let transport = FakeTransport::new(|_| Err(HttpError("нет сети".into())));
        let mut profile = profile_config();
        profile.model = "a".into();
        profile.fallback_models = vec!["b".into()];
        let err = corrector_with(transport, profile)
            .check("текст", "ru")
            .unwrap_err();
        assert!(err.0.contains("ни одна модель"), "{err:?}");
    }

    #[test]
    fn empty_reply_is_not_valid() {
        let transport = FakeTransport::new(|_| chat_response("   "));
        assert!(
            corrector_with(transport, profile_config())
                .check("текст", "ru")
                .is_err()
        );
    }

    #[test]
    fn no_models() {
        let transport = FakeTransport::new(|_| chat_response("ok"));
        let mut profile = profile_config();
        profile.model = String::new();
        let err = corrector_with(transport, profile)
            .check("текст", "ru")
            .unwrap_err();
        assert!(err.0.contains("не указана"));
    }

    #[test]
    fn empty_text_shortcut() {
        let transport = FakeTransport::new(|_| panic!("запроса быть не должно"));
        let correction = corrector_with(transport, profile_config())
            .check("   ", "ru")
            .unwrap();
        assert_eq!(correction.corrected, "   ");
        assert!(!correction.too_many_edits);
    }

    #[test]
    fn too_many_edits_flag() {
        let transport = FakeTransport::new(|_| chat_response("один два три четыре пять"));
        let corrector = AiCorrector::new(
            profile_config(),
            None,
            transport,
            2, // порог 2: правок 4 (слова различаются) — предупреждение
        );
        let correction = corrector.check("один два три четыре", "ru").unwrap();
        assert!(correction.too_many_edits);
    }

    #[test]
    fn test_connection_ok_and_fail() {
        let transport = FakeTransport::new(|_| chat_response("ok"));
        let test = corrector_with(transport, profile_config()).test_connection();
        assert!(test.ok);
        assert_eq!(test.detail, "ok");

        let transport = FakeTransport::new(|_| Err(HttpError("нет сети".into())));
        let test = corrector_with(transport, profile_config()).test_connection();
        assert!(!test.ok);
        assert!(test.detail.contains("llama3.1"));
    }
}
