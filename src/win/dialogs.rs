//! Диалоги этапа 5: окно подтверждения правок, окно настроек, окно буфера
//! обмена и шаблонов (только Windows, чистый Win32: `CreateWindowExW`,
//! стандартные контролы button/edit/scrollbar).
//!
//! Логика (состав, подписи, дифф, галочки) — в [`crate::ui`]; здесь только
//! создание окон, раскладка контролов и циклы сообщений. Результаты
//! возвращаются значениями (применять правки / нет; изменённые настройки) —
//! решения по-прежнему за ядром/runtime.
//!
//! Окно подтверждения (задача 17): «исходный ↔ исправленный» с живым
//! пересчётом результата, галочки на правки, предупреждение о слишком
//! многих правках. Окно настроек (задача 16): автозамена, хоткеи,
//! онлайн-проверка, AI-профиль, исключения, словари. Окно буфера обмена
//! (задача 18): список истории (текст+изображения) с закреплением/удалением,
//! вставка; список шаблонов с вставкой.
//!
//! Вне Windows всё тело модуля отсутствует — окнам нужен Win32.

use crate::core::settings::Settings;
use crate::ui::ConfirmationModel;
use crate::win::ffi::*;
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// Диалог подтверждения правок: вернуть текст с отмеченными правками.
///
/// `None` — пользователь отменил («Оставить как есть»). Окно модальное;
/// сигнатура повторяет `PySide6`-версию P_Switcher (original, edits, warning).
///
/// Диалог всегда открывается в выделенном потоке: вызывающий (поток фоновой
/// проверки) блокируется до ответа, но ни хук, ни трей не крутят вложенный
/// цикл сообщений.
pub fn confirm_edits(model: &ConfirmationModel) -> Option<String> {
    // сериализация: второе окно подтверждения ждёт закрытия первого, а не
    // открывается поверх (фоновые проверки идут в своих потоках)
    static SERIAL: Mutex<()> = Mutex::new(());
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let model = model.clone();
    run_dialog_blocking(move || DialogRunner::new(ConfirmDialog::new(&model)).run()).flatten()
}

/// Окно настроек: показать текущие, вернуть изменённые (блокирующий вариант —
/// тесты и диагностика; трей использует [`edit_settings_detached`]).
///
/// `None` — отмена. Разделы (вкладки по вертикали, единый скролл):
/// автозамена, горячие клавиши, онлайн-проверка, AI-подключения,
/// исключения, словари, шаблоны, буфер обмена.
pub fn edit_settings(settings: &Settings) -> Option<Settings> {
    let settings = settings.clone();
    run_dialog_blocking(move || DialogRunner::new(SettingsDialog::new(&settings)).run()).flatten()
}

/// Открыть окно настроек в выделенном потоке, не блокируя вызывающего (трей).
///
/// Повторное открытие, пока окно живо, игнорируется (возврат `false`) —
/// второе окно того же класса не создаётся. По кнопке «Сохранить» в потоке
/// окна вызывается `on_saved` с новыми настройками (применять их —
/// решение вызывающего, обычно `runtime.apply_settings`).
///
/// Раньше цикл сообщений окна крутился в потоке трея внутри обработчика
/// меню: любая задержка/паника там замораживала или убивала трей, а вызов
/// `runtime.settings()` перед окном блокировался навсегда, если мьютекс
/// состояния держала фоновая проверка, — «программа падает, экран настроек
/// не появляется». Теперь окно живёт своей нитью и трей остаётся живым.
pub fn edit_settings_detached(
    settings: &Settings,
    on_saved: impl FnOnce(Settings) + Send + 'static,
) -> bool {
    static OPEN: AtomicBool = AtomicBool::new(false);
    if !take_slot(&OPEN) {
        crate::core::logging::global()
            .info("окно настроек уже открыто — повторный запрос игнорируется");
        return false; // окно уже открыто
    }
    let settings = settings.clone();
    let spawned = std::thread::Builder::new()
        .name("pswitch-settings".into())
        .spawn(move || {
            let _slot = SlotGuard(&OPEN);
            // паника в этом потоке ВНЕ wnd_proc (например, в подгонке размера
            // окна после CreateWindowExW) раньше молча убивала поток: окно
            // разрушалось («мигнуло и исчезло»), в журнале — ни строки.
            // Перехват: сообщение об ошибке в журнал + на экран
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                crate::core::logging::global().info("открываю окно настроек (отдельный поток)");
                let out = DialogRunner::new(SettingsDialog::new(&settings)).run();
                crate::core::logging::global().info(&format!(
                    "окно настроек закрыто: применено={}",
                    out.is_some()
                ));
                out
            }));
            match result {
                Ok(Some(new)) => on_saved(new),
                Ok(None) => {}
                Err(err) => {
                    let text = panic_text(&err);
                    crate::core::logging::global().error(&format!(
                        "поток окна настроек погиб (паника вне wnd_proc): {text}"
                    ));
                    // видимая диагностика: без неё пользователь видит только
                    // «мигнуло и исчезло»
                    const MB_ICONERROR: DWORD = 0x0000_0010;
                    let box_text = wide_text(&format!(
                        "Окно настроек аварийно закрылось.\n\
                         Причина: {text}\n\
                         Журнал: %APPDATA%\\P_Switcher\\pswitch.log"
                    ));
                    let caption = wide_text("P_Switcher");
                    unsafe {
                        MessageBoxW(
                            std::ptr::null_mut(),
                            box_text.as_ptr(),
                            caption.as_ptr(),
                            MB_ICONERROR,
                        );
                    }
                }
            }
        });
    match spawned {
        Ok(_) => true,
        Err(_) => {
            OPEN.store(false, Ordering::Release);
            false
        }
    }
}

/// Окно буфера обмена и шаблонов (задача 18): история копирований
/// (текст/изображения, закрепление, удаление, поиск, вставка) и шаблоны.
///
/// Вставка записи — через runtime (буфер + Ctrl+V). Список перечитывается
/// кнопкой «Обновить» (перестроение снаружи message loop, как в P_Switcher).
/// Блокирующий вариант — тесты и диагностика; трей использует
/// [`clipboard_window_detached`].
pub fn clipboard_window(runtime: &crate::runtime::Runtime) {
    unsafe { set_clipboard_runtime(runtime as *const _) };
    let _bridge = ClipBridgeGuard;
    DialogRunner::new(ClipboardDialog::new(runtime)).run();
}

/// Открыть окно буфера обмена в выделенном потоке, не блокируя трей.
///
/// `Arc<Runtime>` переносится в поток окна и держит его живым всё время
/// работы окна: указатель моста `CLIPBOARD_RUNTIME` валиден, пока поток
/// существует (мост снимается строго раньше освобождения `Arc`).
/// Повторное открытие, пока окно живо, игнорируется (возврат `false`).
pub fn clipboard_window_detached(runtime: std::sync::Arc<crate::runtime::Runtime>) -> bool {
    static OPEN: AtomicBool = AtomicBool::new(false);
    if !take_slot(&OPEN) {
        return false; // окно уже открыто
    }
    let spawned = std::thread::Builder::new()
        .name("pswitch-clipboard".into())
        .spawn(move || {
            let _slot = SlotGuard(&OPEN);
            // та же защита, что и у окна настроек: паника вне wnd_proc не
            // должна молча убивать поток (окно «мигало и исчезало»)
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                let runtime: &crate::runtime::Runtime = runtime.as_ref();
                unsafe { set_clipboard_runtime(runtime as *const _) };
                // порядок разрушения (обратный объявлению): мост -> слот -> Arc
                let _bridge = ClipBridgeGuard;
                DialogRunner::new(ClipboardDialog::new(runtime)).run();
            }));
            if let Err(err) = result {
                crate::core::logging::global().error(&format!(
                    "поток окна буфера погиб (паника вне wnd_proc): {}",
                    panic_text(&err)
                ));
            }
        });
    match spawned {
        Ok(_) => true,
        Err(_) => {
            OPEN.store(false, Ordering::Release);
            false
        }
    }
}

// --- инфраструктура диалогов ---

/// Выполнить диалог в выделенном потоке и дождаться результата.
///
/// `None` — поток диалога не смог стартовать или погиб (паника вне wnd_proc):
/// трактуется как «отмена», процесс продолжает жить.
fn run_dialog_blocking<R: Send + 'static>(run: impl FnOnce() -> R + Send + 'static) -> Option<R> {
    let (tx, rx) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("pswitch-dialog".into())
        .spawn(move || {
            let _ = tx.send(run());
        });
    match spawned {
        Ok(handle) => {
            let _ = handle.join();
            rx.recv().ok()
        }
        Err(_) => None,
    }
}

/// Занять слот «окно этого класса уже открыто»: `false` — окно есть.
fn take_slot(slot: &AtomicBool) -> bool {
    !slot.swap(true, Ordering::AcqRel)
}

/// Возвращает слот при выходе из потока окна (в том числе при панике).
struct SlotGuard(&'static AtomicBool);
impl Drop for SlotGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// Снимает мост runtime при выходе из потока окна буфера (и при панике):
/// указатель `CLIPBOARD_RUNTIME` не должен пережить `Arc<Runtime>`.
struct ClipBridgeGuard;
impl Drop for ClipBridgeGuard {
    fn drop(&mut self) {
        if let Ok(mut slot) = CLIPBOARD_RUNTIME.lock() {
            *slot = None;
        }
    }
}

/// Общий каркас модального диалога: класс + окно + message loop.
struct DialogRunner<T> {
    state: T,
}

impl<T: DialogImpl> DialogRunner<T> {
    fn new(state: T) -> Self {
        Self { state }
    }

    /// Показать окно и крутить цикл до закрытия.
    fn run(mut self) -> T::Output {
        unsafe {
            let class_name: Vec<u16> = T::CLASS.encode_utf16().chain(std::iter::once(0)).collect();
            let hinstance = GetModuleHandleW(std::ptr::null_mut());
            let wc = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(T::wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinstance,
                hIcon: std::ptr::null_mut(),
                hCursor: LoadCursorW(std::ptr::null_mut(), 32512 as LPCWSTR),
                // Системная кисть «лицо кнопки» (COLOR_BTNFACE+1): без неё
                // WM_ERASEBKGND не рисует фон, и клиентская область остаётся
                // незакрашенной — «белый экран» окна диалога.
                hbrBackground: (COLOR_BTNFACE + 1) as HANDLE,
                lpszMenuName: std::ptr::null(),
                lpszClassName: class_name.as_ptr(),
            };
            RegisterClassW(&wc);
            let (title, w, h) = T::title_size(&self.state);
            let title16 = wide_text(&title);
            // центрирование: экран − окно / 2
            let sw = GetSystemMetrics(0); // SM_CXSCREEN
            let sh = GetSystemMetrics(1); // SM_CYSCREEN
            let x = (sw - w) / 2;
            let y = (sh - h) / 2;
            // Состояние устанавливаем ДО создания окна: WM_CREATE доставляется
            // внутри CreateWindowExW, и только при уже готовом STATE в TLS
            // wnd_proc вызовет build() и создаст контролы. Раньше состояние
            // ставилось после CreateWindowExW — build() не запускался, окно
            // открывалось пустым (белый экран панели настроек).
            STATE.with(|s| {
                *s.borrow_mut() = Some(Box::new(DialogState {
                    inner: &mut self.state as *mut T as *mut c_void,
                }))
            });
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                class_name.as_ptr(),
                title16.as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE, // поверх, с рамкой
                x.max(0),
                y.max(0),
                w,
                h,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinstance,
                std::ptr::null_mut(),
            );
            if hwnd.is_null() {
                // окно не создалось: снять состояние (иначе цикл не завершится
                // чисто) и вернуть «отмену»; причина — в журнал
                let err = GetLastError();
                crate::core::logging::global().warn(&format!(
                    "окно {:?} не создано: GetLastError={err}",
                    T::CLASS
                ));
                STATE.with(|s| *s.borrow_mut() = None);
                return self.state.result();
            }
            // Подгонка окна под фактический контент (build() отмерил высоту):
            // клиентская область -> размер окна с рамкой (AdjustWindowRect),
            // потолок — рабочая область экрана; не влезло — вертикальный
            // скролл (кнопки/разделы больше не остаются за границей окна).
            if let Some((cw, ch)) = self.state.desired_client_size() {
                let mut area = RECT::default();
                let has_area = SystemParametersInfoW(
                    SPI_GETWORKAREA,
                    0,
                    &mut area as *mut RECT as *mut c_void,
                    0,
                );
                let (max_w, max_h) = if has_area != 0 {
                    (
                        (area.right - area.left).max(320),
                        (area.bottom - area.top).max(240),
                    )
                } else {
                    (sw, sh)
                };
                let mut rect = RECT {
                    left: 0,
                    top: 0,
                    right: cw,
                    bottom: ch.min(max_h),
                };
                AdjustWindowRect(&mut rect, WS_OVERLAPPEDWINDOW, 0);
                let scrolled = ch > max_h;
                // при вертикальной полосе клиент ужимается по ширине на её
                // толщину (SM_CXVSCROLL=2) — расширяем окно, чтобы поля
                // шириной 530 не обрезались справа
                let mut ww = (rect.right - rect.left).min(max_w);
                if scrolled {
                    ww += GetSystemMetrics(2); // SM_CXVSCROLL
                }
                let wh = rect.bottom - rect.top;
                let x = (sw - ww) / 2;
                let y = (sh - wh) / 2;
                MoveWindow(hwnd, x.max(0), y.max(0), ww, wh, 0);
                if scrolled {
                    let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
                    SetWindowLongPtrW(hwnd, GWL_STYLE, style | WS_VSCROLL as isize);
                    SetWindowPos(
                        hwnd,
                        std::ptr::null_mut(),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
                    );
                }
                let client_h = ch.min(max_h);
                self.state.init_scroll(hwnd, client_h);
                crate::core::logging::global().info(&format!(
                    "окно {:?}: контент {cw}x{ch}, окно {ww}x{wh}, скролл: {scrolled}",
                    T::CLASS
                ));
            }
            ShowWindow(hwnd, SW_SHOW);
            UpdateWindow(hwnd); // немедленная отрисовка, без ожидания WM_PAINT
            // окно открыто из потока трея/фоновой проверки: без явного
            // перевода фокуса оно может остаться без ввода (фоновая замена
            // «пытается открыться и закрывается» выглядела так же); окно
            // процесса в foreground — перевод фокуса разрешён
            SetForegroundWindow(hwnd);
            SetFocus(hwnd);
            crate::core::logging::global().info(&format!("окно {:?} открыто", T::CLASS));
            let mut msg = MSG::default();
            loop {
                let r = GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0);
                if r <= 0 {
                    // -1 — ошибка очереди сообщений (не WM_QUIT): причина —
                    // в журнал; раньше цикл молча рвался, окно закрывалось
                    if r < 0 {
                        let err = GetLastError();
                        crate::core::logging::global()
                            .warn(&format!("GetMessage окна {:?}: ошибка {err}", T::CLASS));
                    } else {
                        // WM_QUIT в очереди потока диалога — не должно
                        // случаться (его публикует только трей/хук себе);
                        // фиксируем, чтобы увидеть, если начнётся
                        crate::core::logging::global().info(&format!(
                            "окно {:?}: WM_QUIT в очереди потока диалога",
                            T::CLASS
                        ));
                    }
                    break;
                }
                // try_borrow вместо borrow: при вложенном dispatch (SendMessage
                // из обработчика) borrow_mut ещё активен, и borrow() паниковал
                // бы — паника в цикле молча убивала бы поток (окно «мигало»)
                let dialog_closed = STATE.with(|s| {
                    s.try_borrow()
                        .map(|b| b.as_ref().is_none())
                        .unwrap_or(false)
                });
                TranslateMessage(&msg);
                // доставляем сообщение ДАЖЕ если диалог уже закрыт: раньше
                // уже извлечённое сообщение терялось (например, WM_TIMER)
                DispatchMessageW(&msg);
                if IsWindow(hwnd) == 0 {
                    crate::core::logging::global()
                        .info(&format!("окно {:?}: разрушено, цикл завершён", T::CLASS));
                    break; // окно разрушено — WM_QUIT от диалога не публикуем:
                    // попавший в очередь WM_QUIT остановил бы и трей
                }
                if dialog_closed {
                    crate::core::logging::global().info(&format!(
                        "окно {:?}: состояние снято до dispatch, цикл завершён",
                        T::CLASS
                    ));
                    break;
                }
            }
            // гарантированная уборка на любом пути выхода (в т.ч. WM_QUIT):
            // разрушить окно и снять состояние, иначе TLS останется с указателем
            // на умерший стек DialogRunner
            if IsWindow(hwnd) != 0 {
                DestroyWindow(hwnd); // WM_DESTROY снимет STATE
            }
            STATE.with(|s| *s.borrow_mut() = None);
            self.state.result()
        }
    }
}

/// Состояние активного диалога (в TLS, ptr на T).
struct DialogState {
    inner: *mut c_void,
}

thread_local! {
    static STATE: std::cell::RefCell<Option<Box<DialogState>>> =
        const { std::cell::RefCell::new(None) };
}

/// Что должен уметь диалог.
trait DialogImpl: Sized {
    /// Имя класса окна (уникальное).
    const CLASS: &'static str;
    /// Заголовок и размер (w, h).
    fn title_size(&self) -> (String, i32, i32);

    /// Создать контролы (вызывается в WM_NCCREATE..WM_CREATE).
    fn build(&mut self, hwnd: HWND);
    /// Процедура окна: команды контролов.
    fn on_command(&mut self, hwnd: HWND, cmd: i32);
    /// Желаемый размер клиентской области после `build` (None — не менять).
    ///
    /// Окно настроек отмеряет контент при создании контролов: высота окна
    /// подгоняется под фактический контент (с потолком — рабочая область
    /// экрана), иначе нижние разделы и кнопки остаются за границей окна.
    fn desired_client_size(&self) -> Option<(i32, i32)> {
        None
    }
    /// Настроить вертикальный скролл под фактическую клиентскую область.
    fn init_scroll(&mut self, _hwnd: HWND, _client_h: i32) {}
    /// Вертикальный скролл контента (WM_VSCROLL, wparam — код/позиция).
    fn on_vscroll(&mut self, _hwnd: HWND, _wparam: WPARAM) {}
    /// Пересчитать скролл под новый размер окна (WM_SIZE).
    fn on_size(&mut self, _hwnd: HWND) {}
    /// Результат после закрытия.
    type Output;
    fn result(self) -> Self::Output;
    /// Единая процедура (закрывает окно на Esc/кнопку «Готово»).
    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: UINT,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_CREATE => {
                // паника внутри wnd_proc (extern "system") уводит процесс в
                // abort: перехватываем, пишем в журнал и закрываем окно
                let ok = guarded(hwnd, "создание контролов", |d: &mut Self| d.build(hwnd));
                if !ok {
                    // окно иначе «мигает и исчезает» без объяснений: показать
                    // причину пользователю (в release stderr — NUL), затем
                    // закрыть; окно-владелец не назначаем — WM_CREATE ещё
                    // внутри CreateWindowExW
                    const MB_ICONERROR: DWORD = 0x0000_0010;
                    let text = wide_text(
                        "Не удалось создать окно (сбой при построении интерфейса).\n\
                         Подробности: журнал %APPDATA%\\P_Switcher\\pswitch.log",
                    );
                    let caption = wide_text("P_Switcher");
                    unsafe {
                        MessageBoxW(
                            std::ptr::null_mut(),
                            text.as_ptr(),
                            caption.as_ptr(),
                            MB_ICONERROR,
                        );
                        PostMessageW(hwnd, WM_CLOSE, 0, 0);
                    }
                }
                0
            }
            WM_COMMAND => {
                let cmd = (wparam & 0xFFFF) as i32;
                guarded(hwnd, "команда диалога", |d: &mut Self| {
                    d.on_command(hwnd, cmd)
                });
                0
            }
            WM_VSCROLL => {
                guarded(hwnd, "скролл диалога", |d: &mut Self| {
                    d.on_vscroll(hwnd, wparam)
                });
                0
            }
            WM_SIZE => {
                guarded(
                    hwnd,
                    "изменение размера диалога",
                    |d: &mut Self| d.on_size(hwnd),
                );
                0
            }
            WM_CLOSE => {
                // крестик/Alt+F4: снять состояние и разрушить окно. Важно:
                // DestroyWindow — строго ПОСЛЕ завершения STATE.with, чтобы
                // WM_DESTROY не получил вложенный borrow_mut (внутри wnd_proc
                // unwind невозможен — паника уводила бы процесс в abort).
                // В журнал: отличить «Сохранить/Отмена» (предыдущая строка
                // журнала — команда 101/102) от паники guarded («паника в
                // диалоге: …») и от закрытия извне (предыдущих строк нет)
                crate::core::logging::global().info(&format!("окно {:?}: WM_CLOSE", Self::CLASS));
                STATE.with(|s| *s.borrow_mut() = None);
                unsafe { DestroyWindow(hwnd) };
                0
            }
            WM_DESTROY => {
                // окно разрушено (в т.ч. извне): снять состояние. WM_QUIT здесь
                // НЕ публикуем: цикл диалога завершается по IsWindow/STATE, а
                // WM_QUIT, оставшийся в очереди, останавливал бы и трей
                STATE.with(|s| *s.borrow_mut() = None);
                0
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }
}

/// Достать состояние диалога в TLS (внутри процедуры).
///
/// `try_borrow_mut` вместо `borrow_mut`: edit-контрол, создаваемый с текстом
/// (или получающий WM_SETTEXT), шлёт родителю EN_CHANGE/EN_UPDATE как
/// WM_COMMAND СИНХРОННО — прямо посреди WM_CREATE, пока `build()` ещё держит
/// borrow_mut. Раньше вложенный borrow_mut паниковал «already borrowed»,
/// guarded перехватывал панику, ставил WM_CLOSE в очередь — и окно настроек
/// закрывалось само сразу после открытия («мигало и исчезало», ~31 паника
/// «команда диалога» на каждое открытие по журналу v0.1.9). Вложенная
/// доставка во время build — шум создания контролов (id 0, on_command его
/// игнорирует): просто пропускаем обработчик. `None` при пустом STATE —
/// прежняя семантика (guarded вернёт true, окно не закрывается).
fn with_state<R>(f: impl FnOnce(&mut DialogState) -> R) -> Option<R> {
    STATE.with(|s| {
        let Ok(mut guard) = s.try_borrow_mut() else {
            return None; // вложенный dispatch: обработчик уже занят, пропустить
        };
        guard.as_mut().map(|st| f(st))
    })
}

/// `with_state` + перехват паники: вернуть `false` и закрыть окно, не дав
/// панике развернуться сквозь `extern "system"` (abort процесса).
///
/// Захваченная паника пишется в журнал; RefCell-заимствование освобождается
/// при unwind, так что состояние остаётся консистентным.
fn guarded<T>(hwnd: HWND, what: &str, f: impl FnOnce(&mut T)) -> bool {
    let run = AssertUnwindSafe(|| {
        with_state(|s| {
            // безопасно: ptr на T жив, пока жив DialogRunner этого потока
            f(unsafe { &mut *(s.inner as *mut T) })
        })
    });
    match catch_unwind(run) {
        Ok(_) => true,
        Err(_) => {
            crate::core::logging::global().warn(&format!("паника в диалоге: {what}"));
            unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
            false
        }
    }
}

/// Текст паники для журнала (payload — &str, String или что-то ещё);
/// сообщений пользователя здесь не бывает, только разработческие строки.
fn panic_text(err: &Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = err.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = err.downcast_ref::<String>() {
        s.clone()
    } else {
        "неизвестный payload".into()
    }
}

// --- окно подтверждения правок (задача 17) ---

/// Диалог подтверждения: две панели текста, галочки правок, кнопки.
struct ConfirmDialog {
    model: ConfirmationModel,
    /// Итог: `Some(текст)` — применить; `None` — оставить как есть.
    applied: Option<String>,
    hwnd: HWND,
    check_boxes: Vec<HWND>,
    result_view: HWND,
}

impl ConfirmDialog {
    fn new(model: &ConfirmationModel) -> Self {
        Self {
            model: model.clone(),
            applied: None,
            hwnd: std::ptr::null_mut(),
            check_boxes: Vec::new(),
            result_view: std::ptr::null_mut(),
        }
    }

    /// ID контролов.
    const BTN_APPLY: i32 = 101;
    const BTN_CANCEL: i32 = 102;
    const FIRST_CHECK: i32 = 200;
    const SOURCE_VIEW: i32 = 300;
    const RESULT_VIEW_ID: i32 = 301;

    /// Обновить панель результата по галочкам.
    fn refresh_result(&mut self) {
        let text = wide_text(&self.model.applied_text());
        unsafe { SetWindowTextW(self.result_view, text.as_ptr()) };
    }

    /// Прочитать галочку i.
    fn is_checked(&self, i: usize) -> bool {
        if let Some(&hwnd) = self.check_boxes.get(i) {
            unsafe { SendMessageW(hwnd, BM_GETCHECK, 0, 0) == BST_CHECKED as LRESULT }
        } else {
            false
        }
    }

    /// Синхронизировать модель с галочками окна.
    fn sync_from_checks(&mut self) {
        for i in 0..self.model.edits.len() {
            let checked = self.is_checked(i);
            if let Some(edit) = self.model.edits.get_mut(i) {
                edit.accepted = checked;
            }
        }
    }
}

impl DialogImpl for ConfirmDialog {
    const CLASS: &'static str = "PswConfirmDlg";
    type Output = Option<String>;

    fn title_size(&self) -> (String, i32, i32) {
        let extra = if self.model.too_many_edits { 40 } else { 0 };
        ("Подтверждение правок".into(), 680, 420 + extra)
    }

    fn build(&mut self, hwnd: HWND) {
        self.hwnd = hwnd;
        unsafe {
            let hinstance = GetModuleHandleW(std::ptr::null_mut());
            let mut y = 10;
            // предупреждение о слишком многих правках
            if self.model.too_many_edits {
                let warn = wide_text(&format!(
                    "Предупреждение: слишком много правок ({}) — проверьте каждую внимательно",
                    self.model.edits.len()
                ));
                CreateWindowExW(
                    0,
                    static_control(),
                    warn.as_ptr(),
                    WS_CHILD | WS_VISIBLE | SS_LEFT,
                    10,
                    y,
                    650,
                    32,
                    hwnd,
                    1100 as HANDLE,
                    hinstance,
                    std::ptr::null_mut(),
                );
                y += 40;
            }
            // исходный текст
            let src_label = wide_text("Исходный текст:");
            CreateWindowExW(
                0,
                static_control(),
                src_label.as_ptr(),
                WS_CHILD | WS_VISIBLE,
                10,
                y,
                320,
                20,
                hwnd,
                1101 as HANDLE,
                hinstance,
                std::ptr::null_mut(),
            );
            let src16 = wide_text(&self.model.original);
            CreateWindowExW(
                0,
                edit_control(),
                src16.as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_BORDER | ES_MULTILINE | ES_READONLY,
                10,
                y + 22,
                320,
                160,
                hwnd,
                Self::SOURCE_VIEW as HANDLE,
                hinstance,
                std::ptr::null_mut(),
            );
            // результат
            let res_label = wide_text("Результат (отмеченные правки):");
            CreateWindowExW(
                0,
                static_control(),
                res_label.as_ptr(),
                WS_CHILD | WS_VISIBLE,
                340,
                y,
                320,
                20,
                hwnd,
                1102 as HANDLE,
                hinstance,
                std::ptr::null_mut(),
            );
            self.result_view = CreateWindowExW(
                0,
                edit_control(),
                std::ptr::null(),
                WS_CHILD | WS_VISIBLE | WS_BORDER | ES_MULTILINE | ES_READONLY,
                340,
                y + 22,
                320,
                160,
                hwnd,
                Self::RESULT_VIEW_ID as HANDLE,
                hinstance,
                std::ptr::null_mut(),
            );
            y += 190;
            // галочки правок
            let labels = self.model.edit_labels(64);
            self.check_boxes = labels
                .iter()
                .enumerate()
                .map(|(i, label)| {
                    let text = wide_text(label);
                    CreateWindowExW(
                        0,
                        button_control(),
                        text.as_ptr(),
                        WS_CHILD | WS_VISIBLE | BS_AUTOCHECKBOX | WS_TABSTOP,
                        10,
                        y + (i as i32) * 24,
                        650,
                        22,
                        hwnd,
                        (Self::FIRST_CHECK + i as i32) as HANDLE,
                        hinstance,
                        std::ptr::null_mut(),
                    )
                })
                .collect();
            y += (labels.len() as i32) * 24 + 30;
            // кнопки: «Заменить» и «Оставить как есть»
            let apply = wide_text("Заменить");
            CreateWindowExW(
                0,
                button_control(),
                apply.as_ptr(),
                WS_CHILD | WS_VISIBLE | BS_PUSHBUTTON | WS_TABSTOP,
                440,
                y,
                105,
                28,
                hwnd,
                Self::BTN_APPLY as HANDLE,
                hinstance,
                std::ptr::null_mut(),
            );
            let cancel = wide_text("Оставить как есть");
            CreateWindowExW(
                0,
                button_control(),
                cancel.as_ptr(),
                WS_CHILD | WS_VISIBLE | BS_PUSHBUTTON | WS_TABSTOP,
                550,
                y,
                120,
                28,
                hwnd,
                Self::BTN_CANCEL as HANDLE,
                hinstance,
                std::ptr::null_mut(),
            );
            // стартовые состояния галочек + результат
            for (i, &cb) in self.check_boxes.iter().enumerate() {
                let checked = self.model.edits.get(i).is_some_and(|e| e.accepted);
                SendMessageW(
                    cb,
                    BM_SETCHECK,
                    if checked {
                        BST_CHECKED as WPARAM
                    } else {
                        BST_UNCHECKED as WPARAM
                    },
                    0,
                );
            }
            self.hwnd = hwnd;
            self.refresh_result();
        }
    }

    fn on_command(&mut self, hwnd: HWND, cmd: i32) {
        match cmd {
            Self::BTN_APPLY => {
                self.sync_from_checks();
                self.applied = Some(self.model.applied_text());
                close_active(hwnd);
            }
            Self::BTN_CANCEL => {
                self.applied = None;
                close_active(hwnd);
            }
            c if c >= Self::FIRST_CHECK => {
                // галочка: пересчитать результат
                self.sync_from_checks();
                self.refresh_result();
            }
            _ => {}
        }
    }

    fn result(mut self) -> Option<String> {
        self.applied.take()
    }
}

/// Закрыть активный диалог кнопкой: поставить `WM_CLOSE` в очередь.
///
/// Синхронно трогать STATE из `on_command` нельзя: обработчик выполняется
/// внутри `with_state` (активен `borrow_mut` TLS), вложенное заимствование
/// паникует, а паника в wnd_proc (`extern "system"`) уводит процесс в abort —
/// приложение молча закрывалось при нажатии «Сохранить»/«Отмена».
/// `WM_CLOSE` обрабатывается циклом позже, вне активных заимствований.
fn close_active(hwnd: HWND) {
    unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
}

/// Класс «Static».
fn static_control() -> LPCWSTR {
    to_wide("Static")
}

/// Класс «Edit».
fn edit_control() -> LPCWSTR {
    to_wide("Edit")
}

/// Класс «Button».
fn button_control() -> LPCWSTR {
    to_wide("Button")
}

/// Строки классов (UTF-16, NUL-терминированные).
///
/// Статический кэш не нужен: классов контролей конечное число, каждая строка
/// «утекает» один раз и живёт до конца процесса (как HINSTANCE-ресурсы Win32).
fn to_wide(s: &str) -> LPCWSTR {
    let wide: Vec<u16> = s.encode_utf16().chain([0]).collect();
    // захват указателя остаётся валидным: Vec leak'd
    Box::into_raw(wide.into_boxed_slice()) as *mut u16
}

/// Текст для окна/меню/подсказки (UTF-16, NUL-терминированный): типографские
/// спецсимволы («…», «→», «—», «⏎», ««»») заменены на обычную раскладку —
/// системные шрифты контролов Win32 рисуют их нестабильно (задача 31).
fn wide_text(text: &str) -> Vec<u16> {
    crate::ui::plain_text(text)
        .encode_utf16()
        .chain([0])
        .collect()
}

// --- окно настроек (задача 16) ---

/// Окно настроек: контролы полей + «Сохранить»/«Отмена».
///
/// Из-за отсутствия вкладок Win32-классов без comctl32 разделы идут
/// сверху вниз (заголовки-группы). Поля: флажки и однострочные Edit —
/// список значений (исключения/словари) в многострочном Edit, по строке
/// на значение.
struct SettingsDialog {
    /// Исходные настройки (None-поля — «не менять»).
    initial: Settings,
    /// Сработало ли «Сохранить».
    saved: bool,
    hwnd: HWND,
    /// Отмеренная высота контента (конец build); окно подгоняется под неё.
    content_h: i32,
    /// Текущий сдвиг контента при скролле (вверх, px).
    scroll_top: i32,
    /// Диапазон скролла: контент - клиентская область (0 — скролл не нужен).
    scroll_max: i32,
    // контролы по разделам
    autoreplace_check: HWND,
    min_len_edit: HWND,
    hotkey_edits: Vec<(u16, HWND)>, // (индекс спека, окно)
    service_edit: HWND,
    lt_url_edit: HWND,
    lt_style_check: HWND,
    lang_edit: HWND,
    ai_provider_edit: HWND,
    ai_base_url_edit: HWND,
    ai_model_edit: HWND,
    ai_fallback_edit: HWND,
    ai_timeout_edit: HWND,
    excluded_apps_edit: HWND,
    excluded_words_edit: HWND,
    dict_dir_edit: HWND,
    templates_edit: HWND,
    clipboard_max_edit: HWND,
}

/// Индексы спеков хоткеев (порядок `HotkeySettings::specs`).
const HOTKEY_FIELDS: [&str; 7] = [
    "convert_last_word",
    "convert_selection",
    "switch_layout",
    "toggle_autoreplace",
    "check_spelling",
    "ai_correct",
    "check_typos",
];

impl SettingsDialog {
    fn new(settings: &Settings) -> Self {
        Self {
            initial: settings.clone(),
            saved: false,
            hwnd: std::ptr::null_mut(),
            content_h: 0,
            scroll_top: 0,
            scroll_max: 0,
            autoreplace_check: std::ptr::null_mut(),
            min_len_edit: std::ptr::null_mut(),
            hotkey_edits: Vec::new(),
            service_edit: std::ptr::null_mut(),
            lt_url_edit: std::ptr::null_mut(),
            lt_style_check: std::ptr::null_mut(),
            lang_edit: std::ptr::null_mut(),
            ai_provider_edit: std::ptr::null_mut(),
            ai_base_url_edit: std::ptr::null_mut(),
            ai_model_edit: std::ptr::null_mut(),
            ai_fallback_edit: std::ptr::null_mut(),
            ai_timeout_edit: std::ptr::null_mut(),
            excluded_apps_edit: std::ptr::null_mut(),
            excluded_words_edit: std::ptr::null_mut(),
            dict_dir_edit: std::ptr::null_mut(),
            templates_edit: std::ptr::null_mut(),
            clipboard_max_edit: std::ptr::null_mut(),
        }
    }

    const BTN_SAVE: i32 = 101;
    const BTN_CANCEL: i32 = 102;

    /// Прочитать текст Edit-окна.
    fn edit_text(hwnd: HWND) -> String {
        unsafe {
            let len = GetWindowTextLengthW(hwnd);
            if len <= 0 {
                return String::new();
            }
            let mut buf = vec![0u16; len as usize + 1];
            GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            String::from_utf16_lossy(&buf[..len])
        }
    }

    /// Собрать настройки из контролов.
    fn collect(&self) -> Settings {
        let mut s = self.initial.clone();
        unsafe {
            s.autoreplace_enabled =
                SendMessageW(self.autoreplace_check, BM_GETCHECK, 0, 0) == BST_CHECKED as LRESULT;
        }
        s.min_word_len = Self::edit_text(self.min_len_edit)
            .trim()
            .parse()
            .unwrap_or(s.min_word_len);
        // хоткеи
        let specs = s.hotkeys.specs();
        let mut new_specs: Vec<Option<String>> = Vec::new();
        for (i, (_, current)) in specs.iter().enumerate() {
            let edited = self
                .hotkey_edits
                .iter()
                .find(|(idx, _)| *idx as usize == i)
                .map(|&(_, hwnd)| Self::edit_text(hwnd))
                .unwrap_or_default();
            let value = if edited.trim().is_empty() {
                None // пусто — действие выключено
            } else {
                Some(edited.trim().to_string())
            };
            let _ = current;
            new_specs.push(value);
        }
        let ns = new_specs;
        s.hotkeys.convert_last_word = ns[0].clone();
        s.hotkeys.convert_selection = ns[1].clone();
        s.hotkeys.switch_layout = ns[2].clone();
        s.hotkeys.toggle_autoreplace = ns[3].clone();
        s.hotkeys.check_spelling = ns[4].clone();
        s.hotkeys.ai_correct = ns[5].clone();
        s.hotkeys.check_typos = ns[6].clone();
        // онлайн-проверка
        s.spellcheck.service = match Self::edit_text(self.service_edit).trim() {
            "languagetool" => "languagetool".into(),
            _ => "yandex".into(),
        };
        s.spellcheck.languagetool_url = Self::edit_text(self.lt_url_edit).trim().to_string();
        s.spellcheck.languagetool_disable_style = unsafe {
            SendMessageW(self.lt_style_check, BM_GETCHECK, 0, 0) == BST_CHECKED as LRESULT
        };
        s.spellcheck.language = match Self::edit_text(self.lang_edit).trim() {
            "ru" | "en" => Self::edit_text(self.lang_edit).trim().to_string(),
            _ => "auto".into(),
        };
        // AI (первый профиль — активный редактируется)
        if let Some(profile) = s.ai.profiles.first_mut() {
            profile.provider = Self::edit_text(self.ai_provider_edit).trim().to_lowercase();
            profile.base_url = Self::edit_text(self.ai_base_url_edit).trim().to_string();
            profile.model = Self::edit_text(self.ai_model_edit).trim().to_string();
            profile.fallback_models = Self::edit_text(self.ai_fallback_edit)
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .collect();
            profile.timeout_s = Self::edit_text(self.ai_timeout_edit)
                .trim()
                .parse::<f64>()
                .map(|v| if v > 0.0 { v } else { profile.timeout_s })
                .unwrap_or(profile.timeout_s);
        }
        // исключения: по строке
        s.excluded_apps = Self::edit_text(self.excluded_apps_edit)
            .lines()
            .map(|l| l.trim().to_lowercase())
            .filter(|l| !l.is_empty())
            .collect();
        s.excluded_words = Self::edit_text(self.excluded_words_edit)
            .lines()
            .map(|l| l.trim().to_lowercase())
            .filter(|l| !l.is_empty())
            .collect();
        s.dict_dir = Self::edit_text(self.dict_dir_edit).trim().to_string();
        // шаблоны: «Имя | текст | хоткей» по строке
        s.templates = Self::edit_text(self.templates_edit)
            .lines()
            .filter_map(|line| {
                let mut parts = line.split('|');
                let name = parts.next()?.trim().to_string();
                if name.is_empty() {
                    return None;
                }
                let body = parts.next().unwrap_or("").trim().to_string();
                let hotkey = parts
                    .next()
                    .map(|h| h.trim().to_string())
                    .filter(|h| !h.is_empty());
                Some(crate::core::templates::TemplateEntry { name, body, hotkey })
            })
            .collect();
        s.clipboard.max_entries = Self::edit_text(self.clipboard_max_edit)
            .trim()
            .parse()
            .map(|n: usize| n.max(1))
            .unwrap_or(s.clipboard.max_entries);
        s
    }
}

impl SettingsDialog {
    /// Видимая высота (шаг SB_PAGE): клиентская область окна.
    fn page(&self) -> i32 {
        let mut rc = RECT::default();
        if self.hwnd.is_null() {
            return 400;
        }
        unsafe {
            if GetClientRect(self.hwnd, &mut rc) != 0 {
                return (rc.bottom - rc.top).max(40);
            }
        }
        400
    }

    /// Обновить ползунок вертикальной прокрутки по scroll_max/scroll_top.
    fn apply_scroll_info(&self) {
        if self.hwnd.is_null() {
            return;
        }
        let si = SCROLLINFO {
            cbSize: std::mem::size_of::<SCROLLINFO>() as UINT,
            fMask: SIF_RANGE | SIF_PAGE | SIF_POS | SIF_DISABLENOSCROLL,
            nMin: 0,
            nMax: self.scroll_max,
            nPage: self.page() as UINT,
            nPos: self.scroll_top,
            nTrackPos: 0,
        };
        unsafe {
            SetScrollInfo(self.hwnd, SB_VERT, &si, 1);
        }
    }
}

impl DialogImpl for SettingsDialog {
    const CLASS: &'static str = "PswSettingsDlg";
    type Output = Option<Settings>;

    fn title_size(&self) -> (String, i32, i32) {
        ("Настройки P_Switcher".into(), 560, 640)
    }

    /// Клиентская область под фактический контент: 550 = 10 + 530 + 10.
    fn desired_client_size(&self) -> Option<(i32, i32)> {
        Some((550, self.content_h.max(200)))
    }

    /// Диапазон скролла: контент минус клиентская область.
    fn init_scroll(&mut self, _hwnd: HWND, client_h: i32) {
        self.scroll_max = (self.content_h - client_h).max(0);
        self.apply_scroll_info();
    }

    /// Пересчитать диапазон после изменения размера окна пользователем.
    fn on_size(&mut self, hwnd: HWND) {
        if self.scroll_max == 0 && self.content_h == 0 {
            return;
        }
        let mut rc = RECT::default();
        unsafe {
            if GetClientRect(hwnd, &mut rc) != 0 {
                self.scroll_max = (self.content_h - (rc.bottom - rc.top)).max(0);
                if self.scroll_top > self.scroll_max {
                    self.scroll_top = self.scroll_max;
                }
                self.apply_scroll_info();
            }
        }
    }

    /// WM_VSCROLL: сдвинуть контент и ползунок (ScrollWindowEx двигает
    /// дочерние окна; их HWND и координаты остаются консистентными).
    fn on_vscroll(&mut self, hwnd: HWND, wparam: WPARAM) {
        let code = wparam & 0xFFFF;
        let mut new_top = self.scroll_top;
        match code {
            SB_LINEUP => new_top -= 24,
            SB_LINEDOWN => new_top += 24,
            SB_PAGEUP => new_top -= self.page(),
            SB_PAGEDOWN => new_top += self.page(),
            SB_THUMBPOSITION | SB_THUMBTRACK => {
                new_top = ((wparam >> 16) & 0xFFFF) as i32;
            }
            _ => return, // SB_ENDSCROLL и пр. — ничего не двигаем
        }
        new_top = new_top.clamp(0, self.scroll_max);
        let delta = new_top - self.scroll_top;
        if delta == 0 {
            return;
        }
        unsafe {
            ScrollWindowEx(
                hwnd,
                0,
                -delta,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                SW_SCROLLCHILDREN | SW_INVALIDATE,
            );
        }
        self.scroll_top = new_top;
        self.apply_scroll_info();
    }
    /// Создать контролы (вызывается в WM_CREATE).
    fn build(&mut self, hwnd: HWND) {
        use crate::core::settings::Settings as S;
        let s: &S = &self.initial;
        self.hwnd = hwnd;
        unsafe {
            let hinstance = GetModuleHandleW(std::ptr::null_mut());
            // стандартный GUI-шрифт: без WM_SETFONT контролы рисуются
            // системным растровым шрифтом (кириллица — нестабильно/мусор)
            let font = GetStockObject(DEFAULT_GUI_FONT);
            // ошибка создания контрола: в журнал (класс, y, GetLastError) —
            // «пустое окно настроек» без этого не диагностируется
            macro_rules! log_failed {
                ($what:expr, $y:expr) => {{
                    let err = GetLastError();
                    crate::core::logging::global().warn(&format!(
                        "контрол {} (y={}) не создан: GetLastError={err}",
                        $what, $y
                    ));
                }};
            }
            let mut y = 10;
            let mut label = |text: &str, hwnd: HWND, y: &mut i32| -> HWND {
                let wide = wide_text(text);
                let h = CreateWindowExW(
                    0,
                    static_control(),
                    wide.as_ptr(),
                    WS_CHILD | WS_VISIBLE | SS_LEFT,
                    10,
                    *y,
                    530,
                    18,
                    hwnd,
                    0 as HANDLE,
                    hinstance,
                    std::ptr::null_mut(),
                );
                if h.is_null() {
                    log_failed!("Static", *y);
                }
                SendMessageW(h, WM_SETFONT, font as WPARAM, 1);
                *y += 22;
                h
            };
            let label = &mut label;
            let mut edit = |text: &str, hwnd: HWND, y: &mut i32| -> HWND {
                let wide = wide_text(text);
                let h = CreateWindowExW(
                    0,
                    edit_control(),
                    wide.as_ptr(),
                    WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL,
                    10,
                    *y,
                    530,
                    22,
                    hwnd,
                    0 as HANDLE,
                    hinstance,
                    std::ptr::null_mut(),
                );
                if h.is_null() {
                    log_failed!("Edit", *y);
                }
                SendMessageW(h, WM_SETFONT, font as WPARAM, 1);
                *y += 26;
                h
            };
            let edit = &mut edit;
            // многострочный список (исключения/шаблоны/fallback-модели):
            // однострочный Edit не отображает переносы — строки списка
            // слипались, а сохранение теряло всё, кроме первой
            let mut multiline = |text: &str, hwnd: HWND, y: &mut i32| -> HWND {
                let wide = wide_text(text);
                let h = CreateWindowExW(
                    0,
                    edit_control(),
                    wide.as_ptr(),
                    WS_CHILD
                        | WS_VISIBLE
                        | WS_BORDER
                        | WS_TABSTOP
                        | WS_VSCROLL
                        | ES_MULTILINE
                        | ES_AUTOVSCROLL
                        | ES_WANTRETURN,
                    10,
                    *y,
                    530,
                    56,
                    hwnd,
                    0 as HANDLE,
                    hinstance,
                    std::ptr::null_mut(),
                );
                if h.is_null() {
                    log_failed!("Edit (multiline)", *y);
                }
                SendMessageW(h, WM_SETFONT, font as WPARAM, 1);
                *y += 60;
                h
            };
            let multiline = &mut multiline;
            let mut check = |text: &str, hwnd: HWND, y: &mut i32, checked: bool| -> HWND {
                let wide = wide_text(text);
                let h = CreateWindowExW(
                    0,
                    button_control(),
                    wide.as_ptr(),
                    WS_CHILD | WS_VISIBLE | BS_AUTOCHECKBOX | WS_TABSTOP,
                    10,
                    *y,
                    530,
                    20,
                    hwnd,
                    0 as HANDLE,
                    hinstance,
                    std::ptr::null_mut(),
                );
                if h.is_null() {
                    log_failed!("Button (checkbox)", *y);
                }
                SendMessageW(h, WM_SETFONT, font as WPARAM, 1);
                SendMessageW(
                    h,
                    BM_SETCHECK,
                    if checked {
                        BST_CHECKED as WPARAM
                    } else {
                        BST_UNCHECKED as WPARAM
                    },
                    0,
                );
                *y += 24;
                h
            };
            let check = &mut check;

            // --- автозамена ---
            self.autoreplace_check = check(
                "Автопереключение раскладки (по пробелу)",
                hwnd,
                &mut y,
                s.autoreplace_enabled,
            );
            label("Минимальная длина слова:", hwnd, &mut y);
            self.min_len_edit = edit(&s.min_word_len.to_string(), hwnd, &mut y);

            // --- горячие клавиши ---
            label(
                "Горячие клавиши (пусто — действие выключено):",
                hwnd,
                &mut y,
            );
            let defaults = crate::core::settings::HotkeySettings::default();
            let current = [
                (
                    s.hotkeys.convert_last_word.clone(),
                    defaults.convert_last_word,
                ),
                (
                    s.hotkeys.convert_selection.clone(),
                    defaults.convert_selection,
                ),
                (s.hotkeys.switch_layout.clone(), defaults.switch_layout),
                (
                    s.hotkeys.toggle_autoreplace.clone(),
                    defaults.toggle_autoreplace,
                ),
                (s.hotkeys.check_spelling.clone(), defaults.check_spelling),
                (s.hotkeys.ai_correct.clone(), defaults.ai_correct),
                (s.hotkeys.check_typos.clone(), defaults.check_typos),
            ];
            for (i, (value, default)) in current.iter().enumerate() {
                let text = value
                    .clone()
                    .or_else(|| default.clone())
                    .unwrap_or_default();
                label(&format!("{}:", HOTKEY_FIELDS[i]), hwnd, &mut y);
                let h = edit(&text, hwnd, &mut y);
                self.hotkey_edits.push((i as u16, h));
            }

            // --- онлайн-проверка ---
            label("Сервис проверки (yandex | languagetool):", hwnd, &mut y);
            self.service_edit = edit(&s.spellcheck.service, hwnd, &mut y);
            label("URL LanguageTool (свой сервер):", hwnd, &mut y);
            self.lt_url_edit = edit(&s.spellcheck.languagetool_url, hwnd, &mut y);
            self.lt_style_check = check(
                "Отключать стилистические правила LanguageTool",
                hwnd,
                &mut y,
                s.spellcheck.languagetool_disable_style,
            );
            label("Язык проверки (auto | ru | en):", hwnd, &mut y);
            self.lang_edit = edit(&s.spellcheck.language, hwnd, &mut y);

            // --- AI-подключение (активный профиль) ---
            let active = s.ai.active().cloned();
            label(
                "AI: провайдер (ollama | openrouter | groq | custom):",
                hwnd,
                &mut y,
            );
            self.ai_provider_edit = edit(
                &active
                    .as_ref()
                    .map(|p| p.provider.clone())
                    .unwrap_or_default(),
                hwnd,
                &mut y,
            );
            label("AI: базовый URL (пусто — пресет провайдера):", hwnd, &mut y);
            self.ai_base_url_edit = edit(
                &active
                    .as_ref()
                    .map(|p| p.base_url.clone())
                    .unwrap_or_default(),
                hwnd,
                &mut y,
            );
            label("AI: модель:", hwnd, &mut y);
            self.ai_model_edit = edit(
                &active.as_ref().map(|p| p.model.clone()).unwrap_or_default(),
                hwnd,
                &mut y,
            );
            label("AI: запасные модели (по строке):", hwnd, &mut y);
            let fallback = active
                .as_ref()
                .map(|p| p.fallback_models.join("\r\n"))
                .unwrap_or_default();
            self.ai_fallback_edit = multiline(&fallback, hwnd, &mut y);
            label("AI: таймаут, сек:", hwnd, &mut y);
            self.ai_timeout_edit = edit(
                &active.map(|p| p.timeout_s.to_string()).unwrap_or_default(),
                hwnd,
                &mut y,
            );

            // --- исключения ---
            label(
                "Приложения-исключения (имена exe, по строке):",
                hwnd,
                &mut y,
            );
            self.excluded_apps_edit = multiline(&s.excluded_apps.join("\r\n"), hwnd, &mut y);
            label("Слова-исключения (по строке):", hwnd, &mut y);
            self.excluded_words_edit = multiline(&s.excluded_words.join("\r\n"), hwnd, &mut y);

            // --- словари ---
            label(
                "Каталог пользовательских словарей (en.txt/ru.txt):",
                hwnd,
                &mut y,
            );
            self.dict_dir_edit = edit(&s.dict_dir, hwnd, &mut y);

            // --- шаблоны ---
            label(
                "Шаблоны: «Имя | текст с {date}/{time} | хоткей» по строке:",
                hwnd,
                &mut y,
            );
            let templates = s
                .templates
                .iter()
                .map(|t| match &t.hotkey {
                    Some(h) => format!("{} | {} | {}", t.name, t.body, h),
                    None => format!("{} | {}", t.name, t.body),
                })
                .collect::<Vec<_>>()
                .join("\r\n");
            self.templates_edit = multiline(&templates, hwnd, &mut y);

            // --- буфер обмена ---
            label("История буфера обмена: макс. записей:", hwnd, &mut y);
            self.clipboard_max_edit = edit(&s.clipboard.max_entries.to_string(), hwnd, &mut y);

            // --- кнопки ---
            let save = wide_text("Сохранить");
            let save_h = CreateWindowExW(
                0,
                button_control(),
                save.as_ptr(),
                WS_CHILD | WS_VISIBLE | BS_PUSHBUTTON | WS_TABSTOP,
                380,
                y + 10,
                80,
                28,
                hwnd,
                Self::BTN_SAVE as HANDLE,
                hinstance,
                std::ptr::null_mut(),
            );
            if save_h.is_null() {
                log_failed!("Button (Сохранить)", y);
            }
            SendMessageW(save_h, WM_SETFONT, font as WPARAM, 1);
            let cancel = wide_text("Отмена");
            let cancel_h = CreateWindowExW(
                0,
                button_control(),
                cancel.as_ptr(),
                WS_CHILD | WS_VISIBLE | BS_PUSHBUTTON | WS_TABSTOP,
                465,
                y + 10,
                75,
                28,
                hwnd,
                Self::BTN_CANCEL as HANDLE,
                hinstance,
                std::ptr::null_mut(),
            );
            if cancel_h.is_null() {
                log_failed!("Button (Отмена)", y);
            }
            SendMessageW(cancel_h, WM_SETFONT, font as WPARAM, 1);
            // отмеренная высота: кнопки заканчиваются на y+38, плюс запас
            self.content_h = y + 50;
        }
    }

    fn on_command(&mut self, hwnd: HWND, cmd: i32) {
        match cmd {
            Self::BTN_SAVE => {
                self.saved = true;
                close_active(hwnd);
            }
            Self::BTN_CANCEL => {
                self.saved = false;
                close_active(hwnd);
            }
            _ => {}
        }
    }

    fn result(self) -> Option<Settings> {
        if self.saved {
            Some(self.collect())
        } else {
            None
        }
    }
}

// --- окно буфера обмена и шаблонов (задача 18) ---

/// Окно истории копирований и шаблонов: строки-записи с действиями.
///
/// Список отображается многострочным Edit (readonly): каждая строка —
/// предпросмотр записи с идентификатором. Действие применяется к первой
/// строке-записи (выделение в Edit — номер строки: читаем и применяем).
/// Изображения показываются подписью «изображение WxH».
struct ClipboardDialog {
    /// Снимок записей на момент «Обновить».
    entries: Vec<crate::win::clipboard::HistoryEntry>,
    /// Шаблоны на момент открытия.
    templates: Vec<crate::core::templates::TemplateEntry>,
    hwnd: HWND,
    list_view: HWND,
    search_edit: HWND,
    templates_view: HWND,
}

/// Число-«id» из начала строки списка (`"123  текст"` → 123).
fn parse_entry_id(line: &str) -> Option<u64> {
    line.split_whitespace().next()?.parse().ok()
}

impl ClipboardDialog {
    fn new(runtime: &crate::runtime::Runtime) -> Self {
        Self {
            entries: runtime.clipboard_history(),
            templates: runtime.templates(),
            hwnd: std::ptr::null_mut(),
            list_view: std::ptr::null_mut(),
            search_edit: std::ptr::null_mut(),
            templates_view: std::ptr::null_mut(),
        }
    }

    const BTN_REFRESH: i32 = 101;
    const BTN_PASTE: i32 = 102;
    const BTN_PIN: i32 = 103;
    const BTN_DELETE: i32 = 104;
    const BTN_CLEAR: i32 = 105;
    const BTN_TEMPLATE: i32 = 106;
    const SEARCH_EDIT: i32 = 110;

    /// Перечитать список записей в Edit.
    fn refresh_entries(&mut self, query: &str) {
        let shown: Vec<String> = self
            .entries
            .iter()
            .filter(|e| {
                query.is_empty() || e.preview(80).to_lowercase().contains(&query.to_lowercase())
            })
            .map(|e| format!("{} {}", e.id, e.preview(80)))
            .collect();
        let text = shown.join("\r\n");
        let wide = wide_text(&text);
        unsafe { SetWindowTextW(self.list_view, wide.as_ptr()) };
    }

    /// Перечитать список шаблонов.
    fn refresh_templates(&mut self) {
        let text: String = self
            .templates
            .iter()
            .map(|t| {
                let hk = t
                    .hotkey
                    .as_deref()
                    .map(|h| format!(" [{h}]"))
                    .unwrap_or_default();
                let body: String = t.body.chars().take(60).collect();
                format!("{}{hk} — {body}", t.name)
            })
            .collect::<Vec<_>>()
            .join("\r\n");
        let wide = wide_text(&text);
        unsafe { SetWindowTextW(self.templates_view, wide.as_ptr()) };
    }

    /// Номер выделенной строки многострочного Edit (0-based) или `None`.
    fn selected_line(hwnd_edit: HWND) -> Option<usize> {
        unsafe {
            // EM_GETSEL: wParam=start, lParam=end (для readonly Edit)
            let mut start: DWORD = 0;
            let mut end: DWORD = 0;
            SendMessageW(
                hwnd_edit,
                0x00B0, // EM_GETSEL
                &mut start as *mut DWORD as WPARAM,
                &mut end as *mut DWORD as LPARAM,
            );
            if start == 0 && end == 0 {
                // ничего не выделено — берём первую строку
                return Some(0);
            }
            // строка = число символов \n до start
            let len = GetWindowTextLengthW(hwnd_edit) as usize;
            let mut buf = vec![0u16; len + 1];
            GetWindowTextW(hwnd_edit, buf.as_mut_ptr(), buf.len() as i32);
            let text =
                String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(len)]);
            let byte = (start as usize).min(text.len());
            Some(text[..byte].matches('\n').count())
        }
    }

    /// Текст выделенной строки списка.
    fn selected_entry_line(&self) -> Option<String> {
        let index = Self::selected_line(self.list_view)?;
        self.entries
            .get(index)
            .map(|e| format!("{} {}", e.id, e.preview(80)))
    }
}

impl DialogImpl for ClipboardDialog {
    const CLASS: &'static str = "PswClipboardDlg";
    type Output = ();

    fn title_size(&self) -> (String, i32, i32) {
        ("Буфер обмена и шаблоны".into(), 560, 420)
    }

    fn build(&mut self, hwnd: HWND) {
        self.hwnd = hwnd;
        unsafe {
            let hinstance = GetModuleHandleW(std::ptr::null_mut());
            let mut y = 10;
            // поиск
            let search_label = wide_text("Поиск:");
            CreateWindowExW(
                0,
                static_control(),
                search_label.as_ptr(),
                WS_CHILD | WS_VISIBLE,
                10,
                y,
                60,
                20,
                hwnd,
                0 as HANDLE,
                hinstance,
                std::ptr::null_mut(),
            );
            self.search_edit = CreateWindowExW(
                0,
                edit_control(),
                std::ptr::null(),
                WS_CHILD | WS_VISIBLE | WS_BORDER | ES_AUTOHSCROLL,
                70,
                y,
                200,
                22,
                hwnd,
                Self::SEARCH_EDIT as HANDLE,
                hinstance,
                std::ptr::null_mut(),
            );
            y += 30;
            // список истории
            let list_label = wide_text("История (строка = запись):");
            CreateWindowExW(
                0,
                static_control(),
                list_label.as_ptr(),
                WS_CHILD | WS_VISIBLE,
                10,
                y,
                530,
                20,
                hwnd,
                0 as HANDLE,
                hinstance,
                std::ptr::null_mut(),
            );
            y += 24;
            self.list_view = CreateWindowExW(
                0,
                edit_control(),
                std::ptr::null(),
                WS_CHILD | WS_VISIBLE | WS_BORDER | ES_MULTILINE | ES_READONLY,
                10,
                y,
                530,
                200,
                hwnd,
                0 as HANDLE,
                hinstance,
                std::ptr::null_mut(),
            );
            y += 210;
            // кнопки
            let mut x = 10;
            let button = |text: &str, id: i32, x: &mut i32, y: i32| -> HWND {
                let wide = wide_text(text);
                let h = CreateWindowExW(
                    0,
                    button_control(),
                    wide.as_ptr(),
                    WS_CHILD | WS_VISIBLE | BS_PUSHBUTTON | WS_TABSTOP,
                    *x,
                    y,
                    90,
                    26,
                    hwnd,
                    id as HANDLE,
                    hinstance,
                    std::ptr::null_mut(),
                );
                *x += 95;
                h
            };
            let _ = button("Обновить", Self::BTN_REFRESH, &mut x, y);
            let _ = button("Вставить", Self::BTN_PASTE, &mut x, y);
            let _ = button("Закрепить", Self::BTN_PIN, &mut x, y);
            let _ = button("Удалить", Self::BTN_DELETE, &mut x, y);
            let _ = button("Очистить", Self::BTN_CLEAR, &mut x, y);
            let _ = button("Вставить шаблон", Self::BTN_TEMPLATE, &mut x, y);
            y += 34;
            // шаблоны
            let tpl_label = wide_text("Шаблоны (подстановки {date}/{time}/{datetime}):");
            CreateWindowExW(
                0,
                static_control(),
                tpl_label.as_ptr(),
                WS_CHILD | WS_VISIBLE,
                10,
                y,
                530,
                20,
                hwnd,
                0 as HANDLE,
                hinstance,
                std::ptr::null_mut(),
            );
            y += 24;
            self.templates_view = CreateWindowExW(
                0,
                edit_control(),
                std::ptr::null(),
                WS_CHILD | WS_VISIBLE | WS_BORDER | ES_MULTILINE | ES_READONLY,
                10,
                y,
                530,
                60,
                hwnd,
                0 as HANDLE,
                hinstance,
                std::ptr::null_mut(),
            );
            self.refresh_entries("");
            self.refresh_templates();
        }
    }

    fn on_command(&mut self, _hwnd: HWND, cmd: i32) {
        // строки-записи берём прямо из окна (id в начале строки)
        let entry_id = self
            .selected_entry_line()
            .as_deref()
            .and_then(parse_entry_id);
        // Runtime недоступен из диалога напрямую — действия через поле не
        // хранятся: окно вызывалось с runtime, но колбэк перекрыт TLS-моделью.
        // Поэтому действия окна выполняются через записанный указатель
        // (см. ClipboardRuntime ниже — упрощённо через глобальную функцию).
        match cmd {
            Self::BTN_PASTE => paste_entry_by_id(entry_id),
            Self::BTN_PIN => {
                if let Some(id) = entry_id {
                    toggle_pin_by_id(id);
                    self.entries = refresh_entries_snapshot();
                    self.refresh_entries("");
                }
            }
            Self::BTN_DELETE => {
                if let Some(id) = entry_id {
                    delete_entry_by_id(id);
                    self.entries = refresh_entries_snapshot();
                    self.refresh_entries("");
                }
            }
            Self::BTN_CLEAR => {
                clear_history();
                self.entries = refresh_entries_snapshot();
                self.refresh_entries("");
            }
            Self::BTN_REFRESH => {
                let query = SettingsDialog::edit_text(self.search_edit);
                self.entries = refresh_entries_snapshot();
                self.refresh_entries(&query);
            }
            Self::BTN_TEMPLATE => {
                if let Some(line) = Self::selected_line_string(self.templates_view) {
                    if let Some(name) = line.split(' ').next() {
                        insert_template_by_name(name);
                    }
                }
            }
            _ => {}
        }
    }

    fn result(self) {}
}

impl ClipboardDialog {
    /// Текст выделенной строки любого многострочного Edit.
    fn selected_line_string(edit: HWND) -> Option<String> {
        let index = Self::selected_line(edit)?;
        let len = unsafe { GetWindowTextLengthW(edit) } as usize;
        if len == 0 {
            return None;
        }
        let mut buf = vec![0u16; len + 1];
        unsafe { GetWindowTextW(edit, buf.as_mut_ptr(), buf.len() as i32) };
        let text =
            String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(len)]);
        text.lines().nth(index).map(String::from)
    }
}

// --- мост к runtime окна буфера обмена ---
//
// Окно создано в потоке трея и держит `&Runtime` только в момент вызова
// `clipboard_window`; для кнопок runtime доступен через глобальный
// указатель, установленный на время работы окна (устанавливает вызывающий
// код — `clipboard_window`).

static CLIPBOARD_RUNTIME: Mutex<Option<RuntimePtr>> = Mutex::new(None);

/// Обёртка-`Send` для указателя на runtime (живёт, пока окно открыто).
#[derive(Clone, Copy)]
struct RuntimePtr(*const crate::runtime::Runtime);
unsafe impl Send for RuntimePtr {}

/// Установить runtime окна буфера (на время работы окна).
unsafe fn set_clipboard_runtime(runtime: *const crate::runtime::Runtime) {
    if let Ok(mut slot) = CLIPBOARD_RUNTIME.lock() {
        *slot = Some(RuntimePtr(runtime));
    }
}

/// Достать runtime окна буфера (небезопасно: живёт, пока окно открыто).
fn with_clipboard_runtime<R>(f: impl FnOnce(&crate::runtime::Runtime) -> R) -> Option<R> {
    let ptr = CLIPBOARD_RUNTIME.lock().ok().and_then(|s| s.map(|p| p.0))?;
    // безопасно: указатель живёт, пока `clipboard_window` на стеке
    Some(f(unsafe { &*ptr }))
}

fn refresh_entries_snapshot() -> Vec<crate::win::clipboard::HistoryEntry> {
    with_clipboard_runtime(|r| r.clipboard_history()).unwrap_or_default()
}

fn paste_entry_by_id(id: Option<u64>) {
    if let Some(id) = id {
        with_clipboard_runtime(|r| r.paste_clipboard_entry(id));
    }
}

fn toggle_pin_by_id(id: u64) {
    with_clipboard_runtime(|r| r.toggle_clipboard_pin(id));
}

fn delete_entry_by_id(id: u64) {
    with_clipboard_runtime(|r| r.delete_clipboard_entry(id));
}

fn clear_history() {
    with_clipboard_runtime(|r| r.clear_clipboard_history());
}

fn insert_template_by_name(name: &str) {
    with_clipboard_runtime(|r| r.insert_template_by_name(name));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn class_name_wide_makes_null_terminated() {
        let p = to_wide("Button");
        unsafe {
            let mut len = 0usize;
            while *p.add(len) != 0 {
                len += 1;
            }
            assert_eq!(len, 6);
        }
    }

    #[test]
    fn control_classes_distinct() {
        assert_ne!(static_control() as usize, button_control() as usize);
        assert_ne!(edit_control() as usize, button_control() as usize);
    }
}
