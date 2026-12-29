//! Normal-user HKCU\...\Run auto-start (NO UAC, NO admin required)
//! + automatic migration/cleanup of legacy XPopupLogger_Rust / XPopupLogger_Win7 versions
//! + network-folder local fallback + single-instance guard.
use std::env;
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::{null, null_mut};
use std::thread;
use std::time::Duration;

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, HANDLE,
};
use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
    RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE,
    REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, IsWindow, MessageBoxW, PostMessageW, IDYES, MB_ICONINFORMATION, MB_YESNO,
    SW_HIDE, WM_COMMAND,
};

pub const RUN_VALUE_NAME: &str = "XPopupLogger_NoUAC";
pub const LEGACY_TASK_NAME: &str = "XPopupLogger_AutoStart";
pub const LEGACY_WND_CLASS: &str = "XPopupLoggerMainClass";
const LEGACY_TRAY_EXIT_ID: usize = 204;

const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const DRIVE_REMOTE: u32 = 4;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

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

/// Check if the legacy Windows Task Scheduler entry (`XPopupLogger_AutoStart`) exists.
pub fn legacy_task_exists(task_name: &str) -> bool {
    Command::new("schtasks.exe")
        .args(["/Query", "/TN", task_name])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Try deleting the legacy scheduled task directly (works silently if current user has rights).
fn try_delete_legacy_task_direct(task_name: &str) -> bool {
    let _ = Command::new("schtasks.exe")
        .args(["/Delete", "/TN", task_name, "/F"])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    !legacy_task_exists(task_name)
}

/// Check if legacy `XPopupLogger_Rust.exe` / `XPopupLogger_Win7.exe` window is alive.
fn find_legacy_window() -> windows_sys::Win32::Foundation::HWND {
    let cls = to_wide(LEGACY_WND_CLASS);
    unsafe { FindWindowW(cls.as_ptr(), null()) }
}

/// Try stopping legacy GUI instance politely via its own ID_TRAY_EXIT (204) message.
/// Returns true if no legacy window remains.
fn try_close_legacy_window_polite() -> bool {
    let hwnd = find_legacy_window();
    if hwnd.is_null() {
        return true;
    }
    unsafe {
        PostMessageW(hwnd, WM_COMMAND, LEGACY_TRAY_EXIT_ID, 0);
    }
    for _ in 0..10 {
        thread::sleep(Duration::from_millis(80));
        if unsafe { IsWindow(hwnd) == 0 } {
            return true;
        }
    }
    // Fallback: try non-elevated taskkill (works if same privilege level)
    for img in ["XPopupLogger_Rust.exe", "XPopupLogger_Win7.exe"] {
        let _ = Command::new("taskkill.exe")
            .args(["/F", "/IM", img])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
    }
    thread::sleep(Duration::from_millis(200));
    find_legacy_window().is_null()
}

/// Clean any legacy startup shortcuts or HKCU Run values for XPopupLogger_Rust / Win7.
fn clean_legacy_user_startup_entries() {
    for legacy_val in ["XPopupLogger_Rust", "XPopupLogger_Win7", "XPopupLogger"] {
        let _ = disable_autostart(legacy_val);
    }
    if let Ok(appdata) = env::var("APPDATA") {
        let startup = PathBuf::from(appdata)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("Startup");
        if let Ok(entries) = fs::read_dir(&startup) {
            for ent in entries.flatten() {
                let name = ent.file_name().to_string_lossy().to_lowercase();
                if name.starts_with("xpopuplogger_rust")
                    || name.starts_with("xpopuplogger_win7")
                    || name == "xpopuplogger.lnk"
                    || name == "xpopuplogger.exe"
                {
                    let _ = fs::remove_file(ent.path());
                }
            }
        }
    }
}

/// Detect and replace legacy `XPopupLogger_Rust.exe` / `XPopupLogger_Win7.exe`:
/// 1. Cleans user-level Startup shortcuts / legacy HKCU Run keys silently.
/// 2. If legacy process is running or `XPopupLogger_AutoStart` task exists:
///    - Attempts silent cleanup first (no UAC if not elevated).
///    - Only if elevated privileges are required to remove an admin-registered legacy task/process,
///      prompts the user once (unless `interactive == false`) and runs a one-shot cleanup command.
/// Returns `true` if any legacy installation was found and cleaned up.
pub fn migrate_legacy_versions(interactive: bool) -> bool {
    clean_legacy_user_startup_entries();

    let had_win = !find_legacy_window().is_null();
    let had_task = legacy_task_exists(LEGACY_TASK_NAME);
    if !had_win && !had_task {
        return false;
    }

    let win_closed = if had_win {
        try_close_legacy_window_polite()
    } else {
        true
    };
    let task_deleted = if had_task {
        try_delete_legacy_task_direct(LEGACY_TASK_NAME)
    } else {
        true
    };

    if win_closed && task_deleted {
        return true;
    }

    // Legacy task or process is running at High integrity (admin) — ask once to elevate cleanup
    if interactive {
        let msg = to_wide(
            "기존 패킷 버전(XPopupLogger_Rust / Win7)의 자동 실행 또는 실행 중인 프로세스가 남아 있습니다.\n\n\
             [예]를 누르면 구버전을 종료하고 기존 시작프로그램 등록을 제거한 뒤\n\
             새 무권한 버전으로 교체합니다. (관리자 확인 1회 필요)",
        );
        let cap = to_wide("구버전 자동 교체 안내");
        let ans = unsafe {
            MessageBoxW(null_mut(), msg.as_ptr(), cap.as_ptr(), MB_YESNO | MB_ICONINFORMATION)
        };
        if ans == IDYES {
            let cmd_args = format!(
                "/c schtasks /Delete /TN \"{}\" /F & taskkill /F /IM XPopupLogger_Rust.exe & taskkill /F /IM XPopupLogger_Win7.exe",
                LEGACY_TASK_NAME
            );
            let w_verb = to_wide("runas");
            let w_cmd = to_wide("cmd.exe");
            let w_args = to_wide(&cmd_args);
            unsafe {
                ShellExecuteW(
                    null_mut(),
                    w_verb.as_ptr(),
                    w_cmd.as_ptr(),
                    w_args.as_ptr(),
                    null(),
                    SW_HIDE,
                );
            }
            // Wait briefly for elevated cleanup to complete
            for _ in 0..20 {
                thread::sleep(Duration::from_millis(150));
                if find_legacy_window().is_null() && !legacy_task_exists(LEGACY_TASK_NAME) {
                    return true;
                }
            }
        }
    }

    !legacy_task_exists(LEGACY_TASK_NAME) && find_legacy_window().is_null()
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
