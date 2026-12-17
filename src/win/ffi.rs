//! Прямые объявления WinAPI (user32/kernel32) — только то, что нужно
//! win-слою. Нулевые зависимости: без windows-rs/winapi.
//!
//! Всё здесь `unsafe`-вызовы; безопасные обёртки живут в модулях-потребителях
//! (keyboard_hook, send_input, clipboard).

// имена WinAPI намеренно неидиоматичны: DWORD, WPARAM, KEYBDINPUT...
#![allow(non_snake_case, non_camel_case_types)]

use std::ffi::c_void;

pub type BOOL = i32;
pub type DWORD = u32;
pub type UINT = u32;
pub type WORD = u16;
pub type LONG = i32;
pub type WCHAR = u16;
pub type ULONG_PTR = usize;
pub type WPARAM = usize;
pub type LPARAM = isize;
pub type LRESULT = isize;
pub type HWND = *mut c_void;
pub type HANDLE = *mut c_void;
pub type HINSTANCE = *mut c_void;
pub type HMODULE = *mut c_void;
pub type HHOOK = *mut c_void;
pub type HKL = *mut c_void;
pub type HGLOBAL = *mut c_void;
pub type LPWSTR = *mut u16;
pub type LPCWSTR = *const u16;
pub type HINTERNET = *mut c_void;
pub type INTERNET_PORT = u16;

/// Тип хук-процедуры `SetWindowsHookExW`.
pub type HOOKPROC = Option<unsafe extern "system" fn(i32, WPARAM, LPARAM) -> LRESULT>;

/// Колбэк таймера `SetTimer` (не используется: сообщения WM_TIMER).
pub type TimerProc = unsafe extern "system" fn(HWND, UINT, usize, DWORD);

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct POINT {
    pub x: LONG,
    pub y: LONG,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MSG {
    pub hwnd: HWND,
    pub message: UINT,
    pub wParam: WPARAM,
    pub lParam: LPARAM,
    pub time: DWORD,
    pub pt: POINT,
}

/// Данные низкоуровневого хука клавиатуры (`KBDLLHOOKSTRUCT`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct KBDLLHOOKSTRUCT {
    pub vkCode: DWORD,
    pub scanCode: DWORD,
    pub flags: DWORD,
    pub time: DWORD,
    pub dwExtraInfo: ULONG_PTR,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct KEYBDINPUT {
    pub wVk: WORD,
    pub wScan: WORD,
    pub dwFlags: DWORD,
    pub time: DWORD,
    pub dwExtraInfo: ULONG_PTR,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MOUSEINPUT {
    pub dx: LONG,
    pub dy: LONG,
    pub mouseData: DWORD,
    pub dwFlags: DWORD,
    pub time: DWORD,
    pub dwExtraInfo: ULONG_PTR,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct HARDWAREINPUT {
    pub uMsg: DWORD,
    pub wParamL: WORD,
    pub wParamH: WORD,
}

/// Внутренности [`INPUT`]: объединение «одно из».
#[repr(C)]
#[derive(Clone, Copy)]
pub union INPUTUNION {
    pub ki: KEYBDINPUT,
    pub mi: MOUSEINPUT,
    pub hi: HARDWAREINPUT,
}

/// Структура `SendInput`: type + объединение. На x64 — ровно 40 байт.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct INPUT {
    pub r#type: DWORD,
    pub u: INPUTUNION,
}

// --- структуры UI ---

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ICONINFO {
    pub fIcon: BOOL,
    pub xHotspot: DWORD,
    pub yHotspot: DWORD,
    pub hbmMask: HANDLE,
    pub hbmColor: HANDLE,
}

/// Контекст фокуса GUI-потока (`GetGUIThreadInfo`, win/focus.rs).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct GUITHREADINFO {
    pub cbSize: DWORD,
    pub flags: DWORD,
    pub hwndActive: HWND,
    pub hwndFocus: HWND,
    pub hwndCapture: HWND,
    pub hwndMenuOwner: HWND,
    pub hwndMoveSize: HWND,
    pub hwndCaret: HWND,
    pub rcCaret: RECT,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NOTIFYICONDATAW {
    pub cbSize: DWORD,
    pub hWnd: HWND,
    pub uID: UINT,
    pub uFlags: DWORD,
    pub uCallbackMessage: UINT,
    pub hIcon: HANDLE, // HICON
    pub szTip: [u16; 128],
    pub dwState: DWORD,
    pub dwStateMask: DWORD,
    pub szInfo: [u16; 256],
    pub uVersion: UINT,
    pub guidItem: [u8; 16],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MENUITEMINFOW {
    pub cbSize: DWORD,
    pub fMask: DWORD,
    pub fType: DWORD,
    pub fState: DWORD,
    pub wID: UINT,
    pub hSubMenu: HANDLE, // HMENU
    pub hbmpChecked: HANDLE,
    pub hbmpUnchecked: HANDLE,
    pub dwItemData: ULONG_PTR,
    pub dwTypeData: LPWSTR,
    pub cch: DWORD,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct POINTL {
    pub x: LONG,
    pub y: LONG,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RECT {
    pub left: LONG,
    pub top: LONG,
    pub right: LONG,
    pub bottom: LONG,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SYSTEMTIME {
    pub wYear: WORD,
    pub wMonth: WORD,
    pub wDayOfWeek: WORD,
    pub wDay: WORD,
    pub wHour: WORD,
    pub wMinute: WORD,
    pub wSecond: WORD,
    pub wMilliseconds: WORD,
}

/// Класс окна (`RegisterClassW`).
#[repr(C)]
pub struct WNDCLASSW {
    pub style: UINT,
    pub lpfnWndProc: Option<unsafe extern "system" fn(HWND, UINT, WPARAM, LPARAM) -> LRESULT>,
    pub cbClsExtra: i32,
    pub cbWndExtra: i32,
    pub hInstance: HINSTANCE,
    pub hIcon: HANDLE,
    pub hCursor: HANDLE,
    pub hbrBackground: HANDLE,
    pub lpszMenuName: LPCWSTR,
    pub lpszClassName: LPCWSTR,
}

// --- константы ---

pub const WH_KEYBOARD_LL: i32 = 13;
pub const HC_ACTION: i32 = 0;
pub const LLKHF_EXTENDED: DWORD = 0x01;
pub const LLKHF_INJECTED: DWORD = 0x10;

pub const WM_QUIT: UINT = 0x0012;
pub const WM_KEYDOWN: UINT = 0x0100;
pub const WM_KEYUP: UINT = 0x0101;
pub const WM_SYSKEYDOWN: UINT = 0x0104;
pub const WM_SYSKEYUP: UINT = 0x0105;
/// Программное переключение раскладки (WM_INPUTLANGCHANGEREQUEST).
pub const WM_INPUTLANGCHANGEREQUEST: UINT = 0x0050;

// --- сообщения трея и окон ---
/// «Мышишь над значком» (Shell_NotifyIcon).
pub const WM_APP: UINT = 0x8000;
pub const WM_DESTROY: UINT = 0x0002;
pub const WM_CREATE: UINT = 0x0001;
pub const WM_CLOSE: UINT = 0x0010;
pub const WM_NULL: UINT = 0x0000;
pub const WM_COMMAND: UINT = 0x0111;
pub const WM_TIMER: UINT = 0x0113;
pub const WM_USER: UINT = 0x0400;
/// Сallback таймера SetTimer.
pub const WM_NIN_SELECT: UINT = WM_USER;
pub const WM_CONTEXTMENU: UINT = 0x007B;
pub const WM_LBUTTONUP: UINT = 0x0205;
pub const WM_RBUTTONUP: UINT = 0x0206;
pub const WM_RBUTTONCLK: UINT = 0x0207;
pub const WM_ACTIVATE: UINT = 0x0006;
pub const WM_SETFOCUS: UINT = 0x0007;
pub const WM_KILLFOCUS: UINT = 0x0008;
pub const WM_GETMINMAXINFO: UINT = 0x0024;
pub const WM_SIZE: UINT = 0x0005;
pub const WM_PAINT: UINT = 0x000F;
pub const WM_SETCURSOR: UINT = 0x0020;

pub const WS_OVERLAPPEDWINDOW: DWORD = 0x00CF_0000;
pub const WS_VISIBLE: DWORD = 0x1000_0000;
pub const WS_CHILD: DWORD = 0x4000_0000;
pub const WS_POPUP: DWORD = 0x8000_0000;
pub const WS_CAPTION: DWORD = 0x00C0_0000;
pub const WS_SYSMENU: DWORD = 0x0008_0000;
pub const WS_MINIMIZEBOX: DWORD = 0x0002_0000;
pub const WS_THICKFRAME: DWORD = 0x0004_0000;
pub const WS_EX_APPWINDOW: DWORD = 0x0004_0000;
pub const WS_EX_TOOLWINDOW: DWORD = 0x0000_0080;
pub const WS_EX_TOPMOST: DWORD = 0x0000_0008;

pub const SW_SHOW: i32 = 5;
pub const SW_HIDE: i32 = 0;
pub const SW_SHOWNORMAL: i32 = 1;

pub const CW_USEDEFAULT: i32 = 0x8000_0000_u32 as i32;

pub const BS_CHECKBOX: DWORD = 0x0002;
pub const BS_AUTOCHECKBOX: DWORD = 0x0003;
pub const BS_PUSHBUTTON: DWORD = 0x0000;
pub const BS_GROUPBOX: DWORD = 0x0007;
pub const BS_RADIOBUTTON: DWORD = 0x0004;
pub const WS_TABSTOP: DWORD = 0x0001_0000;
pub const WS_BORDER: DWORD = 0x0080_0000;
pub const WS_VSCROLL: DWORD = 0x0020_0000;
pub const ES_AUTOHSCROLL: DWORD = 0x0080;
pub const ES_AUTOVSCROLL: DWORD = 0x0040;
pub const ES_MULTILINE: DWORD = 0x0004;
pub const ES_WANTRETURN: DWORD = 0x1000;
pub const ES_READONLY: DWORD = 0x0800;
pub const ES_PASSWORD: DWORD = 0x0020;
pub const SS_LEFT: DWORD = 0x0000;
pub const SS_EDITCONTROL: DWORD = 0x2000;

pub const WM_SETTEXT: UINT = 0x000C;
pub const BM_GETCHECK: UINT = 0x00F0;
pub const BM_SETCHECK: UINT = 0x00F1;
pub const BST_CHECKED: i32 = 1;
pub const BST_UNCHECKED: i32 = 0;
pub const WM_GETTEXT: UINT = 0x000D;
pub const WM_GETTEXTLENGTH: UINT = 0x000E;

pub const COLOR_WINDOW: i32 = 5;
pub const COLOR_BTNFACE: i32 = 15;

// --- скролл и шрифт диалогов (окно настроек: контент выше окна) ---
/// Стандартный GUI-шрифт (GetStockObject): MS Shell Dlg/Segoe — полная кириллица.
pub const DEFAULT_GUI_FONT: i32 = 17;
pub const WM_SETFONT: UINT = 0x0030;
pub const WM_VSCROLL: UINT = 0x0115;
pub const GWL_STYLE: i32 = -16;
pub const SPI_GETWORKAREA: UINT = 0x0030;
/// Код вертикальной полосы прокрутки (SetScrollInfo/GetScrollInfo).
pub const SB_VERT: i32 = 1;
pub const SB_LINEUP: usize = 0;
pub const SB_LINEDOWN: usize = 1;
pub const SB_PAGEUP: usize = 2;
pub const SB_PAGEDOWN: usize = 3;
pub const SB_THUMBPOSITION: usize = 4;
pub const SB_THUMBTRACK: usize = 5;
pub const SB_ENDSCROLL: usize = 8;
pub const SIF_RANGE: UINT = 0x0001;
pub const SIF_PAGE: UINT = 0x0002;
pub const SIF_POS: UINT = 0x0004;
pub const SIF_DISABLENOSCROLL: UINT = 0x0008;
pub const SW_SCROLLCHILDREN: UINT = 0x0001;
pub const SW_INVALIDATE: UINT = 0x0002;
pub const SWP_NOSIZE: UINT = 0x0001;
pub const SWP_NOMOVE: UINT = 0x0002;
pub const SWP_NOZORDER: UINT = 0x0004;
pub const SWP_FRAMECHANGED: UINT = 0x0020;

/// Параметры полосы прокрутки (`SetScrollInfo`/`GetScrollInfo`).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SCROLLINFO {
    pub cbSize: UINT,
    pub fMask: UINT,
    pub nMin: i32,
    pub nMax: i32,
    pub nPage: UINT,
    pub nPos: i32,
    pub nTrackPos: i32,
}

pub const NIF_MESSAGE: DWORD = 0x0001;
pub const NIF_ICON: DWORD = 0x0002;
pub const NIF_TIP: DWORD = 0x0004;
pub const NIF_INFO: DWORD = 0x0010;
pub const NIM_ADD: DWORD = 0x0000;
pub const NIM_MODIFY: DWORD = 0x0001;
pub const NIM_DELETE: DWORD = 0x0002;
pub const NIM_SETVERSION: DWORD = 0x0004;
pub const NOTIFYICON_VERSION_4: UINT = 4;

pub const MIIM_STATE: DWORD = 0x0001;
pub const MIIM_ID: DWORD = 0x0002;
pub const MIIM_SUBMENU: DWORD = 0x0004;
pub const MIIM_STRING: DWORD = 0x0040;
pub const MFT_STRING: DWORD = 0x0000;
pub const MFT_SEPARATOR: DWORD = 0x0080;
pub const MFS_ENABLED: DWORD = 0x0000;
pub const MFS_DISABLED: DWORD = 0x0003;
pub const MFS_CHECKED: DWORD = 0x0008;
pub const MFS_UNCHECKED: DWORD = 0x0000;
pub const TPM_RIGHTBUTTON: DWORD = 0x0002;
pub const TPM_BOTTOMALIGN: DWORD = 0x0020;
pub const TPM_RETURNCMD: DWORD = 0x0100;

pub const IMAGE_ICON: DWORD = 1;
pub const LR_DEFAULTCOLOR: DWORD = 0x0000;
pub const LR_DEFAULTSIZE: DWORD = 0x0040;
pub const SHUTDOWN_PRIVILEGE: DWORD = 19;

pub const USER_DEFAULT_SCREEN_DPI: DWORD = 96;
pub const DT_LEFT: DWORD = 0x0000;
pub const DT_WORDBREAK: DWORD = 0x0010;
pub const DT_NOPREFIX: DWORD = 0x0800;

pub const INPUT_KEYBOARD: DWORD = 1;
pub const KEYEVENTF_EXTENDEDKEY: DWORD = 0x0001;
pub const KEYEVENTF_KEYUP: DWORD = 0x0002;
pub const KEYEVENTF_UNICODE: DWORD = 0x0004;

pub const CF_UNICODETEXT: UINT = 13;
/// Изображение в буфере обмена: сырой DIB (BITMAPINFOHEADER + пиксели).
pub const CF_DIB: UINT = 8;
pub const GMEM_MOVEABLE: UINT = 0x0002;

pub const PROCESS_QUERY_LIMITED_INFORMATION: DWORD = 0x1000;

// --- консоль (win/console.rs): GUI-подсистема + CLI с выводом ---
/// Идентификатор «прицепиться к консоли родительского процесса».
pub const ATTACH_PARENT_PROCESS: DWORD = 0xFFFF_FFFF;
/// Номера стандартных хэндлов ((DWORD)−10/−11/−12).
pub const STD_INPUT_HANDLE: DWORD = 0xFFFF_FFF6;
pub const STD_OUTPUT_HANDLE: DWORD = 0xFFFF_FFF5;
pub const STD_ERROR_HANDLE: DWORD = 0xFFFF_FFF4;
pub const GENERIC_READ: DWORD = 0x8000_0000;
pub const GENERIC_WRITE: DWORD = 0x4000_0000;
pub const FILE_SHARE_READ: DWORD = 0x0000_0001;
pub const FILE_SHARE_WRITE: DWORD = 0x0000_0002;
pub const OPEN_EXISTING: DWORD = 3;
/// Неверный хэндл ((HANDLE)−1) — вместе с NULL означает «хэндла нет».
pub const INVALID_HANDLE_VALUE: HANDLE = usize::MAX as HANDLE;

pub const LANG_EN_US: u32 = 0x0409;
pub const LANG_RU_RU: u32 = 0x0419;

/// HKL раскладок (старшее слово — устройство, младшее — язык).
pub const HKL_EN_US: usize = 0x0409_0409;
pub const HKL_RU_RU: usize = 0x0419_0419;

// --- WinHTTP ---
pub const WINHTTP_ACCESS_TYPE_DEFAULT_PROXY: DWORD = 0;
pub const WINHTTP_FLAG_SECURE: DWORD = 0x0080_0000;
pub const WINHTTP_QUERY_STATUS_CODE: DWORD = 19;
pub const WINHTTP_QUERY_FLAG_NUMBER: DWORD = 0x2000_0000;
pub const WINHTTP_QUERY_RAW_HEADERS_CRLF: DWORD = 22;
pub const INTERNET_DEFAULT_HTTPS_PORT: INTERNET_PORT = 443;
pub const INTERNET_DEFAULT_HTTP_PORT: INTERNET_PORT = 80;

#[link(name = "user32")]
unsafe extern "system" {
    pub fn SetWindowsHookExW(
        idHook: i32,
        lpfn: HOOKPROC,
        hmod: HINSTANCE,
        dwThreadId: DWORD,
    ) -> HHOOK;
    pub fn UnhookWindowsHookEx(hhk: HHOOK) -> BOOL;
    pub fn CallNextHookEx(hhk: HHOOK, nCode: i32, wParam: WPARAM, lParam: LPARAM) -> LRESULT;
    pub fn GetMessageW(
        lpMsg: *mut MSG,
        hWnd: HWND,
        wMsgFilterMin: UINT,
        wMsgFilterMax: UINT,
    ) -> i32;
    pub fn PostThreadMessageW(idThread: DWORD, Msg: UINT, wParam: WPARAM, lParam: LPARAM) -> BOOL;
    pub fn PostMessageW(hWnd: HWND, Msg: UINT, wParam: WPARAM, lParam: LPARAM) -> BOOL;
    pub fn SendMessageW(hWnd: HWND, Msg: UINT, wParam: WPARAM, lParam: LPARAM) -> LRESULT;
    pub fn DefWindowProcW(hWnd: HWND, Msg: UINT, wParam: WPARAM, lParam: LPARAM) -> LRESULT;
    pub fn DispatchMessageW(lpMsg: *const MSG) -> LRESULT;
    pub fn TranslateMessage(lpMsg: *const MSG) -> BOOL;
    pub fn PeekMessageW(
        lpMsg: *mut MSG,
        hWnd: HWND,
        wMsgFilterMin: UINT,
        wMsgFilterMax: UINT,
        wRemoveMsg: UINT,
    ) -> BOOL;
    pub fn RegisterClassW(lpWndClass: *const WNDCLASSW) -> WORD;
    pub fn CreateWindowExW(
        dwExStyle: DWORD,
        lpClassName: LPCWSTR,
        lpWindowName: LPCWSTR,
        dwStyle: DWORD,
        x: i32,
        y: i32,
        nWidth: i32,
        nHeight: i32,
        hWndParent: HWND,
        hMenu: HANDLE,
        hInstance: HINSTANCE,
        lpParam: *mut c_void,
    ) -> HWND;
    pub fn DestroyWindow(hWnd: HWND) -> BOOL;
    pub fn FindWindowW(lpClassName: LPCWSTR, lpWindowName: LPCWSTR) -> HWND;
    pub fn ShowWindow(hWnd: HWND, nCmdShow: i32) -> BOOL;
    pub fn UpdateWindow(hWnd: HWND) -> BOOL;
    pub fn SetWindowTextW(hWnd: HWND, lpString: LPCWSTR) -> BOOL;
    pub fn GetWindowTextW(hWnd: HWND, lpString: LPWSTR, nMaxCount: i32) -> i32;
    pub fn GetWindowTextLengthW(hWnd: HWND) -> i32;
    pub fn GetDlgItem(hDlg: HWND, nIDDlgItem: i32) -> HWND;
    pub fn EnableWindow(hWnd: HWND, bEnable: BOOL) -> BOOL;
    pub fn SetFocus(hWnd: HWND) -> HWND;
    pub fn GetFocus() -> HWND;
    pub fn IsWindow(hWnd: HWND) -> BOOL;
    pub fn IsWindowVisible(hWnd: HWND) -> BOOL;
    pub fn GetClientRect(hWnd: HWND, lpRect: *mut RECT) -> BOOL;
    pub fn GetWindowRect(hWnd: HWND, lpRect: *mut RECT) -> BOOL;
    pub fn MoveWindow(
        hWnd: HWND,
        x: i32,
        y: i32,
        nWidth: i32,
        nHeight: i32,
        bRepaint: BOOL,
    ) -> BOOL;
    pub fn ScreenToClient(hWnd: HWND, lpPoint: *mut POINT) -> BOOL;
    pub fn GetCursorPos(lpPoint: *mut POINT) -> BOOL;
    pub fn GetSystemMetrics(nIndex: i32) -> i32;
    pub fn SetTimer(
        hWnd: HWND,
        nIDEvent: usize,
        uElapse: UINT,
        lpTimerFunc: Option<TimerProc>,
    ) -> usize;
    pub fn KillTimer(hWnd: HWND, uIDEvent: usize) -> BOOL;
    pub fn MessageBoxW(hWnd: HWND, lpText: LPCWSTR, lpCaption: LPCWSTR, uType: DWORD) -> i32;
    pub fn MessageBeep(uType: DWORD) -> BOOL;
    pub fn LoadCursorW(hInstance: HINSTANCE, lpCursorName: LPCWSTR) -> HANDLE;
    pub fn LoadIconW(hInstance: HINSTANCE, lpIconName: LPCWSTR) -> HANDLE;
    pub fn SetForegroundWindow(hWnd: HWND) -> BOOL;
    pub fn GetForegroundWindow() -> HWND;
    pub fn SendInput(cInputs: UINT, pInputs: *const INPUT, cbSize: i32) -> UINT;
    pub fn OpenClipboard(hWndNewOwner: HWND) -> BOOL;
    pub fn CloseClipboard() -> BOOL;
    pub fn EmptyClipboard() -> BOOL;
    pub fn GetClipboardData(uFormat: UINT) -> HANDLE;
    pub fn SetClipboardData(uFormat: UINT, hMem: HANDLE) -> HANDLE;
    pub fn IsClipboardFormatAvailable(format: UINT) -> BOOL;
    /// Перечислить форматы открытого буфера (0 — начать заново).
    pub fn EnumClipboardFormats(format: UINT) -> UINT;
    pub fn GetWindowThreadProcessId(hWnd: HWND, lpdwProcessId: *mut DWORD) -> DWORD;
    pub fn GetKeyboardLayout(idThread: DWORD) -> HKL;
    /// Синхронное состояние клавиши (тумблеры: CapsLock/NumLock).
    pub fn GetKeyState(nVirtKey: i32) -> i16;
    /// Асинхронное (физическое) состояние клавиши, старший бит — зажата.
    pub fn GetAsyncKeyState(nVirtKey: i32) -> i16;
    /// Контекст фокуса/каретки GUI-потока (win/focus.rs).
    pub fn GetGUIThreadInfo(idThread: DWORD, lpgui: *mut GUITHREADINFO) -> BOOL;
    pub fn CreateIconIndirect(piconinfo: *const ICONINFO) -> HANDLE;
    pub fn DestroyIcon(hIcon: HANDLE) -> BOOL;
    pub fn CreatePopupMenu() -> HANDLE; // HMENU
    pub fn DestroyMenu(hMenu: HANDLE) -> BOOL;
    pub fn AppendMenuW(hMenu: HANDLE, uFlags: DWORD, uIDNewItem: usize, lpNewItem: LPCWSTR)
    -> BOOL;
    pub fn InsertMenuItemW(
        hMenu: HANDLE,
        uItem: UINT,
        fByPosition: BOOL,
        lpmii: *const MENUITEMINFOW,
    ) -> BOOL;
    pub fn TrackPopupMenuEx(
        hMenu: HANDLE,
        uFlags: DWORD,
        x: i32,
        y: i32,
        hWnd: HWND,
        lptpm: *const c_void,
    ) -> UINT;
    pub fn SystemParametersInfoW(
        uiAction: UINT,
        uiParam: UINT,
        pvParam: *mut c_void,
        fWinIni: UINT,
    ) -> BOOL;
    pub fn AdjustWindowRect(lpRect: *mut RECT, dwStyle: DWORD, bMenu: BOOL) -> BOOL;
    pub fn SetWindowPos(
        hWnd: HWND,
        hWndInsertAfter: HWND,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        uFlags: UINT,
    ) -> BOOL;
    pub fn SetWindowLongPtrW(hWnd: HWND, nIndex: i32, dwNewLong: isize) -> isize;
    pub fn GetWindowLongPtrW(hWnd: HWND, nIndex: i32) -> isize;
    pub fn SetScrollInfo(hWnd: HWND, nBar: i32, lpsi: *const SCROLLINFO, fRedraw: BOOL) -> i32;
    pub fn GetScrollInfo(hWnd: HWND, nBar: i32, lpsi: *mut SCROLLINFO) -> BOOL;
    pub fn ScrollWindowEx(
        hWnd: HWND,
        dx: i32,
        dy: i32,
        prcScroll: *const RECT,
        prcClip: *const RECT,
        hrgnUpdate: HANDLE,
        prcUpdate: *mut RECT,
        flags: UINT,
    ) -> BOOL;
}

#[link(name = "shell32")]
unsafe extern "system" {
    pub fn Shell_NotifyIconW(dwMessage: DWORD, lpData: *mut NOTIFYICONDATAW) -> BOOL;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    pub fn CreateBitmap(
        nWidth: i32,
        nHeight: i32,
        cPlanes: DWORD,
        cBitsPerPel: DWORD,
        lpvBits: *const c_void,
    ) -> HANDLE;
    pub fn CreateCompatibleDC(hdc: HANDLE) -> HANDLE;
    pub fn DeleteDC(hdc: HANDLE) -> BOOL;
    pub fn DeleteObject(hObject: HANDLE) -> BOOL;
    pub fn SelectObject(hdc: HANDLE, hgdiobj: HANDLE) -> HANDLE;
    pub fn GetStockObject(iObject: i32) -> HANDLE;
    pub fn GetDC(hWnd: HWND) -> HANDLE;
    pub fn ReleaseDC(hWnd: HWND, hdc: HANDLE) -> i32;
    pub fn SetPixel(hdc: HANDLE, x: i32, y: i32, color: DWORD) -> DWORD;
    pub fn CreateSolidBrush(color: DWORD) -> HANDLE;
    pub fn FillRect(hdc: HANDLE, lprc: *const RECT, hbr: HANDLE) -> i32;
    pub fn SetBkMode(hdc: HANDLE, mode: i32) -> i32;
    pub fn SetTextColor(hdc: HANDLE, color: DWORD) -> DWORD;
    pub fn DrawTextW(
        hdc: HANDLE,
        lpchText: LPCWSTR,
        cchText: i32,
        lpRect: *mut RECT,
        uFormat: DWORD,
    ) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    pub fn GetModuleHandleW(lpModuleName: LPCWSTR) -> HMODULE;
    pub fn GlobalAlloc(uFlags: UINT, dwBytes: usize) -> HGLOBAL;
    pub fn GlobalLock(hMem: HGLOBAL) -> *mut c_void;
    pub fn GlobalUnlock(hMem: HGLOBAL) -> BOOL;
    pub fn GlobalFree(hMem: HGLOBAL) -> HGLOBAL;
    pub fn GlobalSize(hMem: HGLOBAL) -> usize;
    pub fn GetLastError() -> DWORD;
    pub fn GetCurrentThreadId() -> DWORD;
    pub fn OpenProcess(dwDesiredAccess: DWORD, bInheritHandle: BOOL, dwProcessId: DWORD) -> HANDLE;
    pub fn QueryFullProcessImageNameW(
        hProcess: HANDLE,
        dwFlags: DWORD,
        lpExeName: LPWSTR,
        lpdwSize: *mut DWORD,
    ) -> BOOL;
    pub fn CloseHandle(hObject: HANDLE) -> BOOL;
    pub fn GetLocalTime(lpSystemTime: *mut SYSTEMTIME);
    pub fn AttachConsole(dwProcessId: DWORD) -> BOOL;
    pub fn GetStdHandle(nStdHandle: DWORD) -> HANDLE;
    pub fn SetStdHandle(nStdHandle: DWORD, hHandle: HANDLE) -> BOOL;
    pub fn CreateFileW(
        lpFileName: LPCWSTR,
        dwDesiredAccess: DWORD,
        dwShareMode: DWORD,
        lpSecurityAttributes: *const c_void,
        dwCreationDisposition: DWORD,
        dwFlagsAndAttributes: DWORD,
        hTemplateFile: HANDLE,
    ) -> HANDLE;
}

#[link(name = "winhttp")]
unsafe extern "system" {
    pub fn WinHttpOpen(
        pszAgentW: LPCWSTR,
        dwAccessType: DWORD,
        pszProxyW: LPCWSTR,
        pszProxyBypassW: LPCWSTR,
        dwFlags: DWORD,
    ) -> HINTERNET;
    pub fn WinHttpCloseHandle(hInternet: HINTERNET) -> BOOL;
    pub fn WinHttpConnect(
        hSession: HINTERNET,
        pswzServerName: LPCWSTR,
        nServerPort: INTERNET_PORT,
        dwReserved: DWORD,
    ) -> HINTERNET;
    pub fn WinHttpOpenRequest(
        hConnect: HINTERNET,
        pwszVerb: LPCWSTR,
        pwszObjectName: LPCWSTR,
        pwszVersion: LPCWSTR,
        pwszReferer: LPCWSTR,
        ppwszAcceptTypes: *const LPCWSTR,
        dwFlags: DWORD,
    ) -> HINTERNET;
    pub fn WinHttpSendRequest(
        hRequest: HINTERNET,
        pwszHeaders: LPCWSTR,
        dwHeadersLength: DWORD,
        lpOptional: *const c_void,
        dwOptionalLength: DWORD,
        dwTotalLength: DWORD,
        dwContext: usize,
    ) -> BOOL;
    pub fn WinHttpReceiveResponse(hRequest: HINTERNET, lpReserved: *const c_void) -> BOOL;
    pub fn WinHttpQueryHeaders(
        hRequest: HINTERNET,
        dwInfoLevel: DWORD,
        pwszName: LPCWSTR,
        lpBuffer: *mut c_void,
        lpdwBufferLength: *mut DWORD,
        lpdwIndex: *mut DWORD,
    ) -> BOOL;
    pub fn WinHttpReadData(
        hRequest: HINTERNET,
        lpBuffer: *mut c_void,
        dwNumberOfBytesToRead: DWORD,
        lpdwNumberOfBytesRead: *mut DWORD,
    ) -> BOOL;
    pub fn WinHttpQueryDataAvailable(
        hRequest: HINTERNET,
        lpdwNumberOfBytesAvailable: *mut DWORD,
    ) -> BOOL;
}
