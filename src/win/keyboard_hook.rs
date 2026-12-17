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
use crate::win::focus::FocusContext;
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

/// Набранное слово к моменту разделителя: VK-коды и посимвольный регистр.
///
/// `uppers[i]` — была ли i-я клавиша набрана как заглавная (Shift XOR
/// CapsLock): буфер хранит физические VK, а регистр нужен автозамене для
/// переноса шаблона на замену («GHBDTN» → «ПРИВЕТ», Python-баг #42).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WordChunk {
    pub vks: Vec<u16>,
    pub uppers: Vec<bool>,
}

impl WordChunk {
    /// Слово пустое?
    pub fn is_empty(&self) -> bool {
        self.vks.is_empty()
    }
}

/// Буфер набранного слова по физическим VK.
///
/// Хранит последовательность VK printable-клавиш до разделителя и параллельно
/// признак «набрано заглавными» для каждой клавиши. Не знает про раскладку —
/// символ получается снаружи через [`vk_map`](crate::core::vk_map).
#[derive(Debug)]
pub struct WordBuffer {
    max_len: usize,
    vks: Vec<u16>,
    uppers: Vec<bool>,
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
            uppers: Vec::new(),
            last_activity: Instant::now(),
        }
    }

    /// Добавить VK в буфер (Backspace стирает последний).
    ///
    /// Модификаторы и разделители игнорируются; непечатные клавиши (стрелки,
    /// F-ряд) сбрасывают буфер — пользователь ушёл из слова. `upper` — была
    /// ли клавиша набрана заглавной (Shift XOR CapsLock).
    pub fn push(&mut self, vk: u16, upper: bool) {
        self.last_activity = Instant::now();
        if vk == VK_BACK {
            self.vks.pop();
            self.uppers.pop();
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
            self.uppers.remove(0);
        }
        self.vks.push(vk);
        self.uppers.push(upper);
    }

    /// Разделитель: вернуть накопленное слово и очистить буфер.
    pub fn on_breaker(&mut self) -> WordChunk {
        let word = WordChunk {
            vks: std::mem::take(&mut self.vks),
            uppers: std::mem::take(&mut self.uppers),
        };
        self.last_activity = Instant::now();
        word
    }

    /// Очистить буфер.
    pub fn clear(&mut self) {
        self.vks.clear();
        self.uppers.clear();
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
/// символ в слово не попадает. Shift не мешает набору — он переносится в
/// `uppers` слова (заглавные). `caps_on` — текущее состояние CapsLock
/// (тумблер отслеживает поток хука); смена фокуса/каретки (`ctx_changed`)
/// сбрасывает буфер ДО разделителя: слово, набранное до клика, не должно
/// запускать замену в новом месте (Outlook 2016, Python-баг #38).
fn feed(
    shared: &Shared,
    kind: EventKind,
    vk: u16,
    caps_on: bool,
    ctx_changed: bool,
) -> Option<WordChunk> {
    if kind == EventKind::Up {
        if let Ok(mut mods) = shared.mods_down.lock() {
            mods.remove(&vk);
        }
        return None;
    }
    // снимок модификаторов одним локом: Shift — регистр буквы,
    // Ctrl/Alt — признак «команда, а не буква слова»
    let (shift_held, ctrl_alt_down) = {
        let mods = shared.mods_down.lock().ok()?;
        let shift = mods
            .iter()
            .any(|&m| matches!(m, VK_SHIFT | VK_LSHIFT | VK_RSHIFT));
        (shift, is_ctrl_alt_mod(&mods))
    };
    if is_modifier(vk) {
        if let Ok(mut mods) = shared.mods_down.lock() {
            mods.insert(vk);
        }
        return None;
    }
    let mut buffer = shared.buffer.lock().ok()?;
    if ctx_changed {
        // клик/переход в другое поле: набранное слово умерло
        buffer.clear();
    }
    if is_word_breaker(vk) {
        let word = buffer.on_breaker();
        return if word.is_empty() { None } else { Some(word) };
    }
    // Ctrl/Alt-сочетания — команды, не буквы слова
    if ctrl_alt_down {
        buffer.clear();
        return None;
    }
    buffer.push(vk, shift_held ^ caps_on);
    None
}

/// Логика проглатывания пробела-инициатора автозамены.
///
/// Платформонезависимая (покрыта тестами): keydown пробела, запустивший
/// автозамену, проглатывается вместе с парным keyup — приложению не нужны
/// ни сам пробел (иначе он гоняется с инжектированными Backspace и стирание
/// может задеть предыдущее слово), ни «сиротский» WM_KEYUP без WM_KEYDOWN.
#[derive(Debug, Default)]
pub struct SpaceSwallowTracker {
    await_space_up: bool,
}

impl SpaceSwallowTracker {
    /// Проглотить ли событие: запрошено хуком (`requested`) или это keyup
    /// пробела, чей keydown уже был проглочен.
    ///
    /// Пока ждём парный keyup, проглатываются и autorepeat-keydown
    /// удержанного пробела: приложение не должно получить повторы
    /// «съеденного» нажатия. Потерянный keyup (перевешивание хука системой)
    /// самолечится первым же следующим пробелом: его keyup закроет ожидание.
    pub fn decide(&mut self, kind: EventKind, vk: u16, requested: bool) -> bool {
        if vk != VK_SPACE {
            return requested;
        }
        if self.await_space_up {
            if kind == EventKind::Up {
                self.await_space_up = false;
            }
            return true;
        }
        if requested && kind == EventKind::Down {
            self.await_space_up = true;
        }
        requested
    }
}

/// Обработчик события хука: `(событие, слово по разделителю, контекст
/// фокуса на keydown) -> проглотить ли событие`.
///
/// `Send + Sync`: Runtime держит хук за `Arc` (трей/опрос буфера обращаются
/// к нему из своих потоков), а колбэк живёт внутри хука. Возврат `true`
/// проглатывает событие (приложение его не получит) — так пробел, запустивший
/// автозамену, не доставляется приложению и не гоняется с Backspace.
type OnEvent =
    Box<dyn FnMut(&KeyEvent, Option<&WordChunk>, Option<FocusContext>) -> bool + Send + Sync>;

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
/// приходит слово (VK + посимвольный регистр), третьим — контекст фокуса
/// (`None` на keyup). Возврат `true` проглатывает событие — так работает
/// проглатывание пробела-инициатора автозамены.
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

    /// Обработчик событий хука: возвращает `true`, чтобы проглотить событие.
    pub fn on_event<F>(mut self, f: F) -> Self
    where
        F: FnMut(&KeyEvent, Option<&WordChunk>, Option<FocusContext>) -> bool
            + Send
            + Sync
            + 'static,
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
    /// Та же логика, что и внутри хука, — платформонезависима. `caps_on` —
    /// состояние CapsLock, `ctx_changed` — смена фокуса/каретки с прошлого
    /// нажатия (сбрасывает буфер).
    pub fn feed_buffer(
        &self,
        kind: EventKind,
        vk: u16,
        caps_on: bool,
        ctx_changed: bool,
    ) -> Option<WordChunk> {
        feed(&self.shared, kind, vk, caps_on, ctx_changed)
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
        let on_event = self.on_event.take().unwrap_or_else(|| {
            Box::new(|_: &KeyEvent, _: Option<&WordChunk>, _: Option<FocusContext>| false)
        });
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
    use super::{EventKind, KeyEvent, OnEvent, Shared, VK_CAPITAL, feed};
    use crate::core::layout::Language;
    use crate::win::ffi::*;
    use crate::win::focus::{FocusChangeDetector, FocusContext, get_focus_context};
    use crate::win::send_input;
    use std::cell::RefCell;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::Arc;
    use std::sync::mpsc::Sender;
    use std::time::Instant;

    use super::SpaceSwallowTracker;

    /// Обработчик внутри потока хука (без `Send`: живёт в TLS).
    type ThreadOnEvent =
        Box<dyn FnMut(&KeyEvent, Option<&super::WordChunk>, Option<FocusContext>) -> bool>;

    /// Контекст хука: живёт в TLS потока хука, потому что `WH_KEYBOARD_LL`
    /// вызывает процедуру в контексте потока, установившего хук.
    struct HookContext {
        shared: Arc<Shared>,
        ignore_injected: bool,
        hung_timeout_ms: u32,
        on_event: ThreadOnEvent,
        /// Сброс слова по смене фокуса/каретки (клики мышью между полями).
        focus: FocusChangeDetector,
        /// Проглатывание пробела-инициатора автозамены и его keyup.
        swallow: SpaceSwallowTracker,
        /// Состояние CapsLock (тумблер; начальное — из GetKeyState).
        caps_on: bool,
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
        // начальное состояние CapsLock: тумблер глобальный, дальше
        // отслеживается по VK_CAPITAL в потоке хука
        let caps_on = unsafe { GetKeyState(VK_CAPITAL as i32) & 1 } != 0;
        CONTEXT.with(|c| {
            *c.borrow_mut() = Some(HookContext {
                shared: Arc::clone(&shared),
                ignore_injected,
                hung_timeout_ms,
                on_event,
                focus: FocusChangeDetector::default(),
                swallow: SpaceSwallowTracker::default(),
                caps_on,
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

    /// Процедура хука: разбор события и вызов обработчика; возвращает 1
    /// («проглотить»), если обработчик запросил проглатывание — пробел,
    /// запустивший автозамену, не доходит до приложения, и его Backspace
    /// не гоняются с исходным пробелом.
    unsafe extern "system" fn low_level_keyboard_proc(
        code: i32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if code == HC_ACTION {
            let mut swallow = false;
            CONTEXT.with(|c| {
                if let Ok(mut guard) = c.try_borrow_mut() {
                    if let Some(context) = guard.as_mut() {
                        swallow = handle_event(context, wparam, lparam);
                    }
                }
            });
            if swallow {
                return 1;
            }
        }
        unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
    }

    /// Разбор одного события: injected-фильтр, отмена активной замены,
    /// контекст фокуса, прокорм буфера слова и вызов обработчика.
    /// Возврат `true` — проглотить событие.
    fn handle_event(ctx: &mut HookContext, wparam: WPARAM, lparam: LPARAM) -> bool {
        // safety: lParam указывает на KBDLLHOOKSTRUCT на время вызова процедуры
        let kb = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
        let injected = kb.flags & LLKHF_INJECTED != 0;
        if ctx.ignore_injected && injected {
            return false;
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

        // контекст фокуса читается только на keydown: смена поля/прыжок
        // каретки между нажатиями сбрасывают буфер слова ДО разделителя —
        // слово, набранное до клика, не должно заменяться в новом месте
        let (focus_ctx, ctx_changed) = if kind == EventKind::Down {
            let focus = get_focus_context();
            let changed = ctx.focus.note(focus);
            (focus, changed)
        } else {
            (None, false)
        };

        // CapsLock — тумблер, отслеживаем по VK_CAPITAL
        if kind == EventKind::Down && event.vk == VK_CAPITAL {
            ctx.caps_on = !ctx.caps_on;
        }

        let word_chunk = feed(&ctx.shared, event.kind, event.vk, ctx.caps_on, ctx_changed);

        let started = Instant::now();
        let result = catch_unwind(AssertUnwindSafe(|| {
            (ctx.on_event)(&event, word_chunk.as_ref(), focus_ctx)
        }));
        let requested = match result {
            Ok(swallow) => swallow,
            Err(_) => {
                eprintln!("pswitcher: паника в обработчике хука клавиатуры");
                false
            }
        };
        if started.elapsed().as_millis() as u64 > u64::from(ctx.hung_timeout_ms) {
            eprintln!(
                "pswitcher: обработчик хука занял {} ms (лимит {} ms)",
                started.elapsed().as_millis(),
                ctx.hung_timeout_ms
            );
        }
        ctx.swallow.decide(event.kind, event.vk, requested)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_buffer_tracks_uppers() {
        let mut b = WordBuffer::new();
        b.push('G' as u16, true);
        b.push('H' as u16, false);
        b.push('B' as u16, false);
        let chunk = b.on_breaker();
        assert_eq!(chunk.vks, vec!['G' as u16, 'H' as u16, 'B' as u16]);
        assert_eq!(chunk.uppers, vec![true, false, false]);
    }

    #[test]
    fn backspace_pops_uppers_too() {
        let mut b = WordBuffer::new();
        b.push('A' as u16, true);
        b.push('B' as u16, false);
        b.push(VK_BACK, false);
        let chunk = b.on_breaker();
        assert_eq!(chunk.vks, vec!['A' as u16]);
        assert_eq!(chunk.uppers, vec![true]);
    }

    #[test]
    fn shift_down_marks_upper() {
        let shared = Shared::default();
        // Shift зажат (down до букв): G — заглавная
        feed(&shared, EventKind::Down, VK_LSHIFT, false, false);
        feed(&shared, EventKind::Down, 'G' as u16, false, false);
        // Shift отпущен: H — строчная
        feed(&shared, EventKind::Up, VK_LSHIFT, false, false);
        feed(&shared, EventKind::Down, 'H' as u16, false, false);
        let chunk = feed(&shared, EventKind::Down, VK_SPACE, false, false).unwrap();
        assert_eq!(chunk.vks, vec!['G' as u16, 'H' as u16]);
        assert_eq!(chunk.uppers, vec![true, false]);
    }

    #[test]
    fn caps_lock_marks_upper() {
        let shared = Shared::default();
        feed(&shared, EventKind::Down, 'A' as u16, true, false);
        let chunk = feed(&shared, EventKind::Down, VK_SPACE, true, false).unwrap();
        assert_eq!(chunk.vks, vec!['A' as u16]);
        assert_eq!(chunk.uppers, vec![true]);
        // CapsLock выключен — строчные
        let shared = Shared::default();
        feed(&shared, EventKind::Down, 'A' as u16, false, false);
        let chunk = feed(&shared, EventKind::Down, VK_SPACE, false, false).unwrap();
        assert_eq!(chunk.uppers, vec![false]);
    }

    #[test]
    fn shift_xor_caps() {
        let shared = Shared::default();
        // Shift + CapsLock вместе дают строчную (как на настоящей клавиатуре)
        feed(&shared, EventKind::Down, VK_LSHIFT, true, false);
        feed(&shared, EventKind::Down, 'X' as u16, true, false);
        let chunk = feed(&shared, EventKind::Down, VK_SPACE, true, false).unwrap();
        assert_eq!(chunk.uppers, vec![false]);
    }

    #[test]
    fn focus_change_clears_buffer_before_breaker() {
        let shared = Shared::default();
        feed(&shared, EventKind::Down, 'O' as u16, false, false);
        feed(&shared, EventKind::Down, 'K' as u16, false, false);
        // клик мышью в другое поле (детектор увидел смену), затем пробел
        let chunk = feed(&shared, EventKind::Down, VK_SPACE, false, true);
        assert!(chunk.is_none(), "слово до клика не должно возвращаться");
        assert_eq!(shared.buffer.lock().unwrap().length(), 0);
    }

    #[test]
    fn swallow_tracker_full_cycle() {
        let mut t = SpaceSwallowTracker::default();
        // keydown пробела, запустивший автозамену: проглотить
        assert!(t.decide(EventKind::Down, VK_SPACE, true));
        // autorepeat удержанного пробела: тоже проглотить
        assert!(t.decide(EventKind::Down, VK_SPACE, false));
        // парный keyup: проглотить и закрыть ожидание
        assert!(t.decide(EventKind::Up, VK_SPACE, false));
        // следующий пробел живёт обычной жизнью
        assert!(!t.decide(EventKind::Down, VK_SPACE, false));
    }

    #[test]
    fn swallow_tracker_only_space() {
        let mut t = SpaceSwallowTracker::default();
        // обычная клавиша: решение = запрос
        assert!(!t.decide(EventKind::Down, 'A' as u16, false));
        assert!(t.decide(EventKind::Down, 'A' as u16, true));
        // пробел, не запустивший замену, не глотается
        assert!(!t.decide(EventKind::Up, VK_SPACE, false));
    }
}
