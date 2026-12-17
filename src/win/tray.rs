//! Трей Windows: значок-флаг текущей раскладки и меню (этап 5, задача 15).
//!
//! Значок — [`Shell_NotifyIconW`]; иконка создаётся программно из пикселей
//! [`flag_icon_argb`](crate::ui::flag_icon_argb) (32×32 ARGB → цветовой и
//! масочный `CreateBitmap`-слои через `CreateIconIndirect`). Меню —
//! `CreatePopupMenu` + `AppendMenuW`, показывается по правому клику.
//!
//! Смена раскладки отслеживается таймером `SetTimer` (как в P_Switcher —
//! WinAPI-событий для этого не требуется). Трей решений не принимает:
//! меню собирается из [`tray_menu`](crate::ui::tray_menu), действия уходят
//! наружу колбэком; цикл сообщений крутит [`Tray::run`] в вызывающем потоке
//! и завершается по пункту «Выход» (возврат `true`) или закрытию окна.
//!
//! Всё — `#[cfg(windows)]`: логика меню и пиксели иконки платформонезависимы
//! и покрыты тестами в [`crate::ui`].

use crate::core::layout::Language;
use crate::core::settings::Settings;
use crate::ui::{ICON_SIZE, flag_icon_argb, tray_menu, tray_tooltip};
use crate::win::ffi::*;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};

/// Сообщение колбэка трея (`NOTIFYICONDATAW.uCallbackMessage`).
const WM_APP_TRAY: UINT = 0x8000;
/// Идентификатор значка в трее.
const TRAY_ID: UINT = 1;
const MENU_COMMAND_BASE: UINT = 100;
/// Идентификатор таймера опроса раскладки.
const POLL_TIMER_ID: usize = 1;

/// Локальное время Windows для подстановок шаблонов ({date}/{time}).
pub fn local_moment() -> crate::core::templates::Moment {
    let mut st = SYSTEMTIME {
        wYear: 0,
        wMonth: 0,
        wDayOfWeek: 0,
        wDay: 0,
        wHour: 0,
        wMinute: 0,
        wSecond: 0,
        wMilliseconds: 0,
    };
    unsafe { GetLocalTime(&mut st) };
    crate::core::templates::Moment {
        date: format!("{:02}.{:02}.{}", st.wDay, st.wMonth, st.wYear),
        time: format!("{:02}:{:02}", st.wHour, st.wMinute),
    }
}

/// Источники состояния для трея (колбэки приложения).
pub struct TraySources {
    pub layout: Box<dyn Fn() -> Option<Language> + Send + Sync>,
    pub enabled: Box<dyn Fn() -> bool + Send + Sync>,
    pub settings: Box<dyn Fn() -> Settings + Send + Sync>,
    pub last_word: Box<dyn Fn() -> Option<String> + Send + Sync>,
    pub action: Box<dyn Fn(&str) + Send + Sync>,
}

/// Живой трей: значок + меню + таймер опроса; цикл сообщений — [`Tray::run`].
pub struct Tray;

impl Tray {
    /// Запустить трей и крутить его message loop в вызывающем потоке.
    ///
    /// Возврат: `true` — пользователь выбрал «Выход» (приложение
    /// останавливается), `false` — цикл оборван иначе (ошибка/WM_QUIT).
    ///
    /// `poll_ms` — период опроса раскладки (P_Switcher: 700 мс).
    pub fn run(sources: TraySources, poll_ms: u32) -> bool {
        let quit = AtomicBool::new(false);
        let hwnd = create_tray_window();
        TRAY_TLS.with(|t| {
            *t.borrow_mut() = Some(TrayTls {
                hwnd,
                hicon: std::ptr::null_mut(),
                quit: &quit,
                sources,
            })
        });
        unsafe {
            SetTimer(hwnd, POLL_TIMER_ID, poll_ms, None);
            update_from_state();
            let mut msg = MSG::default();
            loop {
                let r = GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0);
                if r <= 0 {
                    break; // WM_QUIT или ошибка
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            // прибрать значок и таймер
            let mut nid = notify_icon_data(hwnd, std::ptr::null_mut());
            Shell_NotifyIconW(NIM_DELETE, &mut nid);
            KillTimer(hwnd, POLL_TIMER_ID);
        }
        TRAY_TLS.with(|t| *t.borrow_mut() = None);
        quit.load(Ordering::Relaxed)
    }

    /// Обновить значок/подсказку по состоянию (внутри цикла).
    #[allow(clippy::too_many_arguments)]
    fn update(
        hwnd: HWND,
        hicon: &mut HANDLE,
        lang: Option<Language>,
        enabled: bool,
        profile: &str,
    ) {
        let pixels = flag_icon_argb(lang, enabled);
        let new_icon = icon_from_argb(&pixels);
        let mut nid = notify_icon_data(hwnd, new_icon);
        // подсказка значка: только символы обычной раскладки (задача 31)
        let tip: Vec<u16> = crate::ui::plain_text(&tray_tooltip(lang, enabled, profile))
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        nid.szTip[..tip.len()].copy_from_slice(&tip);
        let msg = if hicon.is_null() { NIM_ADD } else { NIM_MODIFY };
        unsafe { Shell_NotifyIconW(msg, &mut nid) };
        if msg == NIM_ADD {
            nid.uVersion = NOTIFYICON_VERSION_4;
            unsafe { Shell_NotifyIconW(NIM_SETVERSION, &mut nid) };
        }
        if !hicon.is_null() {
            unsafe { DestroyIcon(*hicon) };
        }
        *hicon = new_icon;
    }
}

/// Состояние цикла трея (TLS потока, где крутится [`Tray::run`]).
struct TrayTls {
    hwnd: HWND,
    hicon: HANDLE,
    quit: *const AtomicBool,
    sources: TraySources,
}

thread_local! {
    static TRAY_TLS: std::cell::RefCell<Option<TrayTls>> =
        const { std::cell::RefCell::new(None) };
}

/// Обновить значок/подсказку по колбэкам состояния.
fn update_from_state() {
    TRAY_TLS.with(|c| {
        if let Ok(mut guard) = c.try_borrow_mut() {
            if let Some(ctx) = guard.as_mut() {
                let lang = (ctx.sources.layout)();
                let enabled = (ctx.sources.enabled)();
                let profile = active_profile_name(ctx);
                Tray::update(ctx.hwnd, &mut ctx.hicon, lang, enabled, &profile);
            }
        }
    });
}

/// Имя активного AI-профиля из снимка настроек.
fn active_profile_name(ctx: &TrayTls) -> String {
    (ctx.sources.settings)().ai.active_profile
}

/// Показать меню трея; выполнить действие клика.
fn show_menu(ctx: &mut TrayTls) {
    let settings = (ctx.sources.settings)();
    let last_word = (ctx.sources.last_word)().unwrap_or_default();
    let items = tray_menu(
        &settings,
        if last_word.is_empty() {
            None
        } else {
            Some(&last_word)
        },
    );
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        for (i, item) in items.iter().enumerate() {
            // метки меню: только символы обычной раскладки (задача 31)
            let text: Vec<u16> = crate::ui::plain_text(&item.label)
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let mut flags = MFT_STRING | MFS_ENABLED;
            if item.checked == Some(true) {
                flags |= MFS_CHECKED;
            } else if item.checked == Some(false) {
                flags |= MFS_UNCHECKED;
            }
            if item.disabled {
                flags |= MFS_DISABLED;
            }
            AppendMenuW(menu, flags, (MENU_COMMAND_BASE as usize) + i, text.as_ptr());
        }
        let mut pt = POINT::default();
        GetCursorPos(&mut pt);
        SetForegroundWindow(ctx.hwnd);
        let cmd = TrackPopupMenuEx(
            menu,
            TPM_RIGHTBUTTON | TPM_BOTTOMALIGN | TPM_RETURNCMD,
            pt.x,
            pt.y,
            ctx.hwnd,
            std::ptr::null(),
        );
        DestroyMenu(menu);
        PostMessageW(ctx.hwnd, WM_NULL, 0, 0);
        let index = cmd
            .checked_sub(MENU_COMMAND_BASE)
            .map(|index| index as usize);
        if let Some(item) = index.and_then(|index| items.get(index)) {
            if item.action == "tray:quit" {
                (*ctx.quit).store(true, Ordering::Relaxed);
                PostMessageW(ctx.hwnd, WM_QUIT, 0, 0);
            } else {
                (ctx.sources.action)(&item.action);
            }
        }
    }
}

/// Собрать `NOTIFYICONDATAW` для окна+иконки.
fn notify_icon_data(hwnd: HWND, hicon: HANDLE) -> NOTIFYICONDATAW {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as DWORD,
        hWnd: hwnd,
        uID: TRAY_ID,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_APP_TRAY,
        hIcon: hicon,
        szTip: [0; 128],
        dwState: 0,
        dwStateMask: 0,
        szInfo: [0; 256],
        uVersion: 0,
        guidItem: [0; 16],
    };
    let tip: Vec<u16> = "P_Switcher"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    nid.szTip[..tip.len()].copy_from_slice(&tip);
    nid
}

/// ARGB-пиксели (BGRA-байты) → HICON через `CreateIconIndirect`.
fn icon_from_argb(pixels_bgra: &[u8]) -> HANDLE {
    let size = ICON_SIZE as usize;
    let mut color_bits = vec![0u32; size * size];
    let mut mask_bits = vec![0u8; size.div_ceil(8) * size];
    for i in 0..size * size {
        let b = pixels_bgra[i * 4] as u32;
        let g = pixels_bgra[i * 4 + 1] as u32;
        let r = pixels_bgra[i * 4 + 2] as u32;
        let a = pixels_bgra[i * 4 + 3] as u32;
        color_bits[i] = (a << 24) | (r << 16) | (g << 8) | b;
        // маска: 1 = прозрачный (alpha==0)
        let row = i / size;
        let col = i % size;
        if a == 0 {
            mask_bits[row * size.div_ceil(8) + col / 8] |= 1 << (7 - col % 8);
        }
    }
    unsafe {
        let color = CreateBitmap(
            size as i32,
            size as i32,
            1,
            32,
            color_bits.as_ptr() as *const c_void,
        );
        let mask = CreateBitmap(
            size as i32,
            size as i32,
            1,
            1,
            mask_bits.as_ptr() as *const c_void,
        );
        let info = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
        let hicon = CreateIconIndirect(&info);
        DeleteObject(color);
        DeleteObject(mask);
        hicon
    }
}

/// Скрытое окно для колбэков трея (класс «PswTrayWnd»).
fn create_tray_window() -> HWND {
    unsafe {
        let class_name: Vec<u16> = "PswTrayWnd"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let hinstance = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(tray_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: std::ptr::null_mut(),
            hCursor: LoadCursorW(std::ptr::null_mut(), 32512 as LPCWSTR), // IDC_ARROW
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class_name.as_ptr(),
        };
        RegisterClassW(&wc);
        CreateWindowExW(
            WS_EX_TOOLWINDOW, // не в taskbar
            class_name.as_ptr(),
            std::ptr::null(),
            0, // скрытое
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinstance,
            std::ptr::null_mut(),
        )
    }
}

/// Процедура окна трея: клики значка, таймер опроса, команды меню.
unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: UINT,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_TIMER if wparam == POLL_TIMER_ID => {
            update_from_state();
            0
        }
        m if m == WM_APP_TRAY => {
            let mouse = (lparam & 0xFFFF) as UINT;
            if mouse == WM_RBUTTONUP || mouse == WM_CONTEXTMENU as UINT {
                TRAY_TLS.with(|c| {
                    if let Ok(mut guard) = c.try_borrow_mut() {
                        if let Some(ctx) = guard.as_mut() {
                            show_menu(ctx);
                        }
                    }
                });
            } else if mouse == WM_LBUTTONUP {
                update_from_state();
            }
            0
        }
        WM_DESTROY => {
            unsafe { PostMessageW(hwnd, WM_QUIT, 0, 0) };
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
