#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod autostart;
mod gui;
mod icon;
mod monitor;
mod storage;

use std::env;
use std::path::PathBuf;
use std::ptr::null;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW};

use autostart::{
    compute_default_db_path, enable_autostart, migrate_legacy_versions, SingleInstanceGuard,
    RUN_VALUE_NAME,
};
use gui::{MAIN_WND_CLASS, WM_SHOW_EXISTING};
use monitor::UiMonitorHandle;
use storage::MessageStorage;

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn wake_existing_instance() {
    let cls = to_wide(MAIN_WND_CLASS);
    unsafe {
        let hwnd = FindWindowW(cls.as_ptr(), null());
        if !hwnd.is_null() {
            PostMessageW(hwnd, WM_SHOW_EXISTING, 0, 0);
        }
    }
}

fn default_db_path() -> PathBuf {
    let exe = env::current_exe().unwrap_or_else(|_| PathBuf::from("."));
    compute_default_db_path(&exe)
}

fn main() {
    let args: Vec<String> = env::args().collect();

    let mut cli_mode = false;
    let mut no_autostart = false;
    let mut start_in_tray = false;
    let mut db_path: Option<PathBuf> = None;
    let mut duration_sec: Option<u64> = None;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--cli" => cli_mode = true,
            "--no-autostart" => no_autostart = true,
            "--tray" | "--minimized" => start_in_tray = true,
            "--db" if i + 1 < args.len() => {
                i += 1;
                db_path = Some(PathBuf::from(&args[i]));
            }
            "--duration" if i + 1 < args.len() => {
                i += 1;
                duration_sec = args[i].parse::<u64>().ok();
            }
            _ => {}
        }
        i += 1;
    }

    // Prevent duplicate GUI instances; wake existing tray window if already running
    let _instance_guard = if !cli_mode {
        match SingleInstanceGuard::try_acquire("Local\\XPopupLoggerNoUAC_SingleInstance") {
            Some(g) => Some(g),
            None => {
                wake_existing_instance();
                return;
            }
        }
    } else {
        unsafe {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
        None
    };

    let db = db_path.unwrap_or_else(default_db_path);
    let storage = match MessageStorage::open(&db) {
        Ok(s) => Arc::new(s),
        Err(e) => {
            if cli_mode {
                eprintln!("[FATAL] 데이터 파일 열기 실패: {e}");
            }
            std::process::exit(1);
        }
    };

    let _ = storage.seed_peer_alias_if_empty("192.168.0.125", "5진료실");

    // Automatically detect & replace legacy XPopupLogger_Rust / XPopupLogger_Win7
    // (removes XPopupLogger_AutoStart scheduled task & stops running legacy instance),
    // then register new No-UAC HKCU Run auto-start on first run.
    if !cli_mode && !no_autostart {
        let migrated = migrate_legacy_versions(!start_in_tray);
        if migrated || storage.get_setting("autostart_configured").is_none() {
            if enable_autostart(RUN_VALUE_NAME).is_ok() {
                let _ = storage.set_setting("autostart_configured", "enabled");
            }
        }
    }

    let monitor = Arc::new(UiMonitorHandle::new());

    if cli_mode {
        let cb = Arc::new(|row_id: i64, ev: &storage::CapturedEvent| {
            let preview: String = ev
                .body_text
                .lines()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(80)
                .collect();
            println!(
                "[{}] #{} peer={} nick={} body={}",
                ev.direction, row_id, ev.peer_ip, ev.sender_nick, preview
            );
        });
        if let Err(e) = monitor.start(storage.clone(), Some(cb)) {
            eprintln!("[FAIL] {e}");
            std::process::exit(1);
        }
        println!(
            "[READY] No-UAC monitor PID={} -> DB={}",
            std::process::id(),
            storage.db_path.display()
        );
        let start = std::time::Instant::now();
        while monitor.is_running() {
            if let Some(d) = duration_sec {
                if start.elapsed() >= Duration::from_secs(d) {
                    break;
                }
            }
            thread::sleep(Duration::from_millis(200));
        }
        monitor.stop();
        return;
    }

    let code = gui::run_gui(storage, monitor, start_in_tray);
    std::process::exit(code);
}
