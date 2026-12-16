//! Низкоуровневый хук клавиатуры (`WH_KEYBOARD_LL`) и буфер набранного слова.
//!
//! [`WordBuffer`] и логика [`KeyboardHook::feed_buffer`] платформонезависимы и
//! покрыты тестами на всех ОС. Запуск хука ([`KeyboardHook::start`]) доступен
//! только на Windows: он крутит message loop в отдельном потоке, события
//! передаются в обработчик вместе со «словом» по разделителю.
//!
//! Активная раскладка читается через [`foreground_layout`] (GetKeyboardLayout
//! foreground-потока).

use crate::core::layout::Language;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Instant;

// --- VK-коды (WinUser), используемые буфером слова и хуком ---
pub const VK_BACK: u16 = 0x08;
pub const VK_TAB: u16 = 0x09;
pub const VK_RETURN: u16 = 0x0D;
pub const VK_SHIFT: u16 = 0x10;
pub const VK_CONTROL: u16 = 0x11;
pub const VK_MENU: u16 = 0x12; // Alt
pub const VK_PAUSE: u16 = 0x13; // завершает слово: конвертация последнего слова по хоткею
pub const VK_CAPITAL: u16 = 0x14;
pub const VK_ESCAPE: u16 = 0x1B;
pub const VK_SPACE: u16 = 0x20;
pub const VK_LEFT: u16 = 0x25;
pub const VK_UP: u16 = 0x26;
pub const VK_RIGHT: u16 = 0x27;
pub const VK_DOWN: u16 = 0x28;
pub const VK_DELETE: u16 = 0x2E;
pub const VK_LSHIFT: u16 = 0xA0;
pub const VK_RSHIFT: u16 = 0xA1;
pub const VK_LCONTROL: u16 = 0xA2;
pub const VK_RCONTROL: u16 = 0xA3;
pub const VK_LMENU: u16 = 0xA4;
pub const VK_RMENU: u16 = 0xA5;
pub const VK_PACKET: u16 = 0xE7; // unicode via SendInput

/// Разделители слова: по ним слово «заканчивается».
fn is_word_breaker(vk: u16) -> bool {
    matches!(vk, VK_SPACE | VK_RETURN | VK_TAB | VK_ESCAPE | VK_PAUSE)
}

/// Модификаторы — не попадают в буфер слова.
fn is_modifier(vk: u16) -> bool {
    matches!(
        vk,
        VK_SHIFT
            | VK_CONTROL
            | VK_MENU
            | VK_LSHIFT
            | VK_RSHIFT
            | VK_LCONTROL
            | VK_RCONTROL
            | VK_LMENU
            | VK_RMENU
            | VK_CAPITAL
    )
}

/// Модификаторы, с которыми клавиша — команда (Ctrl+C, Ctrl+Alt+L), а не буква
/// слова.
fn is_ctrl_alt_mod(mods: &HashSet<u16>) -> bool {
    mods.iter().any(|&vk| {
        matches!(
            vk,
            VK_CONTROL | VK_LCONTROL | VK_RCONTROL | VK_MENU | VK_LMENU | VK_RMENU
        )
    })
}

/// Грубая эвристика: буквы/цифры/OEM-символы (без стрелок и F-клавиш).
fn is_printable_vk(vk: u16) -> bool {
    (0x30..=0x5A).contains(&vk) // 0-9 A-Z
        || (0xBA..=0xC0).contains(&vk) // OEM 1-7, comma, period...
        || (0xDB..=0xDF).contains(&vk) // OEM 4-6, 8
        || (0xE2..=0xE4).contains(&vk) // OEM 102 и др.
}

/// Тип события клавиши.
pub use crate::core::hotkeys::EventKind;

/// Одно событие с хука (без символа — только физика).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyEvent {
    pub kind: EventKind,
    pub vk: u16,
    pub scan: u16,
    pub injected: bool,
    pub extended: bool,
    pub time_ms: u32,
}

/// Буфер набранного слова по физическим VK.
///
/// Хранит последовательность VK printable-клавиш до разделителя. Не знает про
/// раскладку — символ получается снаружи через
/// [`vk_map`](crate::core::vk_map).
#[derive(Debug)]
pub struct WordBuffer {
    max_len: usize,
    vks: Vec<u16>,
    last_activity: Instant,
}

impl WordBuffer {
    /// Буфер с лимитом по умолчанию (64 клавиши).
    pub fn new() -> Self {
        Self::with_max_len(64)
    }

    /// Буфер с заданным лимитом длины слова.
    pub fn with_max_len(max_len: usize) -> Self {
        Self {
            max_len,
            vks: Vec::new(),
            last_activity: Instant::now(),
        }
    }

    /// Добавить VK в буфер (Backspace стирает последний).
    ///
    /// Модификаторы и разделители игнорируются; непечатные клавиши (стрелки,
    /// F-ряд) сбрасывают буфер — пользователь ушёл из слова.
    pub fn push(&mut self, vk: u16) {
        self.last_activity = Instant::now();
        if vk == VK_BACK {
            self.vks.pop();
            return;
        }
        if is_modifier(vk) || is_word_breaker(vk) {
            return;
        }
        if !is_printable_vk(vk) {
            self.clear();
            return;
        }
        if self.vks.len() >= self.max_len {
            self.vks.remove(0);
        }
        self.vks.push(vk);
    }

    /// Разделитель: вернуть накопленные VK и очистить буфер.
    pub fn on_breaker(&mut self) -> Vec<u16> {
        let word = std::mem::take(&mut self.vks);
        self.last_activity = Instant::now();
        word
    }

    /// Очистить буфер.
    pub fn clear(&mut self) {
        self.vks.clear();
        self.last_activity = Instant::now();
    }

    /// Снимок текущих VK.
    pub fn vks(&self) -> Vec<u16> {
        self.vks.clone()
    }

    /// Число накопленных клавиш.
    pub fn length(&self) -> usize {
        self.vks.len()
    }

    /// Секунд с последней активности.
    pub fn idle_seconds(&self) -> f64 {
        self.last_activity.elapsed().as_secs_f64()
    }
}

impl Default for WordBuffer {
    fn default() -> Self {
        Self::new()
    }
}

/// Состояние, разделяемое между [`KeyboardHook`] и потоком хука.
#[derive(Debug, Default)]
struct Shared {
    buffer: Mutex<WordBuffer>,
    mods_down: Mutex<HashSet<u16>>,
}

/// Провести событие через буфер слова; вернуть слово по разделителю.
///
/// Выделено отдельно: логика платформонезависима и покрыта тестами.
/// Ctrl/Alt-сочетания (Ctrl+C, Ctrl+Alt+L) — команды: буфер сбрасывается,
/// символ в слово не попадает. Shift не мешает набору (заглавные).
fn feed(shared: &Shared, kind: EventKind, vk: u16) -> Option<Vec<u16>> {
    if kind == EventKind::Down {
        let mods = shared.mods_down.lock().ok()?;
        if is_modifier(vk) {
            drop(mods);
            if let Ok(mut mods) = shared.mods_down.lock() {
                mods.insert(vk);
            }
            return None;
        }
        let ctrl_alt_down = is_ctrl_alt_mod(&mods);
        drop(mods);
        let mut buffer = shared.buffer.lock().ok()?;
        if is_word_breaker(vk) {
            let word = buffer.on_breaker();
            return if word.is_empty() { None } else { Some(word) };
        }
        if ctrl_alt_down {
            buffer.clear();
            return None;
        }
        buffer.push(vk);
        None
    } else if let Ok(mut mods) = shared.mods_down.lock() {
        mods.remove(&vk);
        None
    } else {
        None
    }
}

/// Обработчик события хука: `(событие, VK слова по разделителю | None)`.
///
/// `Send + Sync`: Runtime держит хук за `Arc` (трей/опрос буфера обращаются
/// к нему из своих потоков), а колбэк живёт внутри хука.
type OnEvent = Box<dyn FnMut(&KeyEvent, Option<&[u16]>) + Send + Sync>;

/// Ошибка запуска хука.
#[derive(Debug)]
pub enum HookError {
    /// Не удалось создать поток хука.
    Spawn(String),
    /// Хук не установился за 5 с.
    Timeout,
    /// `SetWindowsHookExW` завершился с ошибкой.
    Install(String),
}

impl std::fmt::Display for HookError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HookError::Spawn(e) => write!(f, "не удалось создать поток хука: {e}"),
            HookError::Timeout => write!(f, "не удалось установить WH_KEYBOARD_LL за 5 с"),
            HookError::Install(e) => write!(f, "WH_KEYBOARD_LL не установлен: {e}"),
        }
    }
}

impl std::error::Error for HookError {}

/// `WH_KEYBOARD_LL` в отдельном потоке + [`WordBuffer`].
///
/// Обработчик [`on_event`](KeyboardHook::on_event) вызывается в потоке хука на
/// каждое событие; если на down сработал разделитель слова, вторым аргументом
/// приходит список VK слова (без самого разделителя).
///
/// [`start`](KeyboardHook::start) доступен только на Windows; на других
/// платформах остаётся платформонезависимая логика (`feed_buffer` и буфер) для
/// тестов.
pub struct KeyboardHook {
    shared: Arc<Shared>,
    ignore_injected: bool,
    hung_timeout_ms: u32,
    on_event: Option<OnEvent>,
    #[cfg(windows)]
    thread: Option<HookThread>,
}

/// Запущенный поток хука: Windows thread id для остановки + handle.
#[cfg(windows)]
struct HookThread {
    thread_id: u32,
    handle: std::thread::JoinHandle<()>,
}

impl KeyboardHook {
    /// Хук с настройками по умолчанию: injected-события игнорируются,
    /// таймаут обработчика 50 мс.
    pub fn new() -> Self {
        Self {
            shared: Arc::new(Shared::default()),
            ignore_injected: true,
            hung_timeout_ms: 50,
            on_event: None,
            #[cfg(windows)]
            thread: None,
        }
    }

    /// Игнорировать injected-события (наши собственные SendInput)?
    pub fn ignore_injected(mut self, ignore: bool) -> Self {
        self.ignore_injected = ignore;
        self
    }

    /// Лимит времени обработчика в мс (после — предупреждение в stderr).
    pub fn hung_timeout_ms(mut self, ms: u32) -> Self {
        self.hung_timeout_ms = ms;
        self
    }

    /// Обработчик событий хука.
    pub fn on_event<F>(mut self, f: F) -> Self
    where
        F: FnMut(&KeyEvent, Option<&[u16]>) + Send + Sync + 'static,
    {
        self.on_event = Some(Box::new(f));
        self
    }

    /// Буфер набранного слова (для тестов и диагностики).
    pub fn buffer_vks(&self) -> Vec<u16> {
        self.shared
            .buffer
            .lock()
            .map(|b| b.vks())
            .unwrap_or_default()
    }

    /// Длина буфера слова.
    pub fn buffer_len(&self) -> usize {
        self.shared.buffer.lock().map(|b| b.length()).unwrap_or(0)
    }

    /// Провести событие через буфер слова; вернуть слово по разделителю.
    ///
    /// Та же логика, что и внутри хука, — платформонезависима.
    pub fn feed_buffer(&self, kind: EventKind, vk: u16) -> Option<Vec<u16>> {
        feed(&self.shared, kind, vk)
    }

    /// Хук запущен?
    pub fn is_running(&self) -> bool {
        #[cfg(windows)]
        {
            self.thread.is_some()
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    /// Остановить хук (безопасно вызывать и без запуска).
    pub fn stop(&mut self) {
        #[cfg(windows)]
        {
            self.stop_windows();
        }
    }

    /// Запустить хук: отдельный поток + message loop.
    #[cfg(windows)]
    pub fn start(&mut self) -> Result<(), HookError> {
        if self.thread.is_some() {
            return Ok(());
        }
        let (tx, rx) = std::sync::mpsc::channel::<(u32, Result<(), String>)>();
        let shared = Arc::clone(&self.shared);
        let ignore_injected = self.ignore_injected;
        let hung_timeout_ms = self.hung_timeout_ms;
        let on_event = self
            .on_event
            .take()
            .unwrap_or_else(|| Box::new(|_: &KeyEvent, _: Option<&[u16]>| ()));
        let handle = std::thread::Builder::new()
            .name("kb-hook".to_string())
            .spawn(move || {
                platform::run(shared, ignore_injected, hung_timeout_ms, on_event, tx);
            })
            .map_err(|e| HookError::Spawn(e.to_string()))?;
        let (thread_id, result) = rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .map_err(|_| HookError::Timeout)?;
        match result {
            Ok(()) => {
                self.thread = Some(HookThread { thread_id, handle });
                Ok(())
            }
            Err(e) => {
                let _ = handle.join();
                Err(HookError::Install(e))
            }
        }
    }

    #[cfg(windows)]
    fn stop_windows(&mut self) {
        if let Some(t) = self.thread.take() {
            // разбудить GetMessage-цикл: PostThreadMessage WM_QUIT в поток хука
            unsafe {
                crate::win::ffi::PostThreadMessageW(t.thread_id, crate::win::ffi::WM_QUIT, 0, 0)
            };
            let _ = t.handle.join();
        }
    }
}

impl Default for KeyboardHook {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for KeyboardHook {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Язык раскладки активного окна (`en`/`ru`) или `None`.
///
/// LANGID: младшие 10 бит HKL. 0x0409 = en-US, 0x0419 = ru-RU. На других
/// платформах и для прочих раскладок — `None`.
pub fn foreground_layout() -> Option<Language> {
    #[cfg(windows)]
    {
        platform::foreground_layout()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Windows-специфика: установка хука, message loop, диспетчеризация событий.
#[cfg(windows)]
mod platform {
    use super::{EventKind, KeyEvent, OnEvent, Shared, feed};
    use crate::core::layout::Language;
    use crate::win::ffi::*;
    use crate::win::send_input;
    use std::cell::RefCell;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::Arc;
    use std::sync::mpsc::Sender;
    use std::time::Instant;

    /// Обработчик внутри потока хука (без `Send`: живёт в TLS).
    type ThreadOnEvent = Box<dyn FnMut(&KeyEvent, Option<&[u16]>)>;

    /// Контекст хука: живёт в TLS потока хука, потому что `WH_KEYBOARD_LL`
    /// вызывает процедуру в контексте потока, установившего хук.
    struct HookContext {
        shared: Arc<Shared>,
        ignore_injected: bool,
        hung_timeout_ms: u32,
        on_event: ThreadOnEvent,
    }

    thread_local! {
        static CONTEXT: RefCell<Option<HookContext>> = const { RefCell::new(None) };
    }

    /// Тело потока хука: установить контекст и хук, отчитаться через канал,
    /// крутить message loop до `WM_QUIT`, снять хук.
    pub(super) fn run(
        shared: Arc<Shared>,
        ignore_injected: bool,
        hung_timeout_ms: u32,
        on_event: OnEvent,
        ready: Sender<(u32, Result<(), String>)>,
    ) {
        let thread_id = unsafe { GetCurrentThreadId() };
        CONTEXT.with(|c| {
            *c.borrow_mut() = Some(HookContext {
                shared: Arc::clone(&shared),
                ignore_injected,
                hung_timeout_ms,
                on_event,
            });
        });

        let hook = unsafe {
            SetWindowsHookExW(
                WH_KEYBOARD_LL,
                Some(low_level_keyboard_proc),
                GetModuleHandleW(std::ptr::null()),
                0,
            )
        };
        if hook.is_null() {
            let err = unsafe { GetLastError() };
            let _ = ready.send((
                thread_id,
                Err(format!("SetWindowsHookExW: GetLastError={err}")),
            ));
            CONTEXT.with(|c| *c.borrow_mut() = None);
            return;
        }
        let _ = ready.send((thread_id, Ok(())));

        // message loop — обязателен для LL-хука: GetMessage и вызывает процедуру
        let mut msg = MSG::default();
        loop {
            let r = unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) };
            if r <= 0 {
                break; // 0 — WM_QUIT, -1 — ошибка
            }
        }
        unsafe { UnhookWindowsHookEx(hook) };
        CONTEXT.with(|c| *c.borrow_mut() = None);
    }

    /// Процедура хука: разбор события и вызов обработчика; всегда передаёт
    /// событие дальше по цепочке.
    unsafe extern "system" fn low_level_keyboard_proc(
        code: i32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if code == HC_ACTION {
            CONTEXT.with(|c| {
                if let Ok(mut guard) = c.try_borrow_mut() {
                    if let Some(context) = guard.as_mut() {
                        handle_event(context, wparam, lparam);
                    }
                }
            });
        }
        unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
    }

    /// Разбор одного события: injected-фильтр, отмена активной замены,
    /// прокорм буфера слова и вызов пользовательского обработчика.
    fn handle_event(ctx: &mut HookContext, wparam: WPARAM, lparam: LPARAM) {
        // safety: lParam указывает на KBDLLHOOKSTRUCT на время вызова процедуры
        let kb = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
        let injected = kb.flags & LLKHF_INJECTED != 0;
        if ctx.ignore_injected && injected {
            return;
        }
        let kind = if wparam == WM_KEYUP as WPARAM || wparam == WM_SYSKEYUP as WPARAM {
            EventKind::Up
        } else {
            EventKind::Down
        };
        let event = KeyEvent {
            kind,
            vk: kb.vkCode as u16,
            scan: kb.scanCode as u16,
            injected,
            extended: kb.flags & LLKHF_EXTENDED != 0,
            time_ms: kb.time,
        };

        // если идёт автозамена — любое живое нажатие отменяет её
        if kind == EventKind::Down && !injected {
            send_input::cancel_active_replacement();
        }

        let word_vks = feed(&ctx.shared, event.kind, event.vk);

        let started = Instant::now();
        let result = catch_unwind(AssertUnwindSafe(|| {
            (ctx.on_event)(&event, word_vks.as_deref())
        }));
        if result.is_err() {
            eprintln!("pswitcher: паника в обработчике хука клавиатуры");
        }
        if started.elapsed().as_millis() as u64 > u64::from(ctx.hung_timeout_ms) {
            eprintln!(
                "pswitcher: обработчик хука занял {} ms (лимит {} ms)",
                started.elapsed().as_millis(),
                ctx.hung_timeout_ms
            );
        }
    }

    /// Язык раскладки активного окна (en/ru) или None.
    pub(super) fn foreground_layout() -> Option<Language> {
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_null() {
                return None;
            }
            let tid = GetWindowThreadProcessId(hwnd, std::ptr::null_mut());
            let hkl = GetKeyboardLayout(tid) as usize;
            let lang_id = (hkl & 0xFFFF) as u32;
            match lang_id {
                LANG_EN_US => Some(Language::En),
                LANG_RU_RU => Some(Language::Ru),
                // другие раскладки пока не поддерживаем явно
                _ => None,
            }
        }
    }
}
