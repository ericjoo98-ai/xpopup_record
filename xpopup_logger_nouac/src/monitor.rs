//! Pure Win32 UI monitor for X-PopUp (NO UAC, NO admin, NO raw sockets).
//! Tracks TRecvForm (incoming) and TSendForm (outgoing) windows via WM_GETTEXT.
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GetClassNameW, GetCursorPos, GetWindowRect, GetWindowTextW,
    IsWindow, IsWindowVisible, PostMessageW, SendMessageTimeoutW, SMTO_ABORTIFHUNG, WM_APP,
    WM_GETTEXT, WM_GETTEXTLENGTH,
};

use crate::storage::{CapturedEvent, MessageStorage};

pub const WM_NEW_MESSAGE: u32 = WM_APP + 1;
pub const WM_STATUS_CHANGE: u32 = WM_APP + 2;

const VK_ESCAPE: i32 = 0x1B;

fn fnv1a_hex(parts: &[&str]) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for part in parts {
        for &b in part.as_bytes() {
            hash ^= b as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        }
        hash ^= 0x7c;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{:016x}", hash)
}

/// Parse X-PopUp window title in all observed formats:
///   "5진료실테스트 [127.0.0.1] 08:27:22"
///   "5진료실[192.168.0.125]"
///   "[내과] 5진료실 [192.168.0.125] 12:50:00"
///   "[192.168.0.125] 5진료실"
///   "전송 - 5진료실 [192.168.0.125]"
///   "192.168.0.125 (5진료실)"
/// Returns (peer_name, peer_ip).
pub fn parse_xpopup_title(title: &str) -> (String, String) {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return (String::new(), String::new());
    }

    let mut ip = String::new();
    let mut remainder = trimmed.to_string();

    // Scan every [...] bracket pair to locate an IPv4 address (handles multiple brackets too)
    let bytes = trimmed.as_bytes();
    let mut pos = 0;
    while pos < bytes.len() {
        if let Some(rel_lb) = trimmed[pos..].find('[') {
            let lb = pos + rel_lb;
            if let Some(rel_rb) = trimmed[lb + 1..].find(']') {
                let rb = lb + 1 + rel_rb;
                let inside = trimmed[lb + 1..rb].trim();
                if looks_like_ipv4(inside) {
                    ip = inside.to_string();
                    let before = trimmed[..lb].trim();
                    let after = trimmed[rb + 1..].trim();
                    // Strip trailing HH:MM:SS from `after`
                    let after_clean = strip_trailing_hms(after);
                    remainder = if !before.is_empty() {
                        before.to_string()
                    } else {
                        after_clean
                    };
                    break;
                }
                pos = rb + 1;
                continue;
            }
        }
        break;
    }

    // Fallback: handle "192.168.0.125 (5진료실)" or plain IP without brackets
    if ip.is_empty() {
        let cleaned = strip_trailing_hms(trimmed);
        if looks_like_ipv4(&cleaned) {
            return (String::new(), cleaned);
        }
        if let Some((left, right)) = cleaned.split_once('(') {
            let left_t = left.trim();
            let right_t = right.trim_end_matches(')').trim();
            if looks_like_ipv4(left_t) {
                ip = left_t.to_string();
                remainder = right_t.to_string();
            } else if looks_like_ipv4(right_t) {
                ip = right_t.to_string();
                remainder = left_t.to_string();
            } else {
                remainder = cleaned;
            }
        } else {
            remainder = cleaned;
        }
    }

    let mut name = remainder.trim().to_string();
    for prefix in [
        "X-PopUp - ",
        "X-PopUp ",
        "메시지 전송 - ",
        "메세지 전송 - ",
        "전송 - ",
        "보내기 - ",
        "To: ",
        "From: ",
    ] {
        if let Some(rest) = name.strip_prefix(prefix) {
            name = rest.trim().to_string();
        }
    }

    // Avoid treating raw IP as a nickname
    if looks_like_ipv4(&name) {
        if ip.is_empty() {
            ip = name;
        }
        name = String::new();
    }

    (name, ip)
}

fn strip_trailing_hms(s: &str) -> String {
    let parts: Vec<&str> = s.split_whitespace().collect();
    if let Some(last) = parts.last() {
        if last.len() == 8 && last.as_bytes()[2] == b':' && last.as_bytes()[5] == b':' {
            return parts[..parts.len() - 1].join(" ");
        }
    }
    s.trim().to_string()
}

fn looks_like_ipv4(s: &str) -> bool {
    let mut count = 0;
    for part in s.split('.') {
        if part.is_empty() || part.len() > 3 || part.parse::<u8>().is_err() {
            return false;
        }
        count += 1;
    }
    count == 4
}

fn get_class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if n <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize])
}

fn get_title_text(hwnd: HWND) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if n <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize])
}

/// Read control text safely cross-process with a short timeout so hung apps never stall us.
fn read_control_text(hwnd: HWND) -> String {
    unsafe {
        let mut len_res: usize = 0;
        let ok = SendMessageTimeoutW(
            hwnd,
            WM_GETTEXTLENGTH,
            0,
            0,
            SMTO_ABORTIFHUNG,
            150,
            &mut len_res,
        );
        if ok == 0 || len_res == 0 {
            return String::new();
        }
        let cap = (len_res + 2).min(256 * 1024);
        let mut buf = vec![0u16; cap];
        let mut copied: usize = 0;
        let ok2 = SendMessageTimeoutW(
            hwnd,
            WM_GETTEXT,
            cap - 1,
            buf.as_mut_ptr() as LPARAM,
            SMTO_ABORTIFHUNG,
            200,
            &mut copied,
        );
        if ok2 == 0 {
            return String::new();
        }
        let actual = buf.iter().position(|&c| c == 0).unwrap_or(copied.min(buf.len()));
        String::from_utf16_lossy(&buf[..actual])
    }
}

fn normalize_body(raw: &str) -> String {
    let s = raw.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines: Vec<&str> = s.lines().map(|l| l.trim_end()).collect();
    while lines.last().map(|l| l.trim().is_empty()).unwrap_or(false) {
        lines.pop();
    }
    lines.join("\n")
}

struct ChildScan {
    rich_text: String,
    fallback_peer: String,
}

unsafe extern "system" fn enum_child_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let scan = &mut *(lparam as *mut ChildScan);
    let cls = get_class_name(hwnd);
    if cls.contains("RichEdit") || cls == "TMemo" {
        let txt = read_control_text(hwnd);
        if txt.len() > scan.rich_text.len() {
            scan.rich_text = txt;
        }
    } else if scan.fallback_peer.is_empty()
        && (cls == "TComboBox" || cls == "Edit" || cls == "TEdit" || cls == "TStatusBar")
    {
        let txt = read_control_text(hwnd);
        let t = txt.trim();
        if !t.is_empty() && t.len() <= 80 && !t.contains('\n') {
            scan.fallback_peer = t.to_string();
        }
    }
    1
}

fn read_xpopup_window_body(hwnd: HWND) -> (String, String) {
    let mut scan = ChildScan {
        rich_text: String::new(),
        fallback_peer: String::new(),
    };
    unsafe {
        EnumChildWindows(
            hwnd,
            Some(enum_child_proc),
            &mut scan as *mut ChildScan as LPARAM,
        );
    }
    (normalize_body(&scan.rich_text), scan.fallback_peer)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WinKind {
    Recv,
    Send,
    MainApp,
}

struct FoundWindow {
    hwnd: isize,
    kind: WinKind,
    visible: bool,
    title: String,
}

unsafe extern "system" fn enum_top_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let list = &mut *(lparam as *mut Vec<FoundWindow>);
    let cls = get_class_name(hwnd);
    let kind = if cls.starts_with("TRecvForm") {
        Some(WinKind::Recv)
    } else if cls.starts_with("TSendForm") {
        Some(WinKind::Send)
    } else if cls == "TXPopUpForm" {
        Some(WinKind::MainApp)
    } else {
        None
    };

    if let Some(k) = kind {
        let visible = IsWindowVisible(hwnd) != 0;
        let title = if visible {
            get_title_text(hwnd)
        } else {
            String::new()
        };
        list.push(FoundWindow {
            hwnd: hwnd as isize,
            kind: k,
            visible,
            title,
        });
    }
    1
}

fn scan_xpopup_windows() -> Vec<FoundWindow> {
    let mut list = Vec::new();
    unsafe {
        EnumWindows(
            Some(enum_top_proc),
            &mut list as *mut Vec<FoundWindow> as LPARAM,
        );
    }
    list
}

struct TrackedSendWindow {
    title: String,
    fallback_peer: String,
    last_body: String,
    last_rect: RECT,
    last_esc_time: Option<Instant>,
    last_seen: Instant,
}

struct TrackedRecvWindow {
    saved_hash: String,
    retry_count: u8,
}

fn cursor_in_close_button(rect: &RECT) -> bool {
    let mut pt: POINT = unsafe { std::mem::zeroed() };
    if unsafe { GetCursorPos(&mut pt) } == 0 {
        return false;
    }
    // Standard Windows titlebar close [X] button area (top-right corner)
    pt.x >= rect.right - 52
        && pt.x <= rect.right + 4
        && pt.y >= rect.top - 4
        && pt.y <= rect.top + 36
}

pub struct UiMonitorHandle {
    stop_flag: Arc<AtomicBool>,
    paused_flag: Arc<AtomicBool>,
    running_flag: Arc<AtomicBool>,
    xpopup_detected: Arc<AtomicBool>,
    pub messages_captured: Arc<AtomicU64>,
    notify_hwnd: Arc<AtomicIsize>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl UiMonitorHandle {
    pub fn new() -> Self {
        Self {
            stop_flag: Arc::new(AtomicBool::new(false)),
            paused_flag: Arc::new(AtomicBool::new(false)),
            running_flag: Arc::new(AtomicBool::new(false)),
            xpopup_detected: Arc::new(AtomicBool::new(false)),
            messages_captured: Arc::new(AtomicU64::new(0)),
            notify_hwnd: Arc::new(AtomicIsize::new(0)),
            thread: Mutex::new(None),
        }
    }

    pub fn set_notify_hwnd(&self, hwnd: HWND) {
        self.notify_hwnd.store(hwnd as isize, Ordering::Relaxed);
    }

    pub fn is_running(&self) -> bool {
        self.running_flag.load(Ordering::Relaxed)
    }

    pub fn is_paused(&self) -> bool {
        self.paused_flag.load(Ordering::Relaxed)
    }

    pub fn is_xpopup_detected(&self) -> bool {
        self.xpopup_detected.load(Ordering::Relaxed)
    }

    pub fn toggle_pause(&self) {
        let cur = self.paused_flag.load(Ordering::Relaxed);
        self.paused_flag.store(!cur, Ordering::Relaxed);
    }

    pub fn start(
        &self,
        storage: Arc<MessageStorage>,
        on_msg_cb: Option<Arc<dyn Fn(i64, &CapturedEvent) + Send + Sync>>,
    ) -> Result<(), String> {
        if self.is_running() {
            return Ok(());
        }
        self.stop_flag.store(false, Ordering::SeqCst);
        self.running_flag.store(true, Ordering::SeqCst);

        let stop_flag = self.stop_flag.clone();
        let paused_flag = self.paused_flag.clone();
        let running_flag = self.running_flag.clone();
        let xpopup_detected = self.xpopup_detected.clone();
        let messages_captured = self.messages_captured.clone();
        let notify_hwnd = self.notify_hwnd.clone();

        let handle = thread::Builder::new()
            .name("xpopup-ui-monitor".into())
            .spawn(move || {
                let mut tracked_recv: HashMap<isize, TrackedRecvWindow> = HashMap::new();
                let mut tracked_send: HashMap<isize, TrackedSendWindow> = HashMap::new();
                let mut prev_detected = false;

                let emit = |ev: CapturedEvent| {
                    if let Ok(Some(row_id)) = storage.save_message(&ev, None) {
                        messages_captured.fetch_add(1, Ordering::Relaxed);
                        if let Some(ref cb) = on_msg_cb {
                            cb(row_id, &ev);
                        }
                        let h = notify_hwnd.load(Ordering::Relaxed);
                        if h != 0 {
                            unsafe {
                                PostMessageW(h as HWND, WM_NEW_MESSAGE, row_id as usize, 0);
                            }
                        }
                    }
                };

                while !stop_flag.load(Ordering::Relaxed) {
                    let found = scan_xpopup_windows();
                    let has_xpopup = !found.is_empty();
                    xpopup_detected.store(has_xpopup, Ordering::Relaxed);
                    if has_xpopup != prev_detected {
                        prev_detected = has_xpopup;
                        let h = notify_hwnd.load(Ordering::Relaxed);
                        if h != 0 {
                            unsafe {
                                PostMessageW(h as HWND, WM_STATUS_CHANGE, 0, 0);
                            }
                        }
                    }

                    let paused = paused_flag.load(Ordering::Relaxed);
                    let now = Instant::now();
                    let mut active_recv_hwnds: HashSet<isize> = HashSet::new();
                    let mut active_send_hwnds: HashSet<isize> = HashSet::new();

                    let esc_down = unsafe { (GetAsyncKeyState(VK_ESCAPE) & (0x8001u16 as i16)) != 0 };

                    for w in found {
                        if !w.visible {
                            continue;
                        }
                        match w.kind {
                            WinKind::Recv => {
                                active_recv_hwnds.insert(w.hwnd);
                                if paused {
                                    continue;
                                }
                                let need_read = match tracked_recv.get(&w.hwnd) {
                                    None => true,
                                    Some(st) => st.saved_hash.is_empty() && st.retry_count < 6,
                                };
                                if need_read {
                                    let (body, fallback) = read_xpopup_window_body(w.hwnd as HWND);
                                    if !body.is_empty() {
                                        let (mut name, ip) = parse_xpopup_title(&w.title);
                                        if name.is_empty() && !fallback.is_empty() {
                                            name = fallback;
                                        }
                                        let peer_key = if !ip.is_empty() {
                                            ip.clone()
                                        } else if !name.is_empty() {
                                            name.clone()
                                        } else {
                                            "알수없음".to_string()
                                        };
                                        let dedup = fnv1a_hex(&["IN", &w.title, &body]);
                                        let ev = CapturedEvent {
                                            direction: "IN".to_string(),
                                            peer_ip: peer_key,
                                            peer_name: name.clone(),
                                            sender_nick: name,
                                            msg_type: "TEXT".to_string(),
                                            body_text: body,
                                            dedup_key: dedup.clone(),
                                        };
                                        emit(ev);
                                        tracked_recv.insert(
                                            w.hwnd,
                                            TrackedRecvWindow {
                                                saved_hash: dedup,
                                                retry_count: 6,
                                            },
                                        );
                                    } else {
                                        let entry = tracked_recv.entry(w.hwnd).or_insert(
                                            TrackedRecvWindow {
                                                saved_hash: String::new(),
                                                retry_count: 0,
                                            },
                                        );
                                        entry.retry_count += 1;
                                    }
                                }
                            }
                            WinKind::Send => {
                                active_send_hwnds.insert(w.hwnd);
                                if paused {
                                    continue;
                                }
                                let (body, fallback) = read_xpopup_window_body(w.hwnd as HWND);
                                let mut rect: RECT = unsafe { std::mem::zeroed() };
                                unsafe {
                                    GetWindowRect(w.hwnd as HWND, &mut rect);
                                }

                                if let Some(st) = tracked_send.get_mut(&w.hwnd) {
                                    if !w.title.is_empty() {
                                        st.title = w.title;
                                    }
                                    if !fallback.is_empty() {
                                        st.fallback_peer = fallback;
                                    }
                                    st.last_rect = rect;
                                    st.last_seen = now;
                                    if esc_down {
                                        st.last_esc_time = Some(now);
                                    }
                                    // If X-PopUp clears TRxRichEdit immediately upon send while keeping window open
                                    if body.is_empty() && !st.last_body.is_empty() {
                                        let was_esc = st
                                            .last_esc_time
                                            .map(|t| now.duration_since(t) < Duration::from_millis(600))
                                            .unwrap_or(false);
                                        if !was_esc {
                                            let (mut name, ip) = parse_xpopup_title(&st.title);
                                            if name.is_empty() && !st.fallback_peer.is_empty() {
                                                name = st.fallback_peer.clone();
                                            }
                                            let peer_key = if !ip.is_empty() {
                                                ip
                                            } else if !name.is_empty() {
                                                name.clone()
                                            } else {
                                                "발신대상".to_string()
                                            };
                                            let dedup = fnv1a_hex(&["OUT", &peer_key, &st.last_body]);
                                            emit(CapturedEvent {
                                                direction: "OUT".to_string(),
                                                peer_ip: peer_key,
                                                peer_name: name,
                                                sender_nick: "나".to_string(),
                                                msg_type: "TEXT".to_string(),
                                                body_text: std::mem::take(&mut st.last_body),
                                                dedup_key: dedup,
                                            });
                                        } else {
                                            st.last_body.clear();
                                        }
                                    } else if !body.is_empty() {
                                        st.last_body = body;
                                    }
                                } else {
                                    tracked_send.insert(
                                        w.hwnd,
                                        TrackedSendWindow {
                                            title: w.title,
                                            fallback_peer: fallback,
                                            last_body: body,
                                            last_rect: rect,
                                            last_esc_time: if esc_down { Some(now) } else { None },
                                            last_seen: now,
                                        },
                                    );
                                }
                            }
                            WinKind::MainApp => {}
                        }
                    }

                    // Clean closed Recv windows from tracking map
                    tracked_recv.retain(|h, _| {
                        active_recv_hwnds.contains(h) || unsafe { IsWindow(*h as HWND) != 0 }
                    });

                    // Detect closed/hidden Send windows -> if not cancelled via ESC or [X], save OUT!
                    let closed_sends: Vec<isize> = tracked_send
                        .keys()
                        .copied()
                        .filter(|h| !active_send_hwnds.contains(h))
                        .collect();

                    for h in closed_sends {
                        if let Some(st) = tracked_send.remove(&h) {
                            if paused || st.last_body.trim().is_empty() {
                                continue;
                            }
                            let was_esc = esc_down
                                || st
                                    .last_esc_time
                                    .map(|t| now.duration_since(t) < Duration::from_millis(600))
                                    .unwrap_or(false);
                            let was_close_btn = cursor_in_close_button(&st.last_rect);

                            if !was_esc && !was_close_btn {
                                let (mut name, ip) = parse_xpopup_title(&st.title);
                                if name.is_empty() && !st.fallback_peer.is_empty() {
                                    name = st.fallback_peer.clone();
                                }
                                let peer_key = if !ip.is_empty() {
                                    ip
                                } else if !name.is_empty() {
                                    name.clone()
                                } else {
                                    "발신대상".to_string()
                                };
                                let dedup = fnv1a_hex(&["OUT", &peer_key, &st.last_body]);
                                emit(CapturedEvent {
                                    direction: "OUT".to_string(),
                                    peer_ip: peer_key,
                                    peer_name: name,
                                    sender_nick: "나".to_string(),
                                    msg_type: "TEXT".to_string(),
                                    body_text: st.last_body,
                                    dedup_key: dedup,
                                });
                            }
                        }
                    }

                    // Adaptive polling: 80ms while a send/recv dialog is open, 200ms idle (~0.0% CPU)
                    let sleep_ms = if !tracked_send.is_empty() { 80 } else { 200 };
                    thread::sleep(Duration::from_millis(sleep_ms));
                }

                running_flag.store(false, Ordering::SeqCst);
            })
            .map_err(|e| format!("감시 스레드 시작 실패: {e}"))?;

        *self.thread.lock().unwrap() = Some(handle);
        Ok(())
    }

    pub fn stop(&self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Some(h) = self.thread.lock().unwrap().take() {
            let _ = h.join();
        }
        self.running_flag.store(false, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_xpopup_titles() {
        assert_eq!(
            parse_xpopup_title("5진료실테스트 [127.0.0.1] 08:27:22"),
            ("5진료실테스트".to_string(), "127.0.0.1".to_string())
        );
        assert_eq!(
            parse_xpopup_title("5진료실별명[192.168.0.125]"),
            ("5진료실별명".to_string(), "192.168.0.125".to_string())
        );
        assert_eq!(
            parse_xpopup_title("[내과] 5진료실 [192.168.0.125] 12:50:00"),
            ("[내과] 5진료실".to_string(), "192.168.0.125".to_string())
        );
        assert_eq!(
            parse_xpopup_title("[192.168.0.125] 5진료실 12:50:00"),
            ("5진료실".to_string(), "192.168.0.125".to_string())
        );
        assert_eq!(
            parse_xpopup_title("192.168.0.125[192.168.0.125]"),
            (String::new(), "192.168.0.125".to_string())
        );
        assert_eq!(
            parse_xpopup_title("192.168.0.63 (3진료실)"),
            ("3진료실".to_string(), "192.168.0.63".to_string())
        );
        assert_eq!(
            parse_xpopup_title("전송 - 5진료실 [192.168.0.125]"),
            ("5진료실".to_string(), "192.168.0.125".to_string())
        );
        assert_eq!(
            parse_xpopup_title("원무과 10:15:00"),
            ("원무과".to_string(), String::new())
        );
    }
}
