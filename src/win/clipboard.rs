//! Буфер обмена Windows: чтение/запись текста, снимок/восстановление, история.
//!
//! Текст — `CF_UNICODETEXT`. Чистая логика ([`ClipboardHistory`],
//! [`ClipboardSnapshot`]) доступна на всех платформах и покрыта тестами;
//! вызовы WinAPI — только на Windows.
//!
//! Исключения менеджеров паролей: по имени процесса foreground-окна.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Имена процессов менеджеров паролей (lowercase, с `.exe` и без).
pub const DEFAULT_PASSWORD_MANAGERS: &[&str] = &[
    "keepass",
    "keepassxc",
    "keepassxc-proxy",
    "1password",
    "1password.exe",
    "bitwarden",
    "bitwarden.exe",
    "lastpass",
    "dashlane",
    "enpass",
    "roboform",
    "passwordsafe",
    "pwsafe",
    "authenticator",
    "authy",
];

/// Тип содержимого записи истории.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipKind {
    Text,
    /// Изображение (CF_DIB, сырые байты в [`HistoryEntry::image_dib`]).
    Image,
    Empty,
    Other,
}

/// Снимок содержимого буфера (для временной подмены и восстановления).
///
/// `restorable=false` — в буфере есть форматы, которые снимок не
/// восстанавливает (скопированные файлы CF_HDROP и прочие чужие): restore
/// обязан отказаться от записи, иначе чужое содержимое теряется безвозвратно
/// (Python-баг #37: «Копировать» в Проводнике не работает, «Вставить» серый).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClipboardSnapshot {
    /// Текст (если в буфере было что-то текстовое).
    pub text: Option<String>,
    /// Был ли текст в буфере.
    pub has_text: bool,
    /// Изображение (сырые байты CF_DIB), если было.
    pub dib: Option<Vec<u8>>,
    /// Было ли изображение в буфере.
    pub has_dib: bool,
    /// Снимок можно восстановить без потери чужих форматов.
    pub restorable: bool,
}

/// Форматы, которые снимок восстанавливает: Unicode-текст (спутники
/// CF_TEXT/CF_OEMTEXT/CF_LOCALE система создаёт к нему сама) и картинка
/// CF_DIB (CF_PALETTE — сопутствующая палитра, дублируется в заголовке DIB).
/// Всё прочее — CF_HDROP (скопированные файлы), CF_BITMAP, CF_DIBV5 и
/// зарегистрированные форматы приложений — снимок не сохраняет.
#[cfg(windows)]
const RESTORABLE_FORMATS: &[crate::win::ffi::UINT] = &[
    1,  // CF_TEXT
    7,  // CF_OEMTEXT
    8,  // CF_DIB
    9,  // CF_PALETTE
    13, // CF_UNICODETEXT
    16, // CF_LOCALE
];

static NEXT_ENTRY_ID: AtomicU64 = AtomicU64::new(1);

fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// Запись истории копирований.
#[derive(Clone, Debug)]
pub struct HistoryEntry {
    /// Идентификатор записи (для удаления/закрепления из UI).
    pub id: u64,
    pub kind: ClipKind,
    pub text: Option<String>,
    /// Сырые байты DIB (CF_DIB) для `kind == Image`.
    pub image_dib: Option<Vec<u8>>,
    /// Имя процесса-источника (для окна истории).
    pub source_process: Option<String>,
    /// Unix-время копирования, сек.
    pub timestamp: f64,
    /// Закреплённые записи не вытесняются из истории и не удаляются при clear.
    pub pinned: bool,
}

impl HistoryEntry {
    fn next_id() -> u64 {
        NEXT_ENTRY_ID.fetch_add(1, Ordering::Relaxed)
    }

    /// Текстовая запись.
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            id: Self::next_id(),
            kind: ClipKind::Text,
            text: Some(text.into()),
            image_dib: None,
            source_process: None,
            timestamp: now_secs(),
            pinned: false,
        }
    }

    /// Запись-изображение (сырые байты CF_DIB).
    ///
    /// Подпись для UI — «изображение WxH» ([`dib_dimensions`]); само
    /// изображение хранится байтами, показ/масштабирование — задача UI-слоя.
    pub fn image(dib: impl Into<Vec<u8>>) -> Self {
        let dib = dib.into();
        let dims = dib_dimensions(&dib);
        let text = match dims {
            Some((w, h)) => format!("изображение {w}x{h}"),
            None => "изображение".to_string(),
        };
        Self {
            id: Self::next_id(),
            kind: ClipKind::Image,
            text: Some(text),
            image_dib: Some(dib),
            source_process: None,
            timestamp: now_secs(),
            pinned: false,
        }
    }

    /// Короткий предпросмотр для UI.
    pub fn preview(&self, max_len: usize) -> String {
        if self.kind == ClipKind::Text && self.text.is_some() {
            let t = self
                .text
                .as_deref()
                .map(|t| t.replace('\n', " "))
                .map(|t| t.trim().to_string())
                .unwrap_or_default();
            let count = t.chars().count();
            if count > max_len {
                let cut: String = t.chars().take(max_len.saturating_sub(1)).collect();
                return format!("{cut}…");
            }
            return t;
        }
        if self.kind == ClipKind::Image {
            return self.text.clone().unwrap_or_else(|| "изображение".into());
        }
        "[пусто]".to_string()
    }
}

/// История копирований: текст, поиск в UI, закрепление.
///
/// Закреплённые записи не вытесняются при переполнении и не удаляются при
/// [`clear`](ClipboardHistory::clear) — только явным
/// [`delete_entry`](ClipboardHistory::delete_entry)/
/// [`toggle_pin`](ClipboardHistory::toggle_pin).
pub struct ClipboardHistory {
    max_entries: usize,
    exclude_password_managers: bool,
    extra_excludes: Vec<String>,
    entries: Mutex<Vec<HistoryEntry>>,
    last_text: Mutex<Option<String>>,
    last_dib: Mutex<Option<Vec<u8>>>,
}

impl ClipboardHistory {
    /// История с лимитом по умолчанию (50 записей) и исключениями менеджеров
    /// паролей.
    pub fn new() -> Self {
        Self::with_max_entries(50)
    }

    /// История с заданным лимитом.
    pub fn with_max_entries(max_entries: usize) -> Self {
        Self {
            max_entries,
            exclude_password_managers: true,
            extra_excludes: Vec::new(),
            entries: Mutex::new(Vec::new()),
            last_text: Mutex::new(None),
            last_dib: Mutex::new(None),
        }
    }

    /// Учитывать исключения менеджеров паролей (по умолчанию — да).
    pub fn exclude_password_managers(mut self, value: bool) -> Self {
        self.exclude_password_managers = value;
        self
    }

    /// Дополнительные исключения (имена процессов менеджеров паролей).
    pub fn extra_excludes(mut self, list: Vec<String>) -> Self {
        self.extra_excludes = list;
        self
    }

    /// Явно добавить текст (без проверки foreground).
    pub fn add_text(&self, text: impl Into<String>) -> HistoryEntry {
        self.add_entry(HistoryEntry::text(text))
    }

    /// Добавить запись: наверх списка, дубль — наверх, лимит с защитой pinned.
    pub fn add_entry(&self, entry: HistoryEntry) -> HistoryEntry {
        let mut entries = self.entries.lock().expect("clipboard history lock");
        if entry.kind == ClipKind::Text {
            *self.last_text.lock().expect("last text lock") = entry.text.clone();
        }
        if entry.kind == ClipKind::Image {
            *self.last_dib.lock().expect("last dib lock") = entry.image_dib.clone();
        }
        // тот же текст уже в истории — поднять наверх, а не дублировать
        if let Some(pos) = entries.iter().position(|e| Self::same_content(e, &entry)) {
            entries.remove(pos);
        }
        entries.insert(0, entry.clone());
        Self::trim(&mut entries, self.max_entries);
        entry
    }

    fn same_content(a: &HistoryEntry, b: &HistoryEntry) -> bool {
        match (a.kind, b.kind) {
            (ClipKind::Text, ClipKind::Text) => a.text == b.text,
            (ClipKind::Image, ClipKind::Image) => a.image_dib == b.image_dib,
            _ => false,
        }
    }

    /// Урезать до лимита, вытесняя только незакреплённые (с конца).
    fn trim(entries: &mut Vec<HistoryEntry>, max_entries: usize) {
        let mut overflow = entries.len().saturating_sub(max_entries);
        if overflow == 0 {
            return;
        }
        for index in (0..entries.len()).rev() {
            if overflow == 0 {
                break;
            }
            if entries[index].pinned {
                continue;
            }
            entries.remove(index);
            overflow -= 1;
        }
    }

    /// Прочитать буфер (текст или изображение) и добавить в историю;
    /// `None` — нечего добавлять (пусто/дубль/менеджер паролей). Только
    /// Windows.
    #[cfg(windows)]
    pub fn record_current(&self) -> Option<HistoryEntry> {
        if self.exclude_password_managers && is_password_manager_foreground(&self.extra_excludes) {
            return None;
        }
        if is_image_available() {
            let dib = get_dib()?;
            if self.last_dib.lock().expect("last dib lock").as_deref() == Some(dib.as_slice()) {
                return None;
            }
            let mut entry = HistoryEntry::image(dib);
            entry.source_process = get_foreground_process_name();
            return Some(self.add_entry(entry));
        }
        let text = get_text()?;
        if text.is_empty() {
            // пустая подмена на время пробы выделения — не запись истории
            return None;
        }
        if self.last_text.lock().expect("last text lock").as_deref() == Some(text.as_str()) {
            return None;
        }
        let mut entry = HistoryEntry::text(text);
        entry.source_process = get_foreground_process_name();
        Some(self.add_entry(entry))
    }

    /// Удалить запись (в т.ч. закреплённую — явное действие).
    pub fn delete_entry(&self, id: u64) -> bool {
        let mut entries = self.entries.lock().expect("clipboard history lock");
        match entries.iter().position(|e| e.id == id) {
            Some(pos) => {
                entries.remove(pos);
                true
            }
            None => false,
        }
    }

    /// Переключить закрепление записи; возвращает новое состояние.
    pub fn toggle_pin(&self, id: u64) -> Option<bool> {
        let mut entries = self.entries.lock().expect("clipboard history lock");
        entries.iter_mut().find(|e| e.id == id).map(|e| {
            e.pinned = !e.pinned;
            e.pinned
        })
    }

    /// Фильтр по подстроке (регистронезависимо); пустой запрос — всё.
    ///
    /// Изображения ищутся по подписи «изображение WxH» и по подстроке
    /// «изображение» (как в P_Switcher).
    pub fn search(&self, query: &str) -> Vec<HistoryEntry> {
        self.entries()
            .into_iter()
            .filter(|e| self.matches(e, query))
            .collect()
    }

    fn matches(&self, entry: &HistoryEntry, query: &str) -> bool {
        if query.is_empty() {
            return true;
        }
        let lower = query.to_lowercase();
        if entry.kind == ClipKind::Image && "изображение".contains(&lower) {
            return true;
        }
        entry
            .text
            .as_deref()
            .is_some_and(|t| t.to_lowercase().contains(&lower))
    }

    /// Снимок записей (новые — сверху).
    pub fn entries(&self) -> Vec<HistoryEntry> {
        self.entries.lock().expect("clipboard history lock").clone()
    }

    /// Очистить историю, кроме закреплённых.
    pub fn clear(&self) {
        let mut entries = self.entries.lock().expect("clipboard history lock");
        entries.retain(|e| e.pinned);
        *self.last_text.lock().expect("last text lock") = None;
        *self.last_dib.lock().expect("last dib lock") = None;
    }

    /// Число записей.
    pub fn len(&self) -> usize {
        self.entries.lock().expect("clipboard history lock").len()
    }

    /// История пуста?
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Default for ClipboardHistory {
    fn default() -> Self {
        Self::new()
    }
}

// --- Windows: WinAPI ---/// Прочитать Unicode-текст из буфера или `None`, если текста нет.
///
/// Вся операция (open → read → close) повторяется до 5 раз: буфер обмена
/// может быть кратковременно занят другим процессом.
#[cfg(windows)]
pub fn get_text() -> Option<String> {
    if !is_text_available() {
        return None;
    }
    for _ in 0..5 {
        if let Some(text) = get_text_once() {
            return Some(text);
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    eprintln!("pswitcher: не удалось прочитать буфер обмена (get_text)");
    None
}

#[cfg(windows)]
fn is_text_available() -> bool {
    unsafe { crate::win::ffi::IsClipboardFormatAvailable(crate::win::ffi::CF_UNICODETEXT) != 0 }
}

#[cfg(windows)]
fn get_text_once() -> Option<String> {
    unsafe {
        if crate::win::ffi::OpenClipboard(std::ptr::null_mut()) == 0 {
            return None;
        }
        let result = read_clipboard_text();
        crate::win::ffi::CloseClipboard();
        result
    }
}

/// Прочитать `CF_UNICODETEXT` при открытом буфере (до терминирующего NUL).
#[cfg(windows)]
unsafe fn read_clipboard_text() -> Option<String> {
    let handle = unsafe { crate::win::ffi::GetClipboardData(crate::win::ffi::CF_UNICODETEXT) };
    if handle.is_null() {
        return None;
    }
    let ptr = unsafe { crate::win::ffi::GlobalLock(handle) } as *const u16;
    if ptr.is_null() {
        return None;
    }
    let mut len = 0usize;
    while unsafe { *ptr.add(len) } != 0 {
        len += 1;
    }
    let text = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(ptr, len) });
    unsafe { crate::win::ffi::GlobalUnlock(handle) };
    Some(text)
}

/// Записать Unicode-текст в буфер (очищает прежнее содержимое).
///
/// Вся операция (open → empty → set → close) повторяется до 5 раз: буфер
/// обмена может быть кратковременно занят другим процессом.
#[cfg(windows)]
pub fn set_text(text: &str) -> bool {
    // UTF-16 LE + NUL
    let data: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    for _ in 0..5 {
        if set_text_once(&data) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    eprintln!("pswitcher: не удалось записать буфер обмена (set_text)");
    false
}

#[cfg(windows)]
fn set_text_once(data: &[u16]) -> bool {
    unsafe {
        if crate::win::ffi::OpenClipboard(std::ptr::null_mut()) == 0 {
            return false;
        }
        let ok = write_clipboard_text(data);
        crate::win::ffi::CloseClipboard();
        ok
    }
}

/// Записать `CF_UNICODETEXT` при открытом буфере (с очисткой прежнего).
#[cfg(windows)]
unsafe fn write_clipboard_text(data: &[u16]) -> bool {
    use crate::win::ffi::EmptyClipboard;
    unsafe {
        if EmptyClipboard() == 0 {
            return false;
        }
        put_clipboard_text(data)
    }
}

/// Положить `CF_UNICODETEXT` в ОТКРЫТЫЙ буфер без EmptyClipboard.
#[cfg(windows)]
unsafe fn put_clipboard_text(data: &[u16]) -> bool {
    use crate::win::ffi::{
        CF_UNICODETEXT, GMEM_MOVEABLE, GlobalAlloc, GlobalFree, GlobalLock, GlobalUnlock,
        SetClipboardData,
    };
    unsafe {
        let hmem = GlobalAlloc(GMEM_MOVEABLE, std::mem::size_of_val(data));
        if hmem.is_null() {
            return false;
        }
        let ptr = GlobalLock(hmem) as *mut u16;
        if ptr.is_null() {
            GlobalFree(hmem);
            return false;
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
        GlobalUnlock(hmem);
        if SetClipboardData(CF_UNICODETEXT, hmem).is_null() {
            GlobalFree(hmem);
            return false;
        }
        // система владеет памятью после успешного SetClipboardData
        true
    }
}

/// Снимок текущего содержимого: текст + изображение.
///
/// `restorable=false`, когда в буфере есть форматы вне `RESTORABLE_FORMATS`
/// (например, скопированные файлы CF_HDROP): восстановление такой буфер
/// затёрло бы — restore обязан отказаться от записи, а проба выделения —
/// вообще не начинаться (#37).
pub fn snapshot() -> ClipboardSnapshot {
    #[cfg(windows)]
    {
        if foreign_content_present() {
            return ClipboardSnapshot {
                text: None,
                has_text: false,
                dib: None,
                has_dib: false,
                restorable: false,
            };
        }
        let t = get_text();
        let dib = get_dib();
        ClipboardSnapshot {
            has_text: t.is_some(),
            has_dib: dib.is_some(),
            text: t,
            dib,
            restorable: true,
        }
    }
    #[cfg(not(windows))]
    {
        ClipboardSnapshot {
            text: None,
            has_text: false,
            dib: None,
            has_dib: false,
            restorable: false,
        }
    }
}

/// Есть ли в открытом буфере форматы, которые снимок не сохраняет?
///
/// Только Windows; вне Windows и при ошибке — «есть» (безопасная сторона:
/// проба выделения отступает, ничего не ломая).
#[cfg(windows)]
fn foreign_content_present() -> bool {
    unsafe {
        if crate::win::ffi::OpenClipboard(std::ptr::null_mut()) == 0 {
            return true; // буфер занят: считаем содержимое чужим
        }
        let mut restorable_only = true;
        let mut fmt = crate::win::ffi::EnumClipboardFormats(0);
        while fmt != 0 {
            if !RESTORABLE_FORMATS.contains(&fmt) {
                restorable_only = false;
                break;
            }
            fmt = crate::win::ffi::EnumClipboardFormats(fmt);
        }
        crate::win::ffi::CloseClipboard();
        !restorable_only
    }
}

/// Восстановить снимок (текст и/или изображение).
///
/// `false` — восстанавливать нечего, буфер недоступен или снимок
/// нересторабельный: запись перезаписала бы чужие форматы (файлы CF_HDROP
/// и прочие), которых в снимке нет (#37).
pub fn restore(snap: &ClipboardSnapshot) -> bool {
    if !snap.restorable {
        return false;
    }
    if !snap.has_text && !snap.has_dib {
        return false;
    }
    #[cfg(windows)]
    {
        restore_all(snap)
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Запись снимка в буфер: изображение + текст ОДНИМ открытием буфера
/// (порядок важен: каждый put не очищает буфер, EmptyClipboard — один раз).
#[cfg(windows)]
fn restore_all(snap: &ClipboardSnapshot) -> bool {
    unsafe {
        for _ in 0..5 {
            if crate::win::ffi::OpenClipboard(std::ptr::null_mut()) != 0 {
                let ok = if crate::win::ffi::EmptyClipboard() == 0 {
                    false
                } else {
                    let dib_ok = snap
                        .dib
                        .as_deref()
                        .map(|dib| put_clipboard_dib(dib))
                        .unwrap_or(true);
                    let text_data: Vec<u16> = snap
                        .text
                        .as_deref()
                        .map(|t| t.encode_utf16().chain(std::iter::once(0)).collect())
                        .unwrap_or_default();
                    let text_ok = if snap.has_text {
                        put_clipboard_text(&text_data)
                    } else {
                        true
                    };
                    dib_ok && text_ok
                };
                crate::win::ffi::CloseClipboard();
                if ok {
                    return true;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        eprintln!("pswitcher: не удалось восстановить буфер обмена (restore)");
        false
    }
}

/// Подменить буфер на `text`, по выходу из области видимости восстановить
/// прежнее содержимое (аналог context-менеджера `temporary_text`).
///
/// Буфер с невосстановимым содержимым (скопированные файлы и прочие чужие
/// форматы) НЕ подменяется: подмена опустошала бы его EmptyClipboard-ом, а
/// восстановление вернуло бы только текст — чужое содержимое терялось
/// безвозвратно (#37). Возврат `None` — подмена не выполнена или не удалась.
///
/// `None` — не удалось записать текст. Только Windows.
#[cfg(windows)]
pub fn temporary_text(text: &str) -> Option<TemporaryText> {
    let snap = snapshot();
    if !snap.restorable {
        eprintln!("pswitcher: буфер с чужими форматами не подменяется (файлы и т.п.)");
        return None;
    }
    if !set_text(text) {
        return None;
    }
    Some(TemporaryText { snapshot: snap })
}

/// RAII-восстановление буфера обмена (создаётся через [`temporary_text`]).
#[must_use = "восстановление сработает в Drop — сохраните значение"]
pub struct TemporaryText {
    snapshot: ClipboardSnapshot,
}

impl Drop for TemporaryText {
    fn drop(&mut self) {
        restore(&self.snapshot);
    }
}

/// Имя exe foreground-процесса (lowercase) или `None`. Только Windows.
#[cfg(windows)]
pub fn get_foreground_process_name() -> Option<String> {
    use crate::win::ffi::{
        CloseHandle, GetForegroundWindow, GetWindowThreadProcessId, OpenProcess,
        PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 {
            return None;
        }
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut buf = [0u16; 260];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut size);
        CloseHandle(handle);
        if ok == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..size as usize]);
        let name = path
            .rsplit('\\')
            .next()
            .unwrap_or(path.as_str())
            .to_lowercase();
        Some(name)
    }
}

/// `true`, если foreground — известный менеджер паролей.
///
/// `extra_excludes` дополняют список [`DEFAULT_PASSWORD_MANAGERS`]; для
/// каждого имени проверяются оба варианта — с `.exe` и без.
#[cfg(windows)]
pub fn is_password_manager_foreground(extra_excludes: &[String]) -> bool {
    use std::collections::HashSet;
    let Some(name) = get_foreground_process_name() else {
        return false;
    };
    let stem = name.strip_suffix(".exe").unwrap_or(name.as_str());
    let mut excludes: HashSet<String> = DEFAULT_PASSWORD_MANAGERS
        .iter()
        .map(|s| s.to_string())
        .collect();
    for e in extra_excludes {
        let e = e.to_lowercase();
        if let Some(base) = e.strip_suffix(".exe") {
            excludes.insert(e.clone());
            excludes.insert(base.to_string());
        } else {
            excludes.insert(e.clone());
            excludes.insert(format!("{e}.exe"));
        }
    }
    excludes.contains(&name) || excludes.contains(stem)
}

// --- изображения (CF_DIB) ---

/// (ширина, высота) из BITMAPINFOHEADER; `None` — байты не похожи на DIB.
///
/// Заголовок DIB: biWidth (смещение 4, i32), biHeight (8, i32; в TopDown
/// отрицателен — берём модуль). Платформонезависимо, для UI-подписей.
pub fn dib_dimensions(dib: &[u8]) -> Option<(u32, u32)> {
    const HEADER: usize = 40; // BITMAPINFOHEADER
    if dib.len() < HEADER {
        return None;
    }
    let read_i32 = |off: usize| -> Option<i32> {
        Some(i32::from_le_bytes(dib[off..off + 4].try_into().ok()?))
    };
    let width = read_i32(4)?;
    let height = read_i32(8)?.abs();
    if width <= 0 || height == 0 {
        return None;
    }
    Some((width as u32, height as u32))
}

/// Обернуть DIB в BITMAPFILEHEADER (14 байт) — получается корректный BMP.
///
/// UI-библиотеки читают файлы BMP, но не сырой DIB из буфера обмена; смещение
/// данных = размер заголовка + палитры. Чистая функция над байтами.
pub fn dib_to_bmp_bytes(dib: &[u8]) -> Option<Vec<u8>> {
    const FILE_HEADER: usize = 14;
    if dib.len() < 40 {
        return None;
    }
    let dib_size = u32::try_from(dib.len()).ok()?;
    // смещение пикселей: 14 + 40 + палитра (biClrUsed * 4; BI_RGB ≤ 8 bpp)
    let bpp = u16::from_le_bytes([dib[14], dib[15]]);
    let clr_used = u32::from_le_bytes(dib[32..36].try_into().ok()?);
    let palette = clr_used as usize * 4;
    if bpp > 8 && clr_used == 0 {
        // true-color: палитры нет
    }
    let offset = (FILE_HEADER + 40 + palette) as u32;
    let mut bmp = Vec::with_capacity(FILE_HEADER + dib.len());
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&(dib_size + FILE_HEADER as u32).to_le_bytes()); // bfSize
    bmp.extend_from_slice(&0u32.to_le_bytes()); // bfReserved1+2
    bmp.extend_from_slice(&offset.to_le_bytes()); // bfOffBits
    bmp.extend_from_slice(dib);
    Some(bmp)
}

/// Есть ли в буфере обмена изображение (CF_DIB)? Только Windows.
#[cfg(windows)]
pub fn is_image_available() -> bool {
    unsafe { crate::win::ffi::IsClipboardFormatAvailable(crate::win::ffi::CF_DIB) != 0 }
}

/// Прочитать изображение из буфера (CF_DIB, сырые байты) или `None`.
///
/// Операция (open → read → close) повторяется до 5 раз: буфер может быть
/// кратковременно занят другим процессом. Только Windows.
#[cfg(windows)]
pub fn get_dib() -> Option<Vec<u8>> {
    if !is_image_available() {
        return None;
    }
    for _ in 0..5 {
        if let Some(bytes) = get_dib_once() {
            return Some(bytes);
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    eprintln!("pswitcher: не удалось прочитать изображение из буфера (get_dib)");
    None
}

/// Прочитать `CF_DIB` при открытом буфере (до конца блока).
#[cfg(windows)]
fn get_dib_once() -> Option<Vec<u8>> {
    unsafe {
        if crate::win::ffi::OpenClipboard(std::ptr::null_mut()) == 0 {
            return None;
        }
        let result = read_clipboard_dib();
        crate::win::ffi::CloseClipboard();
        result
    }
}

/// Байты `CF_DIB` при открытом буфере (размер — через GlobalSize).
#[cfg(windows)]
unsafe fn read_clipboard_dib() -> Option<Vec<u8>> {
    use crate::win::ffi::{GetClipboardData, GlobalLock, GlobalSize, GlobalUnlock};
    unsafe {
        let handle = GetClipboardData(crate::win::ffi::CF_DIB);
        if handle.is_null() {
            return None;
        }
        let size = GlobalSize(handle);
        if size == 0 {
            return None;
        }
        let ptr = GlobalLock(handle) as *const u8;
        if ptr.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(ptr, size).to_vec();
        GlobalUnlock(handle);
        Some(bytes)
    }
}

/// Записать изображение (CF_DIB) в буфер. Только Windows.
///
/// Вызывающий передаёт сырые байты DIB (например, из записи истории).
#[cfg(windows)]
pub fn set_image(dib: &[u8]) -> bool {
    for _ in 0..5 {
        if set_image_once(dib) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    eprintln!("pswitcher: не удалось записать изображение в буфер (set_image)");
    false
}

#[cfg(windows)]
fn set_image_once(dib: &[u8]) -> bool {
    unsafe {
        if crate::win::ffi::OpenClipboard(std::ptr::null_mut()) == 0 {
            return false;
        }
        let ok = write_clipboard_dib(dib);
        crate::win::ffi::CloseClipboard();
        ok
    }
}

/// Записать `CF_DIB` при открытом буфере (с очисткой прежнего).
#[cfg(windows)]
unsafe fn write_clipboard_dib(dib: &[u8]) -> bool {
    use crate::win::ffi::EmptyClipboard;
    unsafe {
        if EmptyClipboard() == 0 {
            return false;
        }
        put_clipboard_dib(dib)
    }
}

/// Положить `CF_DIB` в ОТКРЫТЫЙ буфер без EmptyClipboard.
#[cfg(windows)]
unsafe fn put_clipboard_dib(dib: &[u8]) -> bool {
    use crate::win::ffi::{
        GMEM_MOVEABLE, GlobalAlloc, GlobalFree, GlobalLock, GlobalUnlock, SetClipboardData,
    };
    unsafe {
        let hmem = GlobalAlloc(GMEM_MOVEABLE, dib.len());
        if hmem.is_null() {
            return false;
        }
        let ptr = GlobalLock(hmem) as *mut u8;
        if ptr.is_null() {
            GlobalFree(hmem);
            return false;
        }
        std::ptr::copy_nonoverlapping(dib.as_ptr(), ptr, dib.len());
        GlobalUnlock(hmem);
        if SetClipboardData(crate::win::ffi::CF_DIB, hmem).is_null() {
            GlobalFree(hmem);
            return false;
        }
        true
    }
}
