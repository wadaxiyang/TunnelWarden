//! Launch-at-login integration. On Windows, manages HKCU\...\Run\TunnelWarden
//! with `--autostart`, matching v1 behavior.

#[cfg(windows)]
mod imp {
    use windows_sys::{
        Win32::{
            Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
            System::Registry::{
                HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ, RegCloseKey,
                RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
            },
        },
        core::w,
    };

    const SUBKEY: *const u16 = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    const VALUE_NAME: *const u16 = w!("TunnelWarden");

    struct RegKey(HKEY);
    impl Drop for RegKey {
        fn drop(&mut self) {
            unsafe {
                RegCloseKey(self.0);
            }
        }
    }

    fn open_run_key(access: u32) -> Result<RegKey, String> {
        let mut hkey: HKEY = std::ptr::null_mut();
        let status = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, SUBKEY, 0, access, &mut hkey) };
        if status != ERROR_SUCCESS {
            return Err(format!(
                "Cannot open Windows Run registry key (code {status})"
            ));
        }
        Ok(RegKey(hkey))
    }

    pub fn is_enabled() -> Result<bool, String> {
        let key = open_run_key(KEY_QUERY_VALUE)?;
        let mut kind = 0u32;
        let mut size = 0u32;
        let status = unsafe {
            RegQueryValueExW(
                key.0,
                VALUE_NAME,
                std::ptr::null(),
                &mut kind,
                std::ptr::null_mut(),
                &mut size,
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(false);
        }
        if status != ERROR_SUCCESS {
            return Err(format!(
                "Cannot read Windows Run registry value (code {status})"
            ));
        }
        Ok(size > 2)
    }

    pub fn set_enabled(enable: bool) -> Result<(), String> {
        let key = open_run_key(KEY_SET_VALUE)?;
        if enable {
            let exe = std::env::current_exe()
                .map_err(|e| format!("Cannot resolve executable path: {e}"))?;
            let command = format!("\"{}\" --autostart", exe.display());
            let wide: Vec<u16> = command.encode_utf16().chain(Some(0)).collect();
            let status = unsafe {
                RegSetValueExW(
                    key.0,
                    VALUE_NAME,
                    0,
                    REG_SZ,
                    wide.as_ptr().cast(),
                    (wide.len() * std::mem::size_of::<u16>()) as u32,
                )
            };
            if status != ERROR_SUCCESS {
                return Err(format!(
                    "Cannot save Windows Run registry value (code {status})"
                ));
            }
        } else {
            let status = unsafe { RegDeleteValueW(key.0, VALUE_NAME) };
            if status != ERROR_SUCCESS && status != ERROR_FILE_NOT_FOUND {
                return Err(format!(
                    "Cannot remove Windows Run registry value (code {status})"
                ));
            }
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn is_enabled() -> Result<bool, String> {
        Ok(false)
    }
    pub fn set_enabled(enable: bool) -> Result<(), String> {
        if enable {
            Err("Launch at login is supported on Windows only".into())
        } else {
            Ok(())
        }
    }
}

pub fn is_enabled() -> Result<bool, String> {
    imp::is_enabled()
}

pub fn set_enabled(enable: bool) -> Result<(), String> {
    imp::set_enabled(enable)
}
