use std::env;
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
use windows_sys::Win32::System::Threading::CreateMutexW;

pub const TASK_NAME: &str = "XPopupLogger_AutoStart";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const DRIVE_REMOTE: u32 = 4;

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Detect whether a path resides on a network share (UNC `\\...` or mapped remote drive).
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

/// Local fallback folder under `%LOCALAPPDATA%\XPopupLogger` for safe DB/EXE storage
/// when launched from a shared network folder.
pub fn local_appdata_dir() -> PathBuf {
    if let Ok(base) = env::var("LOCALAPPDATA") {
        PathBuf::from(base).join("XPopupLogger")
    } else {
        PathBuf::from(r"C:\Users\Public\XPopupLogger")
    }
}

/// Compute default DB path:
/// - Local drive -> portable `<exe_dir>\data\xpopup_history.db`
/// - Network share -> local `%LOCALAPPDATA%\XPopupLogger\data\xpopup_history.db`
pub fn compute_default_db_path(exe_path: &Path) -> PathBuf {
    if is_network_path(exe_path) {
        local_appdata_dir().join("data").join("xpopup_history.db")
    } else {
        exe_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join("data")
            .join("xpopup_history.db")
    }
}

/// Determine the executable path to register for auto-start.
/// If currently launched from a network share, copies the standalone EXE locally first
/// so boot auto-start works reliably even before SMB shares reconnect.
fn resolve_autostart_exe_path() -> Result<PathBuf, String> {
    let cur_exe = env::current_exe().map_err(|e| format!("실행 파일 경로 확인 실패: {e}"))?;
    if !is_network_path(&cur_exe) {
        return Ok(cur_exe);
    }
    let dir = local_appdata_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("로컬 폴더 생성 실패: {e}"))?;
    let fname = cur_exe
        .file_name()
        .unwrap_or_else(|| std::ffi::OsStr::new("XPopupLogger_Rust.exe"));
    let dst = dir.join(fname);
    if cur_exe != dst {
        fs::copy(&cur_exe, &dst).map_err(|e| format!("로컬 복사 실패: {e}"))?;
    }
    Ok(dst)
}

/// Check whether our Windows Scheduled Task is currently registered.
pub fn is_autostart_enabled(task_name: &str) -> bool {
    Command::new("schtasks.exe")
        .args(["/Query", "/TN", task_name])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Register auto-start at user logon with highest privileges (no UAC prompt on reboot).
pub fn enable_autostart(task_name: &str) -> Result<PathBuf, String> {
    let target_exe = resolve_autostart_exe_path()?;
    let cmd_str = format!("\"{}\" --tray --no-elevate", target_exe.to_string_lossy());
    let out = Command::new("schtasks.exe")
        .args([
            "/Create",
            "/TN",
            task_name,
            "/TR",
            &cmd_str,
            "/SC",
            "ONLOGON",
            "/RL",
            "HIGHEST",
            "/F",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("schtasks 실행 실패: {e}"))?;

    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        return Err(format!(
            "자동 실행 등록 실패 (관리자 권한 필요): {} {}",
            stdout.trim(),
            stderr.trim()
        ));
    }
    Ok(target_exe)
}

/// Remove the scheduled task cleanly.
pub fn disable_autostart(task_name: &str) -> Result<(), String> {
    let out = Command::new("schtasks.exe")
        .args(["/Delete", "/TN", task_name, "/F"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("schtasks 실행 실패: {e}"))?;

    if !out.status.success() && is_autostart_enabled(task_name) {
        return Err("자동 실행 해제 실패".to_string());
    }
    Ok(())
}

/// Single-instance named mutex guard.
pub struct SingleInstanceGuard {
    handle: HANDLE,
}

impl SingleInstanceGuard {
    /// Returns `Some(guard)` if this is the first GUI instance, or `None` if another is running.
    pub fn try_acquire(name: &str) -> Option<Self> {
        let w = to_wide(name);
        unsafe {
            let h = CreateMutexW(std::ptr::null(), 0, w.as_ptr());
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
            self.handle = std::ptr::null_mut();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_network_path_detection_and_db_fallback() {
        let unc = Path::new(r"\\192.168.0.10\share\XPopupLogger_Rust.exe");
        assert!(is_network_path(unc));
        let unc_db = compute_default_db_path(unc);
        assert!(unc_db.to_string_lossy().contains("XPopupLogger"));
        assert!(!unc_db.to_string_lossy().starts_with(r"\\"));

        let local = Path::new(r"C:\XPopupLogger\XPopupLogger_Rust.exe");
        assert!(!is_network_path(local));
        let local_db = compute_default_db_path(local);
        assert_eq!(local_db, PathBuf::from(r"C:\XPopupLogger\data\xpopup_history.db"));
    }
}
