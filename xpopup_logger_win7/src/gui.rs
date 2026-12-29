use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::Arc;

use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, MAX_PATH, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateFontW, CreateSolidBrush, DeleteObject, GetStockObject, GetSysColorBrush, SetBkMode,
    SetTextColor, COLOR_BTNFACE, HBRUSH, HDC, HFONT, CLEARTYPE_QUALITY, DEFAULT_CHARSET,
    DEFAULT_PITCH, FF_SWISS, FW_BOLD, FW_NORMAL, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
    TRANSPARENT, WHITE_BRUSH,
};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::UI::Controls::{
    InitCommonControlsEx, ICC_LISTVIEW_CLASSES, ICC_STANDARD_CLASSES,
    LVCF_FMT, LVCF_SUBITEM, LVCF_TEXT, LVCF_WIDTH, LVCFMT_CENTER, LVCFMT_LEFT, LVCOLUMNW,
    LVIF_TEXT, LVITEMW, LVM_DELETEALLITEMS, LVM_INSERTCOLUMNW, LVM_INSERTITEMW,
    LVM_SETCOLUMNWIDTH, LVM_SETEXTENDEDLISTVIEWSTYLE, LVM_SETITEMTEXTW, LVN_ITEMCHANGED,
    LVS_EX_DOUBLEBUFFER, LVS_EX_FULLROWSELECT, LVS_EX_GRIDLINES, LVS_REPORT,
    LVS_SHOWSELALWAYS, LVS_SINGLESEL, NMHDR, NMLISTVIEW, NMLVCUSTOMDRAW,
    CDDS_ITEMPREPAINT, CDDS_PREPAINT, CDRF_DODEFAULT, CDRF_NEWFONT, CDRF_NOTIFYITEMDRAW,
    NM_CUSTOMDRAW, NM_DBLCLK, WC_LISTVIEWW,
};
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetSaveFileNameW, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows_sys::Win32::UI::Shell::{
    ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO,
    NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu,
    DestroyWindow, DispatchMessageW, GetClientRect, GetCursorPos, GetMessageW,
    GetWindowLongW, GetWindowTextLengthW, GetWindowTextW, IsWindowVisible, KillTimer,
    LoadCursorW, MessageBoxW, MoveWindow, PostQuitMessage, RegisterClassW,
    RegisterWindowMessageW, SendMessageW, SetForegroundWindow, SetMenuDefaultItem,
    SetProcessDPIAware, SetTimer, SetWindowLongW, SetWindowTextW, ShowWindow,
    TrackPopupMenu, TranslateMessage, BM_GETCHECK, BM_SETCHECK, BS_AUTOCHECKBOX,
    BS_DEFPUSHBUTTON, BS_PUSHBUTTON, CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, CBN_SELCHANGE,
    CBS_DROPDOWNLIST, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, EN_CHANGE, ES_AUTOHSCROLL,
    ES_AUTOVSCROLL, ES_MULTILINE, ES_READONLY, GWLP_USERDATA, HICON, ICON_BIG, ICON_SMALL,
    IDC_ARROW, MB_ICONINFORMATION, MB_OK, MF_CHECKED, MF_GRAYED, MF_SEPARATOR, MF_STRING,
    MF_UNCHECKED, MINMAXINFO,
    MSG, SW_HIDE, SW_RESTORE, SW_SHOW, TPM_BOTTOMALIGN, TPM_RIGHTBUTTON, WM_APP, WM_CLOSE,
    WM_COMMAND, WM_CONTEXTMENU, WM_CTLCOLORSTATIC, WM_DESTROY, WM_GETMINMAXINFO,
    WM_LBUTTONDBLCLK, WM_LBUTTONUP,
    WM_NOTIFY, WM_RBUTTONUP, WM_SETFONT, WM_SETICON, WM_SIZE, WM_TIMER, WNDCLASSW, WS_BORDER,
    WS_CAPTION, WS_CHILD, WS_CLIPCHILDREN, WS_DISABLED, WS_EX_CLIENTEDGE, WS_OVERLAPPEDWINDOW,
    WS_POPUP, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};

use crate::autostart::{disable_autostart, enable_autostart, is_autostart_enabled, TASK_NAME};
use crate::icon::{create_hicon, IconMode};
use crate::sniffer::{is_admin, SnifferHandle, WM_NEW_MESSAGE, WM_SNIFFER_ERROR};
use crate::storage::{MessageRow, MessageStorage, QueryFilter};

pub const MAIN_WND_CLASS: &str = "XPopupLoggerMainClass";
pub const WM_SHOW_EXISTING: u32 = WM_APP + 11;

const CF_UNICODETEXT: u32 = 13;
const BST_CHECKED: usize = 1;
const BST_UNCHECKED: usize = 0;
const SS_LEFT: u32 = 0;
const SS_RIGHT: u32 = 2;

const WM_TRAY_ICON: u32 = WM_APP + 10;
const TRAY_UID: u32 = 1;

// Control IDs
const ID_BTN_PAUSE: i32 = 101;
const ID_BTN_ALIAS: i32 = 102;
const ID_BTN_EXPORT: i32 = 103;
const ID_BTN_REFRESH: i32 = 104;
const ID_CMB_DIR: i32 = 105;
const ID_CMB_PERIOD: i32 = 106;
const ID_EDT_SEARCH: i32 = 107;
const ID_BTN_RESET: i32 = 108;
const ID_CHK_HIDE_AUTO: i32 = 109;
const ID_LISTVIEW: i32 = 110;
const ID_BTN_COPY: i32 = 111;
const ID_BTN_QUICK_ALIAS: i32 = 112;
const ID_BTN_OPEN_ATT: i32 = 113;
const ID_EDT_DETAIL: i32 = 114;

// Tray popup menu IDs
const ID_TRAY_TOGGLE_SHOW: i32 = 201;
const ID_TRAY_PAUSE: i32 = 202;
const ID_TRAY_EXPORT: i32 = 203;
const ID_TRAY_EXIT: i32 = 204;
const ID_TRAY_AUTOSTART: i32 = 205;

const TIMER_SEARCH_DEBOUNCE: usize = 1;

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn copy_wide_into(dst: &mut [u16], src: &str) {
    dst.fill(0);
    let max_chars = dst.len().saturating_sub(1);
    for (slot, ch) in dst.iter_mut().take(max_chars).zip(src.encode_utf16()) {
        *slot = ch;
    }
}

fn get_window_text(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len as usize) + 1];
        let got = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if got <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..got as usize])
    }
}

fn set_window_text(hwnd: HWND, s: &str) {
    let w = to_wide(s);
    unsafe {
        SetWindowTextW(hwnd, w.as_ptr());
    }
}

fn set_font(hwnd: HWND, font: HFONT) {
    unsafe {
        SendMessageW(hwnd, WM_SETFONT, font as WPARAM, 1);
    }
}

fn copy_to_clipboard(hwnd: HWND, text: &str) {
    let wide = to_wide(text);
    let byte_len = wide.len() * 2;
    unsafe {
        if OpenClipboard(hwnd) == 0 {
            return;
        }
        EmptyClipboard();
        let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len);
        if !hmem.is_null() {
            let ptr = GlobalLock(hmem) as *mut u16;
            if !ptr.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
                GlobalUnlock(hmem);
                SetClipboardData(CF_UNICODETEXT, hmem as _);
            }
        }
        CloseClipboard();
    }
}

struct AppState {
    hwnd: HWND,
    storage: Arc<MessageStorage>,
    sniffer: Arc<SnifferHandle>,
    font_normal: HFONT,
    font_bold: HFONT,
    font_detail: HFONT,
    font_small: HFONT,
    bg_brush: HBRUSH,

    // Custom HICON handles (owned, destroyed in WM_DESTROY)
    icon_active_big: HICON,
    icon_active_small: HICON,
    icon_paused_small: HICON,
    icon_readonly_small: HICON,
    wm_taskbar_created: u32,
    tray_added: bool,
    shown_hide_balloon: bool,

    // Controls
    lbl_status: HWND,
    lbl_stats: HWND,
    btn_pause: HWND,
    btn_alias: HWND,
    btn_export: HWND,
    btn_refresh: HWND,

    lbl_dir: HWND,
    cmb_dir: HWND,
    lbl_period: HWND,
    cmb_period: HWND,
    lbl_search: HWND,
    edt_search: HWND,
    btn_reset: HWND,
    chk_hide_auto: HWND,

    listview: HWND,

    lbl_detail_meta: HWND,
    btn_copy: HWND,
    btn_quick_alias: HWND,
    btn_open_att: HWND,
    edt_detail: HWND,
    lbl_credit: HWND,

    rows: Vec<MessageRow>,
    selected_idx: Option<usize>,
}

impl AppState {
    fn current_icon_mode(&self) -> IconMode {
        if self.sniffer.is_running() && !self.sniffer.is_paused() {
            IconMode::Active
        } else if self.sniffer.is_running() && self.sniffer.is_paused() {
            IconMode::Paused
        } else {
            IconMode::ReadOnly
        }
    }

    fn current_small_icon(&self) -> HICON {
        match self.current_icon_mode() {
            IconMode::Active => self.icon_active_small,
            IconMode::Paused => self.icon_paused_small,
            IconMode::ReadOnly => self.icon_readonly_small,
        }
    }

    fn tray_tooltip_text(&self) -> String {
        let st = self.storage.get_stats();
        let mode_str = match self.current_icon_mode() {
            IconMode::Active => "기록 중",
            IconMode::Paused => "일시정지",
            IconMode::ReadOnly => "읽기 전용",
        };
        format!(
            "X-PopUp 기록기 - {} (오늘 {}건 / 전체 {}건)",
            mode_str, st.today, st.total
        )
    }

    fn add_tray_icon(&mut self) {
        unsafe {
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = self.hwnd;
            nid.uID = TRAY_UID;
            nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
            nid.uCallbackMessage = WM_TRAY_ICON;
            nid.hIcon = self.current_small_icon();
            let mut tip = [0u16; 128];
            copy_wide_into(&mut tip, &self.tray_tooltip_text());
            nid.szTip = tip;
            if Shell_NotifyIconW(NIM_ADD, &nid) != 0 {
                self.tray_added = true;
            }
        }
    }

    fn update_tray_icon(&mut self) {
        if !self.tray_added {
            self.add_tray_icon();
            return;
        }
        unsafe {
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = self.hwnd;
            nid.uID = TRAY_UID;
            nid.uFlags = NIF_ICON | NIF_TIP;
            nid.hIcon = self.current_small_icon();
            let mut tip = [0u16; 128];
            copy_wide_into(&mut tip, &self.tray_tooltip_text());
            nid.szTip = tip;
            Shell_NotifyIconW(NIM_MODIFY, &nid);
            // Also keep window small icon synchronized with recording state
            SendMessageW(self.hwnd, WM_SETICON, ICON_SMALL as WPARAM, nid.hIcon as LPARAM);
        }
    }

    fn show_tray_balloon(&self, title: &str, body: &str) {
        if !self.tray_added {
            return;
        }
        unsafe {
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = self.hwnd;
            nid.uID = TRAY_UID;
            nid.uFlags = NIF_INFO;
            nid.dwInfoFlags = NIIF_INFO;
            let mut info_title = [0u16; 64];
            let mut info_body = [0u16; 256];
            copy_wide_into(&mut info_title, title);
            copy_wide_into(&mut info_body, body);
            nid.szInfoTitle = info_title;
            nid.szInfo = info_body;
            Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    fn remove_tray_icon(&mut self) {
        if !self.tray_added {
            return;
        }
        unsafe {
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = self.hwnd;
            nid.uID = TRAY_UID;
            Shell_NotifyIconW(NIM_DELETE, &nid);
            self.tray_added = false;
        }
    }

    fn show_window_foreground(&self) {
        unsafe {
            ShowWindow(self.hwnd, SW_SHOW);
            ShowWindow(self.hwnd, SW_RESTORE);
            SetForegroundWindow(self.hwnd);
        }
    }

    fn show_tray_menu(&self) {
        unsafe {
            let hmenu = CreatePopupMenu();
            if hmenu.is_null() {
                return;
            }
            let visible = IsWindowVisible(self.hwnd) != 0;
            let open_label = if visible { "창 숨기기 (트레이로)" } else { "기록창 열기" };
            AppendMenuW(hmenu, MF_STRING, ID_TRAY_TOGGLE_SHOW as usize, to_wide(open_label).as_ptr());
            SetMenuDefaultItem(hmenu, ID_TRAY_TOGGLE_SHOW as u32, 0);

            AppendMenuW(hmenu, MF_SEPARATOR, 0, null());

            let pause_label = if self.sniffer.is_paused() {
                "기록 재개"
            } else {
                "기록 일시정지"
            };
            let pause_flags = if self.sniffer.is_running() {
                MF_STRING
            } else {
                MF_STRING | MF_GRAYED
            };
            AppendMenuW(hmenu, pause_flags, ID_TRAY_PAUSE as usize, to_wide(pause_label).as_ptr());
            AppendMenuW(hmenu, MF_STRING, ID_TRAY_EXPORT as usize, to_wide("CSV 내보내기...").as_ptr());

            let auto_checked = if is_autostart_enabled(TASK_NAME) {
                MF_CHECKED
            } else {
                MF_UNCHECKED
            };
            let auto_flags = if is_admin() {
                MF_STRING | auto_checked
            } else {
                MF_STRING | auto_checked | MF_GRAYED
            };
            AppendMenuW(
                hmenu,
                auto_flags,
                ID_TRAY_AUTOSTART as usize,
                to_wide("윈도우 시작 시 자동 실행").as_ptr(),
            );

            AppendMenuW(hmenu, MF_SEPARATOR, 0, null());
            AppendMenuW(hmenu, MF_STRING, ID_TRAY_EXIT as usize, to_wide("완전 종료").as_ptr());

            let mut pt: POINT = std::mem::zeroed();
            GetCursorPos(&mut pt);
            SetForegroundWindow(self.hwnd);
            TrackPopupMenu(
                hmenu,
                TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                null(),
            );
            DestroyMenu(hmenu);
        }
    }

    fn current_filter(&self) -> QueryFilter {
        let dir_idx = unsafe { SendMessageW(self.cmb_dir, CB_GETCURSEL, 0, 0) };
        let direction = match dir_idx {
            1 => "IN",
            2 => "OUT",
            _ => "ALL",
        }
        .to_string();

        let per_idx = unsafe { SendMessageW(self.cmb_period, CB_GETCURSEL, 0, 0) };
        let days = match per_idx {
            0 => Some(1),
            1 => Some(7),
            2 => Some(30),
            _ => None,
        };

        let keyword = get_window_text(self.edt_search);
        let hide_auto =
            unsafe { SendMessageW(self.chk_hide_auto, BM_GETCHECK, 0, 0) } as usize == BST_CHECKED;

        QueryFilter {
            direction,
            days,
            keyword,
            hide_auto,
            limit: 500,
        }
    }

    fn update_status(&mut self) {
        let status = if self.sniffer.is_running() && !self.sniffer.is_paused() {
            set_window_text(self.btn_pause, "일시정지");
            unsafe { EnableWindow(self.btn_pause, 1) };
            format!(
                "● 실시간 기록 중 ({}:{})",
                self.sniffer.local_ip, self.sniffer.target_port
            )
        } else if self.sniffer.is_running() && self.sniffer.is_paused() {
            set_window_text(self.btn_pause, "기록 재개");
            unsafe { EnableWindow(self.btn_pause, 1) };
            "● 기록 일시정지됨".to_string()
        } else {
            unsafe { EnableWindow(self.btn_pause, 0) };
            let err = self.sniffer.last_error();
            if err.is_empty() {
                "● 읽기 전용 모드 (관리자 권한 필요)".to_string()
            } else {
                format!("● {err}")
            }
        };
        set_window_text(self.lbl_status, &status);

        let st = self.storage.get_stats();
        let stats_txt = format!(
            "전체 {}건 | 오늘 {}건 (수신 {} / 발신 {})",
            st.total, st.today, st.in_count, st.out_count
        );
        set_window_text(self.lbl_stats, &stats_txt);
        self.update_tray_icon();
    }

    fn refresh_list(&mut self) {
        let prev_id = self
            .selected_idx
            .and_then(|i| self.rows.get(i))
            .map(|r| r.id);

        let filter = self.current_filter();
        self.rows = self.storage.query_messages(&filter).unwrap_or_default();

        unsafe {
            SendMessageW(self.listview, LVM_DELETEALLITEMS, 0, 0);
        }

        let mut new_sel = None;
        for (idx, r) in self.rows.iter().enumerate() {
            if Some(r.id) == prev_id {
                new_sel = Some(idx);
            }
            let dir_kr = if r.direction == "IN" { "수신" } else { "발신" };
            let peer_txt = if r.peer_display != r.peer_ip {
                format!("{} ({})", r.peer_display, r.peer_ip)
            } else {
                r.peer_ip.clone()
            };
            let sender_txt = if !r.sender_nick.is_empty() {
                r.sender_nick.clone()
            } else if !r.sender_cn.is_empty() {
                r.sender_cn.clone()
            } else {
                "-".to_string()
            };
            let flat: String = r.body_text.lines().collect::<Vec<_>>().join(" ");
            let mut preview: String = flat.chars().take(120).collect();
            if r.has_image {
                preview = format!("[이미지] {preview}");
            }

            let mut w_ts = to_wide(&r.timestamp);
            let mut item: LVITEMW = unsafe { std::mem::zeroed() };
            item.mask = LVIF_TEXT;
            item.iItem = idx as i32;
            item.iSubItem = 0;
            item.pszText = w_ts.as_mut_ptr();
            unsafe {
                SendMessageW(
                    self.listview,
                    LVM_INSERTITEMW,
                    0,
                    &item as *const LVITEMW as LPARAM,
                );
            }

            let cols = [dir_kr, &peer_txt, &sender_txt, &r.msg_type, &preview];
            for (sub, val) in cols.iter().enumerate() {
                let mut w_val = to_wide(val);
                let mut sub_item: LVITEMW = unsafe { std::mem::zeroed() };
                sub_item.iSubItem = (sub + 1) as i32;
                sub_item.pszText = w_val.as_mut_ptr();
                unsafe {
                    SendMessageW(
                        self.listview,
                        LVM_SETITEMTEXTW,
                        idx as WPARAM,
                        &sub_item as *const LVITEMW as LPARAM,
                    );
                }
            }
        }

        self.selected_idx = new_sel;
        self.update_detail();
        self.update_status();
    }

    fn update_detail(&self) {
        let Some(row) = self.selected_idx.and_then(|i| self.rows.get(i)) else {
            set_window_text(
                self.lbl_detail_meta,
                "목록에서 메시지를 선택하면 전체 내용이 표시됩니다.",
            );
            set_window_text(self.edt_detail, "");
            unsafe {
                EnableWindow(self.btn_copy, 0);
                EnableWindow(self.btn_quick_alias, 0);
                EnableWindow(self.btn_open_att, 0);
            }
            return;
        };

        let dir_kr = if row.direction == "IN" { "수신" } else { "발신" };
        let sender_desc = if !row.sender_nick.is_empty() && !row.sender_cn.is_empty() {
            format!("{} ({})", row.sender_nick, row.sender_cn)
        } else if !row.sender_nick.is_empty() {
            row.sender_nick.clone()
        } else if !row.sender_cn.is_empty() {
            row.sender_cn.clone()
        } else {
            "-".to_string()
        };

        let meta = format!(
            "[{}] {}  |  상대: {} ({})  |  발신자: {}",
            dir_kr, row.timestamp, row.peer_display, row.peer_ip, sender_desc
        );
        set_window_text(self.lbl_detail_meta, &meta);

        let mut body = row.body_text.replace("\r\n", "\n").replace('\n', "\r\n");
        if !row.attachment_path.is_empty() {
            body.push_str(&format!("\r\n\r\n[저장된 첨부] {}", row.attachment_path));
        }
        set_window_text(self.edt_detail, &body);

        let has_att = !row.attachment_path.is_empty()
            && row
                .attachment_path
                .split(';')
                .any(|p| !p.is_empty() && Path::new(p).exists());

        unsafe {
            EnableWindow(self.btn_copy, 1);
            EnableWindow(self.btn_quick_alias, 1);
            EnableWindow(self.btn_open_att, if has_att { 1 } else { 0 });
        }
    }

    fn export_csv_dialog(&self, hwnd: HWND) {
        if let Some(csv_path) = show_save_csv_dialog(hwnd) {
            let f = self.current_filter();
            match self.storage.export_csv(&csv_path, &f) {
                Ok(cnt) => {
                    let msg_txt = to_wide(&format!(
                        "총 {}건을 CSV로 저장했습니다.\n{}",
                        cnt, csv_path
                    ));
                    let cap = to_wide("내보내기 완료");
                    unsafe {
                        MessageBoxW(
                            hwnd,
                            msg_txt.as_ptr(),
                            cap.as_ptr(),
                            MB_OK | MB_ICONINFORMATION,
                        );
                    }
                }
                Err(e) => {
                    let msg_txt = to_wide(&e);
                    let cap = to_wide("오류");
                    unsafe {
                        MessageBoxW(hwnd, msg_txt.as_ptr(), cap.as_ptr(), MB_OK);
                    }
                }
            }
        }
    }

    fn layout(&self, w: i32, h: i32) {
        let pad = 10;
        let inner_w = (w - pad * 2).max(200);

        unsafe {
            // Row 1: status bar
            let btn_w = 88;
            let gap = 6;
            let right_total = btn_w * 4 + gap * 3;
            let left_w = (inner_w - right_total - 10).max(200);
            let status_w = (left_w / 2).max(180);
            let stats_w = (left_w - status_w - 6).max(100);

            MoveWindow(self.lbl_status, pad, 12, status_w, 22, 1);
            MoveWindow(self.lbl_stats, pad + status_w + 6, 12, stats_w, 22, 1);

            let mut bx = w - pad - btn_w;
            MoveWindow(self.btn_refresh, bx, 8, btn_w, 26, 1);
            bx -= btn_w + gap;
            MoveWindow(self.btn_export, bx, 8, btn_w, 26, 1);
            bx -= btn_w + gap;
            MoveWindow(self.btn_alias, bx, 8, btn_w, 26, 1);
            bx -= btn_w + gap;
            MoveWindow(self.btn_pause, bx, 8, btn_w, 26, 1);

            // Row 2: filter bar
            let y2 = 42;
            let mut x = pad;
            MoveWindow(self.lbl_dir, x, y2 + 4, 34, 20, 1);
            x += 36;
            MoveWindow(self.cmb_dir, x, y2, 74, 150, 1);
            x += 82;

            MoveWindow(self.lbl_period, x, y2 + 4, 34, 20, 1);
            x += 36;
            MoveWindow(self.cmb_period, x, y2, 92, 160, 1);
            x += 100;

            MoveWindow(self.lbl_search, x, y2 + 4, 34, 20, 1);
            x += 36;
            let search_w = (inner_w - (x - pad) - 215).clamp(130, 320);
            MoveWindow(self.edt_search, x, y2, search_w, 24, 1);
            x += search_w + 6;

            MoveWindow(self.btn_reset, x, y2, 58, 24, 1);
            x += 66;

            MoveWindow(self.chk_hide_auto, x, y2 + 2, 145, 22, 1);

            // Split: ListView (top 58%) + Detail (bottom 42%) + subtle footer
            let footer_h = 18;
            let body_top = 74;
            let body_h = (h - body_top - pad - footer_h).max(150);
            let list_h = ((body_h as f32) * 0.58) as i32;
            let detail_top = body_top + list_h + 8;
            let detail_h = (h - detail_top - pad - footer_h).max(70);

            MoveWindow(self.listview, pad, body_top, inner_w, list_h, 1);

            let fixed_cols = 142 + 52 + 150 + 135 + 52 + 24;
            let preview_w = (inner_w - fixed_cols).max(160);
            SendMessageW(self.listview, LVM_SETCOLUMNWIDTH, 5, preview_w as LPARAM);

            // Detail meta + buttons
            let d_btn_w = 88;
            let d_right = d_btn_w * 3 + gap * 2;
            MoveWindow(
                self.lbl_detail_meta,
                pad,
                detail_top + 4,
                (inner_w - d_right - 8).max(160),
                20,
                1,
            );
            let mut dbx = w - pad - d_btn_w;
            MoveWindow(self.btn_open_att, dbx, detail_top, d_btn_w, 24, 1);
            dbx -= d_btn_w + gap;
            MoveWindow(self.btn_quick_alias, dbx, detail_top, d_btn_w, 24, 1);
            dbx -= d_btn_w + gap;
            MoveWindow(self.btn_copy, dbx, detail_top, d_btn_w, 24, 1);

            MoveWindow(
                self.edt_detail,
                pad,
                detail_top + 30,
                inner_w,
                (detail_h - 30).max(50),
                1,
            );

            MoveWindow(self.lbl_credit, pad, h - footer_h - 4, inner_w, 16, 1);
        }
    }
}

// =========================================================================
// Simple Modal Input Dialog (IP + Alias)
// =========================================================================

struct AliasDialogResult {
    ip_hwnd: HWND,
    alias_hwnd: HWND,
    ip: String,
    alias: String,
    accepted: bool,
    done: bool,
}

unsafe extern "system" fn alias_dlg_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let state_ptr = GetWindowLongW(hwnd, GWLP_USERDATA) as *mut AliasDialogResult;
    match msg {
        WM_COMMAND => {
            let id = (wparam & 0xFFFF) as i32;
            if !state_ptr.is_null() {
                let st = &mut *state_ptr;
                if id == 1 {
                    st.ip = get_window_text(st.ip_hwnd);
                    st.alias = get_window_text(st.alias_hwnd);
                    st.accepted = true;
                    st.done = true;
                    DestroyWindow(hwnd);
                    return 0;
                } else if id == 2 {
                    st.accepted = false;
                    st.done = true;
                    DestroyWindow(hwnd);
                    return 0;
                }
            }
            0
        }
        WM_CLOSE => {
            if !state_ptr.is_null() {
                (*state_ptr).done = true;
            }
            DestroyWindow(hwnd);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn show_alias_dialog(
    parent: HWND,
    font: HFONT,
    init_ip: &str,
    init_alias: &str,
) -> Option<(String, String)> {
    unsafe {
        let hinst = GetModuleHandleW(null());
        let cls_name = to_wide("XPopupAliasDlgClass");
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(alias_dlg_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: null_mut(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_BTNFACE + 1) as HBRUSH,
            lpszMenuName: null(),
            lpszClassName: cls_name.as_ptr(),
        };
        RegisterClassW(&wc);

        let dlg = CreateWindowExW(
            0,
            cls_name.as_ptr(),
            to_wide("상대 PC 별칭 설정").as_ptr(),
            WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            360,
            185,
            parent,
            null_mut(),
            hinst,
            null(),
        );
        if dlg.is_null() {
            return None;
        }

        let static_cls = to_wide("STATIC");
        let edit_cls = to_wide("EDIT");
        let btn_cls = to_wide("BUTTON");

        let l1 = CreateWindowExW(
            0,
            static_cls.as_ptr(),
            to_wide("상대 IP 주소 (예: 192.168.0.125):").as_ptr(),
            WS_CHILD | WS_VISIBLE | SS_LEFT,
            14,
            14,
            320,
            18,
            dlg,
            null_mut(),
            hinst,
            null(),
        );
        let e1 = CreateWindowExW(
            WS_EX_CLIENTEDGE,
            edit_cls.as_ptr(),
            to_wide(init_ip).as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32,
            14,
            34,
            318,
            24,
            dlg,
            null_mut(),
            hinst,
            null(),
        );

        let l2 = CreateWindowExW(
            0,
            static_cls.as_ptr(),
            to_wide("표시 별칭 (예: 5진료실, 비우면 자동인식):").as_ptr(),
            WS_CHILD | WS_VISIBLE | SS_LEFT,
            14,
            68,
            320,
            18,
            dlg,
            null_mut(),
            hinst,
            null(),
        );
        let e2 = CreateWindowExW(
            WS_EX_CLIENTEDGE,
            edit_cls.as_ptr(),
            to_wide(init_alias).as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32,
            14,
            88,
            318,
            24,
            dlg,
            null_mut(),
            hinst,
            null(),
        );

        let b_ok = CreateWindowExW(
            0,
            btn_cls.as_ptr(),
            to_wide("저장").as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
            168,
            122,
            78,
            26,
            dlg,
            1 as _,
            hinst,
            null(),
        );
        let b_cancel = CreateWindowExW(
            0,
            btn_cls.as_ptr(),
            to_wide("취소").as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
            254,
            122,
            78,
            26,
            dlg,
            2 as _,
            hinst,
            null(),
        );

        for h in [l1, e1, l2, e2, b_ok, b_cancel] {
            set_font(h, font);
        }

        let mut res = AliasDialogResult {
            ip_hwnd: e1,
            alias_hwnd: e2,
            ip: String::new(),
            alias: String::new(),
            accepted: false,
            done: false,
        };
        SetWindowLongW(dlg, GWLP_USERDATA, &mut res as *mut AliasDialogResult as i32);
        EnableWindow(parent, 0);
        SetFocus(if init_ip.is_empty() { e1 } else { e2 });

        let mut msg: MSG = std::mem::zeroed();
        while !res.done && GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        EnableWindow(parent, 1);
        SetFocus(parent);

        if res.accepted && !res.ip.trim().is_empty() {
            Some((res.ip.trim().to_string(), res.alias.trim().to_string()))
        } else {
            None
        }
    }
}

fn show_save_csv_dialog(parent: HWND) -> Option<String> {
    unsafe {
        let mut file_buf = vec![0u16; MAX_PATH as usize * 2];
        let default_name = to_wide("xpopup_messages.csv");
        file_buf[..default_name.len()].copy_from_slice(&default_name);

        let filter: Vec<u16> = "CSV 파일 (*.csv)\0*.csv\0모든 파일 (*.*)\0*.*\0\0"
            .encode_utf16()
            .collect();
        let def_ext = to_wide("csv");

        let mut ofn: OPENFILENAMEW = std::mem::zeroed();
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = parent;
        ofn.lpstrFilter = filter.as_ptr();
        ofn.lpstrFile = file_buf.as_mut_ptr();
        ofn.nMaxFile = file_buf.len() as u32;
        ofn.lpstrDefExt = def_ext.as_ptr();
        ofn.Flags = OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST;

        if GetSaveFileNameW(&mut ofn) != 0 {
            let end = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
            Some(String::from_utf16_lossy(&file_buf[..end]))
        } else {
            None
        }
    }
}

unsafe extern "system" fn main_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongW(hwnd, GWLP_USERDATA) as *mut AppState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let state = &mut *ptr;

    // Re-add tray icon automatically if Windows Explorer restarts
    if state.wm_taskbar_created != 0 && msg == state.wm_taskbar_created {
        state.tray_added = false;
        state.add_tray_icon();
        return 0;
    }

    match msg {
        WM_CTLCOLORSTATIC => {
            if (lparam as HWND) == state.lbl_credit {
                let hdc = wparam as HDC;
                SetTextColor(hdc, 0x0080726B); // muted slate grey (#6B7280)
                SetBkMode(hdc, TRANSPARENT as i32);
                return GetSysColorBrush(COLOR_BTNFACE as i32) as LRESULT;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_GETMINMAXINFO => {
            let mmi = &mut *(lparam as *mut MINMAXINFO);
            mmi.ptMinTrackSize = POINT { x: 780, y: 500 };
            0
        }
        WM_SIZE => {
            let w = (lparam & 0xFFFF) as i32;
            let h = ((lparam >> 16) & 0xFFFF) as i32;
            if w > 0 && h > 0 {
                state.layout(w, h);
            }
            0
        }
        WM_NEW_MESSAGE => {
            state.refresh_list();
            0
        }
        WM_SNIFFER_ERROR => {
            state.update_status();
            0
        }
        WM_SHOW_EXISTING => {
            state.show_window_foreground();
            0
        }
        WM_TRAY_ICON => {
            let ev = (lparam & 0xFFFF) as u32;
            match ev {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                    state.show_window_foreground();
                }
                WM_RBUTTONUP | WM_CONTEXTMENU => {
                    state.show_tray_menu();
                }
                _ => {}
            }
            0
        }
        WM_TIMER => {
            if wparam == TIMER_SEARCH_DEBOUNCE {
                KillTimer(hwnd, TIMER_SEARCH_DEBOUNCE);
                state.refresh_list();
            }
            0
        }
        WM_COMMAND => {
            let ctrl_id = (wparam & 0xFFFF) as i32;
            let code = ((wparam >> 16) & 0xFFFF) as u32;
            match ctrl_id {
                ID_TRAY_TOGGLE_SHOW => {
                    if IsWindowVisible(hwnd) != 0 {
                        ShowWindow(hwnd, SW_HIDE);
                    } else {
                        state.show_window_foreground();
                    }
                }
                ID_TRAY_PAUSE | ID_BTN_PAUSE => {
                    state.sniffer.toggle_pause();
                    state.update_status();
                }
                ID_TRAY_EXPORT | ID_BTN_EXPORT => {
                    state.show_window_foreground();
                    state.export_csv_dialog(hwnd);
                }
                ID_TRAY_AUTOSTART => {
                    if is_autostart_enabled(TASK_NAME) {
                        match disable_autostart(TASK_NAME) {
                            Ok(()) => {
                                let _ = state.storage.set_setting("autostart_configured", "disabled");
                                state.show_tray_balloon(
                                    "X-PopUp 수발신 기록기",
                                    "윈도우 시작 시 자동 실행이 해제되었습니다.",
                                );
                            }
                            Err(e) => {
                                let msg_txt = to_wide(&e);
                                let cap = to_wide("오류");
                                MessageBoxW(hwnd, msg_txt.as_ptr(), cap.as_ptr(), MB_OK);
                            }
                        }
                    } else {
                        match enable_autostart(TASK_NAME) {
                            Ok(_) => {
                                let _ = state.storage.set_setting("autostart_configured", "enabled");
                                state.show_tray_balloon(
                                    "X-PopUp 수발신 기록기",
                                    "윈도우 시작 시 작업 트레이로 자동 실행되도록 등록되었습니다.",
                                );
                            }
                            Err(e) => {
                                let msg_txt = to_wide(&e);
                                let cap = to_wide("오류");
                                MessageBoxW(hwnd, msg_txt.as_ptr(), cap.as_ptr(), MB_OK);
                            }
                        }
                    }
                }
                ID_TRAY_EXIT => {
                    state.sniffer.stop();
                    state.remove_tray_icon();
                    DestroyWindow(hwnd);
                }
                ID_BTN_REFRESH => {
                    state.refresh_list();
                }
                ID_BTN_RESET => {
                    SendMessageW(state.cmb_dir, CB_SETCURSEL, 0, 0);
                    SendMessageW(state.cmb_period, CB_SETCURSEL, 1, 0);
                    set_window_text(state.edt_search, "");
                    SendMessageW(state.chk_hide_auto, BM_SETCHECK, BST_UNCHECKED, 0);
                    state.refresh_list();
                }
                ID_CHK_HIDE_AUTO => {
                    state.refresh_list();
                }
                ID_CMB_DIR | ID_CMB_PERIOD if code == CBN_SELCHANGE => {
                    state.refresh_list();
                }
                ID_EDT_SEARCH if code == EN_CHANGE => {
                    SetTimer(hwnd, TIMER_SEARCH_DEBOUNCE, 220, None);
                }
                ID_BTN_COPY => {
                    if let Some(row) = state.selected_idx.and_then(|i| state.rows.get(i)) {
                        copy_to_clipboard(hwnd, &row.body_text);
                    }
                }
                ID_BTN_OPEN_ATT => {
                    if let Some(row) = state.selected_idx.and_then(|i| state.rows.get(i)) {
                        if let Some(first) = row.attachment_path.split(';').next() {
                            if !first.is_empty() && Path::new(first).exists() {
                                let w_open = to_wide("open");
                                let w_path = to_wide(first);
                                ShellExecuteW(
                                    hwnd,
                                    w_open.as_ptr(),
                                    w_path.as_ptr(),
                                    null(),
                                    null(),
                                    SW_SHOW,
                                );
                            }
                        }
                    }
                }
                ID_BTN_ALIAS | ID_BTN_QUICK_ALIAS => {
                    let (init_ip, init_alias) =
                        if let Some(row) = state.selected_idx.and_then(|i| state.rows.get(i)) {
                            let al = if row.peer_display != row.peer_ip {
                                row.peer_display.clone()
                            } else {
                                String::new()
                            };
                            (row.peer_ip.clone(), al)
                        } else {
                            (String::new(), String::new())
                        };
                    if let Some((ip, alias)) =
                        show_alias_dialog(hwnd, state.font_normal, &init_ip, &init_alias)
                    {
                        let _ = state.storage.set_peer_alias(&ip, &alias);
                        state.refresh_list();
                    }
                }
                _ => {}
            }
            0
        }
        WM_NOTIFY => {
            let hdr = &*(lparam as *const NMHDR);
            if hdr.idFrom as i32 == ID_LISTVIEW {
                if hdr.code == LVN_ITEMCHANGED {
                    let nmlv = &*(lparam as *const NMLISTVIEW);
                    if (nmlv.uNewState & 0x0002) != 0 && nmlv.iItem >= 0 {
                        state.selected_idx = Some(nmlv.iItem as usize);
                        state.update_detail();
                    }
                } else if hdr.code == NM_DBLCLK {
                    if let Some(row) = state.selected_idx.and_then(|i| state.rows.get(i)) {
                        copy_to_clipboard(hwnd, &row.body_text);
                    }
                } else if hdr.code == NM_CUSTOMDRAW {
                    let cd = &mut *(lparam as *mut NMLVCUSTOMDRAW);
                    match cd.nmcd.dwDrawStage {
                        CDDS_PREPAINT => return CDRF_NOTIFYITEMDRAW as LRESULT,
                        CDDS_ITEMPREPAINT => {
                            let idx = cd.nmcd.dwItemSpec;
                            if let Some(row) = state.rows.get(idx) {
                                cd.clrTextBk = if row.direction == "IN" {
                                    0x00FFF7F0 as COLORREF
                                } else {
                                    0x00F4FBF4 as COLORREF
                                };
                            }
                            return CDRF_NEWFONT as LRESULT;
                        }
                        _ => return CDRF_DODEFAULT as LRESULT,
                    }
                }
            }
            0
        }
        WM_CLOSE => {
            // Hide to system tray so background recording continues uninterrupted.
            // User can fully exit via Tray right-click -> "완전 종료".
            ShowWindow(hwnd, SW_HIDE);
            if !state.shown_hide_balloon {
                state.shown_hide_balloon = true;
                state.show_tray_balloon(
                    "X-PopUp 수발신 기록기",
                    "작업 트레이에서 계속 기록 중입니다. 완전 종료는 트레이 아이콘 우클릭 → [완전 종료]를 선택하세요.",
                );
            }
            0
        }
        WM_DESTROY => {
            state.remove_tray_icon();
            DestroyIcon(state.icon_active_big);
            DestroyIcon(state.icon_active_small);
            DestroyIcon(state.icon_paused_small);
            DestroyIcon(state.icon_readonly_small);
            DeleteObject(state.font_normal as _);
            DeleteObject(state.font_bold as _);
            DeleteObject(state.font_detail as _);
            DeleteObject(state.font_small as _);
            DeleteObject(state.bg_brush as _);
            SetWindowLongW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(ptr));
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub fn run_gui(
    storage: Arc<MessageStorage>,
    sniffer: Arc<SnifferHandle>,
    start_in_tray: bool,
) -> i32 {
    unsafe {
        SetProcessDPIAware();

        let icc = windows_sys::Win32::UI::Controls::INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<windows_sys::Win32::UI::Controls::INITCOMMONCONTROLSEX>()
                as u32,
            dwICC: ICC_LISTVIEW_CLASSES | ICC_STANDARD_CLASSES,
        };
        InitCommonControlsEx(&icc);

        let icon_active_big = create_hicon(32, IconMode::Active);
        let icon_active_small = create_hicon(32, IconMode::Active);
        let icon_paused_small = create_hicon(32, IconMode::Paused);
        let icon_readonly_small = create_hicon(32, IconMode::ReadOnly);

        let hinst = GetModuleHandleW(null());
        let cls_name = to_wide(MAIN_WND_CLASS);
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(main_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: icon_active_big,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_BTNFACE + 1) as HBRUSH,
            lpszMenuName: null(),
            lpszClassName: cls_name.as_ptr(),
        };
        RegisterClassW(&wc);

        let title = to_wide(&format!(
            "X-PopUp 수발신 기록기 ({}:{})",
            sniffer.local_ip, sniffer.target_port
        ));
        let hwnd = CreateWindowExW(
            0,
            cls_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1000,
            680,
            null_mut(),
            null_mut(),
            hinst,
            null(),
        );
        if hwnd.is_null() {
            return 1;
        }

        SendMessageW(hwnd, WM_SETICON, ICON_BIG as WPARAM, icon_active_big as LPARAM);
        SendMessageW(hwnd, WM_SETICON, ICON_SMALL as WPARAM, icon_active_small as LPARAM);

        let font_face = to_wide("Malgun Gothic");
        let font_normal = CreateFontW(
            -13,
            0,
            0,
            0,
            FW_NORMAL as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            CLEARTYPE_QUALITY as u32,
            (DEFAULT_PITCH | FF_SWISS) as u32,
            font_face.as_ptr(),
        );
        let font_bold = CreateFontW(
            -13,
            0,
            0,
            0,
            FW_BOLD as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            CLEARTYPE_QUALITY as u32,
            (DEFAULT_PITCH | FF_SWISS) as u32,
            font_face.as_ptr(),
        );
        let font_detail = CreateFontW(
            -14,
            0,
            0,
            0,
            FW_NORMAL as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            CLEARTYPE_QUALITY as u32,
            (DEFAULT_PITCH | FF_SWISS) as u32,
            font_face.as_ptr(),
        );
        let font_small = CreateFontW(
            -11,
            0,
            0,
            0,
            FW_NORMAL as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            CLEARTYPE_QUALITY as u32,
            (DEFAULT_PITCH | FF_SWISS) as u32,
            font_face.as_ptr(),
        );
        let bg_brush = CreateSolidBrush(0x00F5F5F5);

        let static_cls = to_wide("STATIC");
        let btn_cls = to_wide("BUTTON");
        let cmb_cls = to_wide("COMBOBOX");
        let edit_cls = to_wide("EDIT");

        let mk_ctrl = |ex: u32, cls: &[u16], text: &str, style: u32, id: i32| -> HWND {
            CreateWindowExW(
                ex,
                cls.as_ptr(),
                to_wide(text).as_ptr(),
                WS_CHILD | WS_VISIBLE | style,
                0,
                0,
                10,
                10,
                hwnd,
                id as _,
                hinst,
                null(),
            )
        };

        let lbl_status = mk_ctrl(0, &static_cls, "초기화 중...", SS_LEFT, 0);
        let lbl_stats = mk_ctrl(0, &static_cls, "", SS_LEFT, 0);
        let btn_pause = mk_ctrl(0, &btn_cls, "일시정지", WS_TABSTOP | BS_PUSHBUTTON as u32, ID_BTN_PAUSE);
        let btn_alias = mk_ctrl(0, &btn_cls, "별칭 설정", WS_TABSTOP | BS_PUSHBUTTON as u32, ID_BTN_ALIAS);
        let btn_export = mk_ctrl(0, &btn_cls, "CSV 내보내기", WS_TABSTOP | BS_PUSHBUTTON as u32, ID_BTN_EXPORT);
        let btn_refresh = mk_ctrl(0, &btn_cls, "새로고침", WS_TABSTOP | BS_PUSHBUTTON as u32, ID_BTN_REFRESH);

        let lbl_dir = mk_ctrl(0, &static_cls, "구분:", SS_LEFT, 0);
        let cmb_dir = mk_ctrl(0, &cmb_cls, "", WS_TABSTOP | CBS_DROPDOWNLIST as u32, ID_CMB_DIR);
        for s in ["전체", "수신", "발신"] {
            let w = to_wide(s);
            SendMessageW(cmb_dir, CB_ADDSTRING, 0, w.as_ptr() as LPARAM);
        }
        SendMessageW(cmb_dir, CB_SETCURSEL, 0, 0);

        let lbl_period = mk_ctrl(0, &static_cls, "기간:", SS_LEFT, 0);
        let cmb_period = mk_ctrl(0, &cmb_cls, "", WS_TABSTOP | CBS_DROPDOWNLIST as u32, ID_CMB_PERIOD);
        for s in ["오늘", "최근 7일", "최근 30일", "전체 기간"] {
            let w = to_wide(s);
            SendMessageW(cmb_period, CB_ADDSTRING, 0, w.as_ptr() as LPARAM);
        }
        SendMessageW(cmb_period, CB_SETCURSEL, 1, 0);

        let lbl_search = mk_ctrl(0, &static_cls, "검색:", SS_LEFT, 0);
        let edt_search = mk_ctrl(
            WS_EX_CLIENTEDGE,
            &edit_cls,
            "",
            WS_TABSTOP | ES_AUTOHSCROLL as u32,
            ID_EDT_SEARCH,
        );
        let btn_reset = mk_ctrl(0, &btn_cls, "초기화", WS_TABSTOP | BS_PUSHBUTTON as u32, ID_BTN_RESET);
        let chk_hide_auto = mk_ctrl(
            0,
            &btn_cls,
            "자동발신(AI) 숨기기",
            WS_TABSTOP | BS_AUTOCHECKBOX as u32,
            ID_CHK_HIDE_AUTO,
        );

        let listview = CreateWindowExW(
            WS_EX_CLIENTEDGE,
            WC_LISTVIEWW,
            to_wide("").as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | LVS_REPORT | LVS_SINGLESEL | LVS_SHOWSELALWAYS,
            0,
            0,
            100,
            100,
            hwnd,
            ID_LISTVIEW as _,
            hinst,
            null(),
        );
        SendMessageW(
            listview,
            LVM_SETEXTENDEDLISTVIEWSTYLE,
            0,
            (LVS_EX_FULLROWSELECT | LVS_EX_GRIDLINES | LVS_EX_DOUBLEBUFFER) as LPARAM,
        );

        let col_defs = [
            ("시간", 142, LVCFMT_LEFT),
            ("구분", 52, LVCFMT_CENTER),
            ("상대방", 150, LVCFMT_LEFT),
            ("발신자", 135, LVCFMT_LEFT),
            ("유형", 52, LVCFMT_CENTER),
            ("내용 미리보기", 380, LVCFMT_LEFT),
        ];
        for (idx, (name, width, fmt)) in col_defs.iter().enumerate() {
            let mut w_name = to_wide(name);
            let col = LVCOLUMNW {
                mask: LVCF_FMT | LVCF_WIDTH | LVCF_TEXT | LVCF_SUBITEM,
                fmt: *fmt,
                cx: *width,
                pszText: w_name.as_mut_ptr(),
                cchTextMax: 0,
                iSubItem: idx as i32,
                iImage: 0,
                iOrder: 0,
                cxMin: 0,
                cxDefault: 0,
                cxIdeal: 0,
            };
            SendMessageW(
                listview,
                LVM_INSERTCOLUMNW,
                idx as WPARAM,
                &col as *const LVCOLUMNW as LPARAM,
            );
        }

        let lbl_detail_meta = mk_ctrl(
            0,
            &static_cls,
            "목록에서 메시지를 선택하면 전체 내용이 표시됩니다.",
            SS_LEFT,
            0,
        );
        let btn_copy = mk_ctrl(
            0,
            &btn_cls,
            "본문 복사",
            WS_TABSTOP | WS_DISABLED | BS_PUSHBUTTON as u32,
            ID_BTN_COPY,
        );
        let btn_quick_alias = mk_ctrl(
            0,
            &btn_cls,
            "상대 별칭",
            WS_TABSTOP | WS_DISABLED | BS_PUSHBUTTON as u32,
            ID_BTN_QUICK_ALIAS,
        );
        let btn_open_att = mk_ctrl(
            0,
            &btn_cls,
            "첨부 열기",
            WS_TABSTOP | WS_DISABLED | BS_PUSHBUTTON as u32,
            ID_BTN_OPEN_ATT,
        );
        let edt_detail = mk_ctrl(
            WS_EX_CLIENTEDGE,
            &edit_cls,
            "",
            WS_VSCROLL | WS_BORDER | (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32,
            ID_EDT_DETAIL,
        );
        let lbl_credit = mk_ctrl(0, &static_cls, "Created by Dr.Joo", SS_RIGHT, 0);

        for h in [
            lbl_stats,
            btn_pause,
            btn_alias,
            btn_export,
            btn_refresh,
            lbl_dir,
            cmb_dir,
            lbl_period,
            cmb_period,
            lbl_search,
            edt_search,
            btn_reset,
            chk_hide_auto,
            listview,
            btn_copy,
            btn_quick_alias,
            btn_open_att,
        ] {
            set_font(h, font_normal);
        }
        set_font(lbl_status, font_bold);
        set_font(lbl_detail_meta, font_bold);
        set_font(edt_detail, font_detail);
        set_font(lbl_credit, font_small);

        let _ = GetStockObject(WHITE_BRUSH);
        let wm_taskbar_created = RegisterWindowMessageW(to_wide("TaskbarCreated").as_ptr());

        sniffer.set_notify_hwnd(hwnd);
        let _ = sniffer.start(storage.clone(), None);

        let mut state = Box::new(AppState {
            hwnd,
            storage,
            sniffer,
            font_normal,
            font_bold,
            font_detail,
            font_small,
            bg_brush,
            icon_active_big,
            icon_active_small,
            icon_paused_small,
            icon_readonly_small,
            wm_taskbar_created,
            tray_added: false,
            shown_hide_balloon: false,
            lbl_status,
            lbl_stats,
            btn_pause,
            btn_alias,
            btn_export,
            btn_refresh,
            lbl_dir,
            cmb_dir,
            lbl_period,
            cmb_period,
            lbl_search,
            edt_search,
            btn_reset,
            chk_hide_auto,
            listview,
            lbl_detail_meta,
            btn_copy,
            btn_quick_alias,
            btn_open_att,
            edt_detail,
            lbl_credit,
            rows: Vec::new(),
            selected_idx: None,
        });

        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        state.layout(rc.right - rc.left, rc.bottom - rc.top);
        state.add_tray_icon();
        state.refresh_list();

        let state_ptr = Box::into_raw(state);
        SetWindowLongW(hwnd, GWLP_USERDATA, state_ptr as i32);

        if start_in_tray {
            ShowWindow(hwnd, SW_HIDE);
        } else {
            ShowWindow(hwnd, SW_SHOW);
        }

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        0
    }
}
