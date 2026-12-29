//! Normal-user HKCU\...\Run auto-start (NO UAC, NO schtasks.exe, NO admin required)
//! + network-folder local fallback + single-instance guard.
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, HANDLE,
};
use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
    RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE,
    REG_SZ,
};
use windows_sys::Win32::System::Threading::CreateMutexW;

pub const RUN_VALUE_NAME: &str = "XPopupLogger_NoUAC";
const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const DRIVE_REMOTE: u32 = 4;

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn is_network_path(path: &Path) -> bool {
    let s = path.to_string_lossy();
    if s.starts_with(r"\\") {
        return true;
    }
    let bytes = s.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let root = format!("{}:\\", bytes[0] as char);
        let w = to_wide(&root);
        let dtype = unsafe { GetDriveTypeW(w.as_ptr()) };
        return dtype == DRIVE_REMOTE;
    }
    false
}

pub fn local_appdata_dir() -> PathBuf {
    if let Ok(base) = env::var("LOCALAPPDATA") {
        PathBuf::from(base).join("XPopupLogger")
    } else {
        PathBuf::from(r"C:\Users\Public\XPopupLogger")
    }
}

pub fn compute_default_db_path(exe_path: &Path) -> PathBuf {
    if is_network_path(exe_path) {
        local_appdata_dir().join("data").join("xpopup_history.tsv")
    } else {
        exe_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join("data")
            .join("xpopup_history.tsv")
    }
}

fn resolve_autostart_exe_path() -> Result<PathBuf, String> {
    let cur_exe = env::current_exe().map_err(|e| format!("실행 파일 경로 확인 실패: {e}"))?;
    if !is_network_path(&cur_exe) {
        return Ok(cur_exe);
    }
    let dir = local_appdata_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("로컬 폴더 생성 실패: {e}"))?;
    let fname = cur_exe
        .file_name()
        .unwrap_or_else(|| std::ffi::OsStr::new("XPopupLogger_NoUAC.exe"));
    let dst = dir.join(fname);
    if cur_exe != dst {
        fs::copy(&cur_exe, &dst).map_err(|e| format!("로컬 복사 실패: {e}"))?;
    }
    Ok(dst)
}

pub fn is_autostart_enabled(value_name: &str) -> bool {
    let subkey = to_wide(RUN_SUBKEY);
    let val = to_wide(value_name);
    unsafe {
        let mut hkey: HKEY = null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_QUERY_VALUE, &mut hkey)
            != ERROR_SUCCESS
        {
            return false;
        }
        let rc = RegQueryValueExW(
            hkey,
            val.as_ptr(),
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
        );
        RegCloseKey(hkey);
        rc == ERROR_SUCCESS
    }
}

pub fn enable_autostart(value_name: &str) -> Result<PathBuf, String> {
    let target_exe = resolve_autostart_exe_path()?;
    let cmd_str = format!("\"{}\" --tray", target_exe.to_string_lossy());
    let subkey = to_wide(RUN_SUBKEY);
    let val_name = to_wide(value_name);
    let val_data = to_wide(&cmd_str);

    unsafe {
        let mut hkey: HKEY = null_mut();
        let rc = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            null(),
            &mut hkey,
            null_mut(),
        );
        if rc != ERROR_SUCCESS {
            return Err(format!("레지스트리 열기 실패 (code={rc})"));
        }
        let byte_len = (val_data.len() * 2) as u32;
        let rc2 = RegSetValueExW(
            hkey,
            val_name.as_ptr(),
            0,
            REG_SZ,
            val_data.as_ptr() as *const u8,
            byte_len,
        );
        RegCloseKey(hkey);
        if rc2 != ERROR_SUCCESS {
            return Err(format!("자동 실행 등록 실패 (code={rc2})"));
        }
    }
    Ok(target_exe)
}

pub fn disable_autostart(value_name: &str) -> Result<(), String> {
    let subkey = to_wide(RUN_SUBKEY);
    let val_name = to_wide(value_name);
    unsafe {
        let mut hkey: HKEY = null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_SET_VALUE, &mut hkey)
            != ERROR_SUCCESS
        {
            return Ok(());
        }
        let _ = RegDeleteValueW(hkey, val_name.as_ptr());
        RegCloseKey(hkey);
    }
    Ok(())
}

pub struct SingleInstanceGuard {
    handle: HANDLE,
}

impl SingleInstanceGuard {
    pub fn try_acquire(name: &str) -> Option<Self> {
        let w = to_wide(name);
        unsafe {
            let h = CreateMutexW(null(), 0, w.as_ptr());
            if h.is_null() {
                return None;
            }
            if GetLastError() == ERROR_ALREADY_EXISTS {
                CloseHandle(h);
                return None;
            }
            Some(Self { handle: h })
        }
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                CloseHandle(self.handle);
            }
            self.handle = null_mut();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_hkcu_autostart_roundtrip_and_network_fallback() {
        let unc = Path::new(r"\\192.168.0.10\share\XPopupLogger_NoUAC.exe");
        assert!(is_network_path(unc));
        assert!(!compute_default_db_path(unc).to_string_lossy().starts_with(r"\\"));

        let test_key = "XPopupLogger_NoUAC_UnitTest";
        let _ = disable_autostart(test_key);
        assert!(!is_autostart_enabled(test_key));
        enable_autostart(test_key).expect("enable HKCU run");
        assert!(is_autostart_enabled(test_key));
        disable_autostart(test_key).expect("disable HKCU run");
        assert!(!is_autostart_enabled(test_key));
    }
}
