#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod autostart;
mod gui;
mod icon;
mod protocol;
mod reassembler;
mod sniffer;
mod storage;

use std::env;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, SW_SHOWNORMAL};

use autostart::{
    compute_default_db_path, enable_autostart, SingleInstanceGuard, TASK_NAME,
};
use gui::{MAIN_WND_CLASS, WM_SHOW_EXISTING};
use sniffer::{detect_local_ip, is_admin, SnifferHandle};
use storage::MessageStorage;

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn try_self_elevate(args: &[String]) -> bool {
    let Ok(exe) = env::current_exe() else {
        return false;
    };
    let mut param_parts: Vec<String> = args
        .iter()
        .skip(1)
        .map(|a| {
            if a.contains(' ') {
                format!("\"{}\"", a)
            } else {
                a.clone()
            }
        })
        .collect();
    param_parts.push("--no-elevate".to_string());
    let params = param_parts.join(" ");

    let w_verb = to_wide("runas");
    let w_exe = to_wide(&exe.to_string_lossy());
    let w_params = to_wide(&params);

    let res = unsafe {
        ShellExecuteW(
            null_mut(),
            w_verb.as_ptr(),
            w_exe.as_ptr(),
            w_params.as_ptr(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    (res as isize) > 32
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
    let mut no_elevate = false;
    let mut no_autostart = false;
    let mut start_in_tray = false;
    let mut ip_opt: Option<String> = None;
    let mut port: u16 = 2040;
    let mut db_path: Option<PathBuf> = None;
    let mut duration_sec: Option<u64> = None;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--cli" => cli_mode = true,
            "--no-elevate" => no_elevate = true,
            "--no-autostart" => no_autostart = true,
            "--tray" | "--minimized" => start_in_tray = true,
            "--ip" if i + 1 < args.len() => {
                i += 1;
                ip_opt = Some(args[i].clone());
            }
            "--port" if i + 1 < args.len() => {
                i += 1;
                if let Ok(p) = args[i].parse::<u16>() {
                    port = p;
                }
            }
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

    // In GUI mode, prevent duplicate instances and bring existing tray window forward
    let mut _instance_guard = if !cli_mode {
        match SingleInstanceGuard::try_acquire("Local\\XPopupLogger_SingleInstance") {
            Some(g) => Some(g),
            None => {
                wake_existing_instance();
                return;
            }
        }
    } else {
        None
    };

    if cli_mode {
        unsafe {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    } else if !is_admin() && !no_elevate {
        // Release single-instance mutex before spawning elevated child
        _instance_guard = None;
        if try_self_elevate(&args) {
            return;
        }
        // User declined UAC — re-acquire guard and continue in read-only mode
        _instance_guard = SingleInstanceGuard::try_acquire("Local\\XPopupLogger_SingleInstance");
    }

    let local_ip = ip_opt.unwrap_or_else(detect_local_ip);
    let db = db_path.unwrap_or_else(default_db_path);

    let storage = match MessageStorage::open(&db, None) {
        Ok(s) => Arc::new(s),
        Err(e) => {
            if cli_mode {
                eprintln!("[FATAL] DB 열기 실패: {e}");
            }
            std::process::exit(1);
        }
    };

    let _ = storage.seed_peer_alias_if_empty("192.168.0.125", "5진료실");

    // First-run auto-start registration (just like X-PopUp, unless user later disables it in tray)
    if !cli_mode && !no_autostart && is_admin() {
        if storage.get_setting("autostart_configured").is_none() {
            if enable_autostart(TASK_NAME).is_ok() {
                let _ = storage.set_setting("autostart_configured", "enabled");
            }
        }
    }

    let sniffer = Arc::new(SnifferHandle::new(local_ip.clone(), port));

    if cli_mode {
        let cb = Arc::new(|row_id: i64, msg: &protocol::ParsedMessage| {
            let preview: String = msg
                .body_text
                .lines()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(80)
                .collect();
            println!(
                "[{}] #{} peer={} nick={} type={} body={}",
                msg.direction, row_id, msg.peer_ip, msg.sender_nick, msg.msg_type, preview
            );
        });
        if let Err(e) = sniffer.start(storage.clone(), Some(cb)) {
            eprintln!("[FAIL] {e}");
            std::process::exit(1);
        }
        println!(
            "[READY] PID={} listening on {}:{} -> DB={}",
            std::process::id(),
            local_ip,
            port,
            storage.db_path.display()
        );

        let start = std::time::Instant::now();
        while sniffer.is_running() {
            if let Some(d) = duration_sec {
                if start.elapsed() >= Duration::from_secs(d) {
                    break;
                }
            }
            thread::sleep(Duration::from_millis(200));
        }
        sniffer.stop();
        println!(
            "[STOPPED] seen={} matched={} captured={}",
            sniffer.packets_seen.load(std::sync::atomic::Ordering::Relaxed),
            sniffer.packets_matched.load(std::sync::atomic::Ordering::Relaxed),
            sniffer.messages_captured.load(std::sync::atomic::Ordering::Relaxed),
        );
        return;
    }

    let code = gui::run_gui(storage, sniffer, start_in_tray);
    std::process::exit(code);
}
