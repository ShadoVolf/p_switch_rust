//! DPAPI-шифрование секретов (ключей API) с привязкой к учётной записи
//! Windows.
//!
//! CryptProtectData / CryptUnprotectData через прямые объявления WinAPI:
//! данные шифруются на уровне пользователя; без его учётных записей blob не
//! расшифровывается. Используется для ключей AI-подключений — открытый текст
//! не хранится. Только Windows; на других платформах протектор возвращает
//! ошибку (runtime корректно деградирует: запросы без ключа Authorization).

/// Протектор ключей на DPAPI (см.
/// [`KeyProtector`](crate::core::ai::KeyProtector)).
pub struct DpapiKeyProtector;

/// DATA_BLOB для обмена байтами с DPAPI.
#[cfg(windows)]
#[repr(C)]
struct DataBlob {
    cb_data: u32,
    pb_data: *mut u8,
}

#[cfg(windows)]
#[link(name = "crypt32")]
unsafe extern "system" {
    fn CryptProtectData(
        data_in: *const DataBlob,
        description: *const u16,
        entropy: *const DataBlob,
        reserved: *const std::ffi::c_void,
        prompt_struct: *const std::ffi::c_void,
        flags: u32,
        data_out: *mut DataBlob,
    ) -> i32;
    fn CryptUnprotectData(
        data_in: *const DataBlob,
        description: *mut *mut u16,
        entropy: *const DataBlob,
        reserved: *const std::ffi::c_void,
        prompt_struct: *const std::ffi::c_void,
        flags: u32,
        data_out: *mut DataBlob,
    ) -> i32;
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn LocalFree(handle: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
}

#[cfg(windows)]
const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x01;

/// Собрать blob из байтов (указатель живёт на время вызова).
#[cfg(windows)]
fn blob_from(data: &[u8]) -> DataBlob {
    DataBlob {
        cb_data: data.len() as u32,
        pb_data: data.as_ptr() as *mut u8,
    }
}

/// Забрать байты из выходного blob и освободить память (LocalFree).
#[cfg(windows)]
unsafe fn take_blob(blob: &DataBlob) -> Vec<u8> {
    // safety: pb_data/cb_data — валидный буфер, выделенный DPAPI
    unsafe {
        let bytes = std::slice::from_raw_parts(blob.pb_data, blob.cb_data as usize).to_vec();
        LocalFree(blob.pb_data as *mut std::ffi::c_void);
        bytes
    }
}

/// Зашифровать байты через DPAPI (текущий пользователь).
#[cfg(windows)]
pub fn protect(data: &[u8]) -> Result<Vec<u8>, String> {
    let description: Vec<u16> = "P_Switcher"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let input = blob_from(data);
        let mut output = DataBlob {
            cb_data: 0,
            pb_data: std::ptr::null_mut(),
        };
        let ok = CryptProtectData(
            &input,
            description.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        );
        if ok == 0 {
            return Err(format!(
                "CryptProtectData: GetLastError={}",
                crate::win::ffi::GetLastError()
            ));
        }
        Ok(take_blob(&output))
    }
}

/// Расшифровать DPAPI-blob (текущий пользователь).
#[cfg(windows)]
pub fn unprotect(data: &[u8]) -> Result<Vec<u8>, String> {
    unsafe {
        let input = blob_from(data);
        let mut output = DataBlob {
            cb_data: 0,
            pb_data: std::ptr::null_mut(),
        };
        let ok = CryptUnprotectData(
            &input,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        );
        if ok == 0 {
            return Err(format!(
                "CryptUnprotectData: GetLastError={}",
                crate::win::ffi::GetLastError()
            ));
        }
        Ok(take_blob(&output))
    }
}

#[cfg(windows)]
impl crate::core::ai::KeyProtector for DpapiKeyProtector {
    fn protect(&self, data: &[u8]) -> Result<Vec<u8>, String> {
        protect(data)
    }
    fn unprotect(&self, data: &[u8]) -> Result<Vec<u8>, String> {
        unprotect(data)
    }
}

#[cfg(not(windows))]
impl crate::core::ai::KeyProtector for DpapiKeyProtector {
    fn protect(&self, _data: &[u8]) -> Result<Vec<u8>, String> {
        Err("DPAPI доступен только на Windows".into())
    }
    fn unprotect(&self, _data: &[u8]) -> Result<Vec<u8>, String> {
        Err("DPAPI доступен только на Windows".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protector_reports_error_off_windows() {
        // На не-Windows протектор обязан вернуть ошибку, а не паниковать:
        // AI-запрос тогда идёт без заголовка Authorization.
        #[cfg(not(windows))]
        {
            use crate::core::ai::KeyProtector;
            let p = DpapiKeyProtector;
            assert!(p.protect(b"x").is_err());
            assert!(p.unprotect(b"x").is_err());
        }
    }

    // Живой DPAPI-раундтрип проверяется интеграцией на Windows
    // (windows-latest CI имеет рабочего пользователя).
    #[cfg(windows)]
    #[test]
    fn dpapi_roundtrip() {
        let secret = b"sk-test-123";
        let blob = protect(secret).expect("CryptProtectData");
        assert_ne!(blob, secret.to_vec());
        let back = unprotect(&blob).expect("CryptUnprotectData");
        assert_eq!(back, secret.to_vec());
    }
}
