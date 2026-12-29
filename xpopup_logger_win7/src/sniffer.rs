use std::net::{Ipv4Addr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Networking::WinSock::{
    bind, closesocket, recv, setsockopt, socket, WSACleanup, WSAGetLastError, WSAIoctl, WSAStartup,
    AF_INET, INVALID_SOCKET, IPPROTO_IP, IP_HDRINCL, RCVALL_OFF, RCVALL_ON, SIO_RCVALL,
    SOCKADDR_IN, SOCKET, SOCKET_ERROR, SOCK_RAW, SOL_SOCKET, SO_RCVBUF, SO_RCVTIMEO, WSADATA,
};
use windows_sys::Win32::UI::Shell::IsUserAnAdmin;
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::protocol::ParsedMessage;
use crate::reassembler::TcpStreamReassembler;
use crate::storage::MessageStorage;

pub const WM_NEW_MESSAGE: u32 = WM_APP + 1;
pub const WM_SNIFFER_ERROR: u32 = WM_APP + 2;

pub fn is_admin() -> bool {
    unsafe { IsUserAnAdmin() != 0 }
}

pub fn detect_local_ip() -> String {
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("192.168.0.1:80").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                let ip = addr.ip().to_string();
                if !ip.starts_with("127.") {
                    return ip;
                }
            }
        }
    }
    "127.0.0.1".to_string()
}

pub struct SnifferHandle {
    pub local_ip: String,
    pub target_port: u16,
    stop_flag: Arc<AtomicBool>,
    paused_flag: Arc<AtomicBool>,
    running_flag: Arc<AtomicBool>,
    pub packets_seen: Arc<AtomicU64>,
    pub packets_matched: Arc<AtomicU64>,
    pub messages_captured: Arc<AtomicU64>,
    last_error: Arc<Mutex<String>>,
    notify_hwnd: Arc<AtomicIsize>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl SnifferHandle {
    pub fn new(local_ip: String, target_port: u16) -> Self {
        Self {
            local_ip,
            target_port,
            stop_flag: Arc::new(AtomicBool::new(false)),
            paused_flag: Arc::new(AtomicBool::new(false)),
            running_flag: Arc::new(AtomicBool::new(false)),
            packets_seen: Arc::new(AtomicU64::new(0)),
            packets_matched: Arc::new(AtomicU64::new(0)),
            messages_captured: Arc::new(AtomicU64::new(0)),
            last_error: Arc::new(Mutex::new(String::new())),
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

    pub fn toggle_pause(&self) {
        let cur = self.paused_flag.load(Ordering::Relaxed);
        self.paused_flag.store(!cur, Ordering::Relaxed);
    }

    pub fn last_error(&self) -> String {
        self.last_error.lock().unwrap().clone()
    }

    pub fn start(
        &self,
        storage: Arc<MessageStorage>,
        on_msg_cb: Option<Arc<dyn Fn(i64, &ParsedMessage) + Send + Sync>>,
    ) -> Result<(), String> {
        if self.is_running() {
            return Ok(());
        }
        if !is_admin() {
            let msg = "관리자 권한이 없어 읽기 전용 모드로 실행됩니다.".to_string();
            *self.last_error.lock().unwrap() = msg.clone();
            return Err(msg);
        }

        let sock = open_raw_socket(&self.local_ip)?;
        self.stop_flag.store(false, Ordering::SeqCst);
        self.running_flag.store(true, Ordering::SeqCst);
        self.last_error.lock().unwrap().clear();

        let local_ip = self.local_ip.clone();
        let target_port = self.target_port;
        let stop_flag = self.stop_flag.clone();
        let paused_flag = self.paused_flag.clone();
        let running_flag = self.running_flag.clone();
        let packets_seen = self.packets_seen.clone();
        let packets_matched = self.packets_matched.clone();
        let messages_captured = self.messages_captured.clone();
        let last_error = self.last_error.clone();
        let notify_hwnd = self.notify_hwnd.clone();

        let handle = thread::Builder::new()
            .name("xpopup-sniffer".into())
            .spawn(move || {
                let mut buf = vec![0u8; 65535];
                let port_hi = (target_port >> 8) as u8;
                let port_lo = (target_port & 0xFF) as u8;
                let mut reasm = TcpStreamReassembler::new(&local_ip, target_port, 30);
                let mut last_sweep = Instant::now();

                let handle_msgs = |msgs: Vec<ParsedMessage>| {
                    for m in msgs {
                        if let Ok(Some(row_id)) = storage.save_message(&m, None) {
                            messages_captured.fetch_add(1, Ordering::Relaxed);
                            if let Some(ref cb) = on_msg_cb {
                                cb(row_id, &m);
                            }
                            let h = notify_hwnd.load(Ordering::Relaxed);
                            if h != 0 {
                                unsafe {
                                    PostMessageW(h as HWND, WM_NEW_MESSAGE, row_id as usize, 0);
                                }
                            }
                        }
                    }
                };

                while !stop_flag.load(Ordering::Relaxed) {
                    let n = unsafe { recv(sock, buf.as_mut_ptr(), buf.len() as i32, 0) };
                    if n <= 0 {
                        let err = unsafe { WSAGetLastError() };
                        // 10060 = WSAETIMEDOUT
                        if err == 10060 {
                            let now = Instant::now();
                            if now.duration_since(last_sweep) >= Duration::from_secs(5) {
                                handle_msgs(reasm.sweep_idle_flows(now));
                                last_sweep = now;
                            }
                            continue;
                        }
                        if stop_flag.load(Ordering::Relaxed) {
                            break;
                        }
                        *last_error.lock().unwrap() = format!("소켓 수신 오류 (WSA={err})");
                        let h = notify_hwnd.load(Ordering::Relaxed);
                        if h != 0 {
                            unsafe { PostMessageW(h as HWND, WM_SNIFFER_ERROR, 0, 0) };
                        }
                        break;
                    }

                    let n = n as usize;
                    packets_seen.fetch_add(1, Ordering::Relaxed);
                    if paused_flag.load(Ordering::Relaxed) || n < 40 {
                        continue;
                    }

                    // Ultra-fast 2-byte pre-filter: IPv4 + TCP + dst_port == 2040
                    if buf[9] != 6 {
                        continue;
                    }
                    let v_ihl = buf[0];
                    if (v_ihl >> 4) != 4 {
                        continue;
                    }
                    let ihl = ((v_ihl & 0x0F) as usize) << 2;
                    if n < ihl + 20 {
                        continue;
                    }
                    if buf[ihl + 2] != port_hi || buf[ihl + 3] != port_lo {
                        continue;
                    }

                    packets_matched.fetch_add(1, Ordering::Relaxed);
                    let now = Instant::now();
                    let msgs = reasm.feed_raw_packet(&buf[..n], now);
                    if !msgs.is_empty() {
                        handle_msgs(msgs);
                    }
                    if now.duration_since(last_sweep) >= Duration::from_secs(5) {
                        handle_msgs(reasm.sweep_idle_flows(now));
                        last_sweep = now;
                    }
                }

                // Cleanup raw socket cleanly
                unsafe {
                    let mut off = RCVALL_OFF as u32;
                    let mut bytes_ret = 0u32;
                    let _ = WSAIoctl(
                        sock,
                        SIO_RCVALL,
                        &mut off as *mut u32 as *const _,
                        std::mem::size_of::<u32>() as u32,
                        std::ptr::null_mut(),
                        0,
                        &mut bytes_ret,
                        std::ptr::null_mut(),
                        None,
                    );
                    closesocket(sock);
                    WSACleanup();
                }
                running_flag.store(false, Ordering::SeqCst);
            })
            .map_err(|e| format!("스레드 시작 실패: {e}"))?;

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

fn open_raw_socket(local_ip: &str) -> Result<SOCKET, String> {
    let ip: Ipv4Addr = local_ip
        .parse()
        .map_err(|_| format!("잘못된 로컬 IP: {local_ip}"))?;

    unsafe {
        let mut wsa: WSADATA = std::mem::zeroed();
        let rc = WSAStartup(0x0202, &mut wsa);
        if rc != 0 {
            return Err(format!("WSAStartup 실패 (code={rc})"));
        }

        let sock = socket(AF_INET as i32, SOCK_RAW, IPPROTO_IP);
        if sock == INVALID_SOCKET {
            let err = WSAGetLastError();
            WSACleanup();
            return Err(format!("로우 소켓 생성 실패 (WSA={err})"));
        }

        let mut addr: SOCKADDR_IN = std::mem::zeroed();
        addr.sin_family = AF_INET;
        addr.sin_port = 0;
        addr.sin_addr.S_un.S_addr = u32::from_ne_bytes(ip.octets());

        if bind(
            sock,
            &addr as *const SOCKADDR_IN as *const _,
            std::mem::size_of::<SOCKADDR_IN>() as i32,
        ) == SOCKET_ERROR
        {
            let err = WSAGetLastError();
            closesocket(sock);
            WSACleanup();
            return Err(format!("소켓 바인드 실패 ({local_ip}, WSA={err})"));
        }

        let hdr_incl: i32 = 1;
        setsockopt(
            sock,
            IPPROTO_IP,
            IP_HDRINCL,
            &hdr_incl as *const i32 as *const u8,
            std::mem::size_of::<i32>() as i32,
        );

        let rcv_buf: i32 = 4 * 1024 * 1024;
        setsockopt(
            sock,
            SOL_SOCKET,
            SO_RCVBUF,
            &rcv_buf as *const i32 as *const u8,
            std::mem::size_of::<i32>() as i32,
        );

        let timeout_ms: u32 = 500;
        setsockopt(
            sock,
            SOL_SOCKET,
            SO_RCVTIMEO,
            &timeout_ms as *const u32 as *const u8,
            std::mem::size_of::<u32>() as i32,
        );

        let mut on = RCVALL_ON as u32;
        let mut bytes_ret = 0u32;
        if WSAIoctl(
            sock,
            SIO_RCVALL,
            &mut on as *mut u32 as *const _,
            std::mem::size_of::<u32>() as u32,
            std::ptr::null_mut(),
            0,
            &mut bytes_ret,
            std::ptr::null_mut(),
            None,
        ) == SOCKET_ERROR
        {
            let err = WSAGetLastError();
            closesocket(sock);
            WSACleanup();
            return Err(format!("SIO_RCVALL 활성화 실패 (WSA={err})"));
        }

        Ok(sock)
    }
}
