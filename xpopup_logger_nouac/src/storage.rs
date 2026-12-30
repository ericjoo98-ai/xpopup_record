//! Pure-Rust crash-safe TSV storage (zero external DLLs, works on Win7/8/10/11).
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::Mutex;

use windows_sys::Win32::Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS, SYSTEMTIME};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegEnumValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, REG_SZ,
};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;

#[derive(Debug, Clone)]
pub struct CapturedEvent {
    pub direction: String,   // "IN" or "OUT"
    pub peer_ip: String,     // IP or recipient name key
    pub peer_name: String,   // Parsed nickname from title
    pub sender_nick: String, // Sender display name
    pub msg_type: String,    // "TEXT"
    pub body_text: String,
    pub dedup_key: String,
}

pub fn now_local_string() -> String {
    let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut st) };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
    )
}

fn today_prefix() -> String {
    let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut st) };
    format!("{:04}-{:02}-{:02}", st.wYear, st.wMonth, st.wDay)
}

fn parse_ts_seconds(ts: &str) -> Option<i64> {
    if ts.len() < 19 {
        return None;
    }
    let y: i64 = ts[0..4].parse().ok()?;
    let mo: i64 = ts[5..7].parse().ok()?;
    let d: i64 = ts[8..10].parse().ok()?;
    let h: i64 = ts[11..13].parse().ok()?;
    let mi: i64 = ts[14..16].parse().ok()?;
    let s: i64 = ts[17..19].parse().ok()?;
    let y_adj = if mo <= 2 { y - 1 } else { y };
    let era = y_adj.div_euclid(400);
    let yoe = y_adj - era * 400;
    let m_adj = if mo > 2 { mo - 3 } else { mo + 9 };
    let doy = (153 * m_adj + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(days * 86400 + h * 3600 + mi * 60 + s)
}

fn cutoff_string_days(days: i64) -> String {
    let now = now_local_string();
    let Some(now_sec) = parse_ts_seconds(&now) else {
        return format!("{} 00:00:00", today_prefix());
    };
    let day_num = now_sec.div_euclid(86400) - (days - 1).max(0);
    let z = day_num + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y_final = if m <= 2 { y + 1 } else { y };
    format!("{:04}-{:02}-{:02} 00:00:00", y_final, m, d)
}

fn escape_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out
}

fn unescape_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

#[derive(Debug, Clone)]
pub struct MessageRow {
    pub id: i64,
    pub timestamp: String,
    pub direction: String,
    pub peer_ip: String,
    pub peer_display: String,
    pub sender_nick: String,
    pub msg_type: String,
    pub body_text: String,
    pub dedup_key: String,
}

#[derive(Debug, Clone, Default)]
pub struct PeerRow {
    pub ip: String,
    pub alias: String,
    pub last_nick: String,
}

#[derive(Debug, Clone, Default)]
pub struct Stats {
    pub total: i64,
    pub today: i64,
    pub in_count: i64,
    pub out_count: i64,
}

#[derive(Debug, Clone, Default)]
pub struct QueryFilter {
    pub direction: String,
    pub days: Option<i64>,
    pub keyword: String,
    pub hide_auto: bool,
    pub limit: i64,
}

struct StoreInner {
    messages: Vec<MessageRow>,
    peers: HashMap<String, PeerRow>,
    settings: HashMap<String, String>,
    next_id: i64,
}

pub struct MessageStorage {
    inner: Mutex<StoreInner>,
    pub db_path: PathBuf,
    peers_path: PathBuf,
    settings_path: PathBuf,
}

impl MessageStorage {
    pub fn open<P: AsRef<Path>>(db_path: P) -> Result<Self, String> {
        let mut db_path = db_path.as_ref().to_path_buf();
        if db_path.extension().and_then(|e| e.to_str()) == Some("db") {
            db_path.set_extension("tsv");
        }
        let parent = db_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        fs::create_dir_all(&parent).map_err(|e| format!("데이터 폴더 생성 실패: {e}"))?;

        let peers_path = parent.join("peers.tsv");
        let settings_path = parent.join("settings.tsv");

        if !db_path.exists() {
            fs::write(&db_path, b"").map_err(|e| format!("기록 파일 생성 실패: {e}"))?;
        }

        let mut inner = StoreInner {
            messages: Vec::new(),
            peers: HashMap::new(),
            settings: HashMap::new(),
            next_id: 1,
        };

        if let Ok(content) = fs::read_to_string(&peers_path) {
            for line in content.lines() {
                let cols: Vec<&str> = line.split('\t').collect();
                if cols.len() >= 3 && !cols[0].is_empty() {
                    let ip = unescape_field(cols[0]);
                    inner.peers.insert(
                        ip.clone(),
                        PeerRow {
                            ip,
                            alias: unescape_field(cols[1]),
                            last_nick: unescape_field(cols[2]),
                        },
                    );
                }
            }
        }

        if let Ok(content) = fs::read_to_string(&settings_path) {
            for line in content.lines() {
                if let Some((k, v)) = line.split_once('\t') {
                    inner.settings.insert(unescape_field(k), unescape_field(v));
                }
            }
        }

        if let Ok(content) = fs::read_to_string(&db_path) {
            for line in content.lines() {
                if line.is_empty() {
                    continue;
                }
                let cols: Vec<&str> = line.split('\t').collect();
                if cols.len() < 8 {
                    continue;
                }
                let id: i64 = cols[0].parse().unwrap_or(inner.next_id);
                if id >= inner.next_id {
                    inner.next_id = id + 1;
                }
                let peer_ip = unescape_field(cols[3]);
                inner.messages.push(MessageRow {
                    id,
                    timestamp: unescape_field(cols[1]),
                    direction: unescape_field(cols[2]),
                    peer_ip: peer_ip.clone(),
                    peer_display: peer_ip,
                    sender_nick: unescape_field(cols[4]),
                    msg_type: unescape_field(cols[5]),
                    body_text: unescape_field(cols[6]),
                    dedup_key: unescape_field(cols[7]),
                });
            }
        }

        let store = Self {
            inner: Mutex::new(inner),
            db_path,
            peers_path,
            settings_path,
        };
        store.sync_from_xpopup_registry();
        Ok(store)
    }

    /// Read X-PopUp's own `HKCU\Software\XWinPoP\ConnectNameLIST` registry map
    /// (IP / PC name -> X-PopUp nickname) and merge into `peers.last_nick`
    /// without overwriting any user-edited `alias`.
    pub fn sync_from_xpopup_registry(&self) -> usize {
        let subkey: Vec<u16> = r"Software\XWinPoP\ConnectNameLIST"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut pairs: Vec<(String, String)> = Vec::new();
        unsafe {
            let mut hkey: HKEY = null_mut();
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                0,
                KEY_QUERY_VALUE,
                &mut hkey,
            ) != ERROR_SUCCESS
            {
                return 0;
            }
            let mut idx: u32 = 0;
            let mut name_buf = vec![0u16; 256];
            let mut data_buf = vec![0u8; 1024];
            loop {
                let mut name_len = name_buf.len() as u32;
                let mut data_len = data_buf.len() as u32;
                let mut val_type: u32 = 0;
                let rc = RegEnumValueW(
                    hkey,
                    idx,
                    name_buf.as_mut_ptr(),
                    &mut name_len,
                    null_mut(),
                    &mut val_type,
                    data_buf.as_mut_ptr(),
                    &mut data_len,
                );
                if rc == ERROR_NO_MORE_ITEMS {
                    break;
                }
                idx += 1;
                if rc != ERROR_SUCCESS || val_type != REG_SZ {
                    continue;
                }
                let key_str = String::from_utf16_lossy(&name_buf[..name_len as usize])
                    .trim()
                    .to_string();
                let u16_len = (data_len as usize) / 2;
                let mut wdata = Vec::with_capacity(u16_len);
                for chunk in data_buf[..u16_len * 2].chunks_exact(2) {
                    let ch = u16::from_le_bytes([chunk[0], chunk[1]]);
                    if ch == 0 {
                        break;
                    }
                    wdata.push(ch);
                }
                let val_str = String::from_utf16_lossy(&wdata).trim().to_string();
                if !key_str.is_empty() && !val_str.is_empty() && key_str != val_str {
                    pairs.push((key_str, val_str));
                }
            }
            RegCloseKey(hkey);
        }

        if pairs.is_empty() {
            return 0;
        }
        let mut guard = self.inner.lock().unwrap();
        let mut updated = 0usize;
        for (k, nick) in pairs {
            let entry = guard.peers.entry(k.clone()).or_insert_with(|| PeerRow {
                ip: k,
                ..Default::default()
            });
            if entry.last_nick != nick {
                entry.last_nick = nick;
                updated += 1;
            }
        }
        if updated > 0 {
            let _ = self.flush_peers(&guard.peers);
        }
        updated
    }

    fn peer_display_of(peers: &HashMap<String, PeerRow>, peer_ip: &str) -> String {
        if let Some(p) = peers.get(peer_ip) {
            if !p.alias.is_empty() {
                return p.alias.clone();
            }
            if !p.last_nick.is_empty() {
                return p.last_nick.clone();
            }
        }
        // Case-insensitive fallback (e.g. "dr5joo" vs "DR5JOO" in ConnectNameLIST)
        for (k, p) in peers {
            if k.eq_ignore_ascii_case(peer_ip) {
                if !p.alias.is_empty() {
                    return p.alias.clone();
                }
                if !p.last_nick.is_empty() {
                    return p.last_nick.clone();
                }
            }
        }
        peer_ip.to_string()
    }

    fn flush_peers(&self, peers: &HashMap<String, PeerRow>) -> Result<(), String> {
        let mut buf = String::new();
        let mut keys: Vec<&String> = peers.keys().collect();
        keys.sort();
        for k in keys {
            let p = &peers[k];
            buf.push_str(&format!(
                "{}\t{}\t{}\n",
                escape_field(&p.ip),
                escape_field(&p.alias),
                escape_field(&p.last_nick),
            ));
        }
        fs::write(&self.peers_path, buf.as_bytes()).map_err(|e| format!("별칭 저장 실패: {e}"))
    }

    fn flush_settings(&self, settings: &HashMap<String, String>) -> Result<(), String> {
        let mut buf = String::new();
        for (k, v) in settings {
            buf.push_str(&format!("{}\t{}\n", escape_field(k), escape_field(v)));
        }
        fs::write(&self.settings_path, buf.as_bytes()).map_err(|e| format!("설정 저장 실패: {e}"))
    }

    pub fn save_message(&self, msg: &CapturedEvent, ts_override: Option<&str>) -> Result<Option<i64>, String> {
        let ts = ts_override
            .map(|s| s.to_string())
            .unwrap_or_else(now_local_string);

        let mut guard = self.inner.lock().unwrap();

        if !msg.dedup_key.is_empty() {
            if let Some(prev) = guard
                .messages
                .iter()
                .rev()
                .take(50)
                .find(|m| m.dedup_key == msg.dedup_key)
            {
                if let (Some(a), Some(b)) = (parse_ts_seconds(&prev.timestamp), parse_ts_seconds(&ts)) {
                    if (b - a).abs() <= 3 {
                        return Ok(None);
                    }
                }
            }
        }

        let row_id = guard.next_id;
        guard.next_id += 1;

        let line = format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            row_id,
            escape_field(&ts),
            escape_field(&msg.direction),
            escape_field(&msg.peer_ip),
            escape_field(&msg.sender_nick),
            escape_field(&msg.msg_type),
            escape_field(&msg.body_text),
            escape_field(&msg.dedup_key),
        );

        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.db_path)
            .map_err(|e| format!("기록 파일 열기 실패: {e}"))?;
        f.write_all(line.as_bytes())
            .and_then(|_| f.flush())
            .map_err(|e| format!("기록 쓰기 실패: {e}"))?;

        guard.messages.push(MessageRow {
            id: row_id,
            timestamp: ts,
            direction: msg.direction.clone(),
            peer_ip: msg.peer_ip.clone(),
            peer_display: msg.peer_ip.clone(),
            sender_nick: msg.sender_nick.clone(),
            msg_type: msg.msg_type.clone(),
            body_text: msg.body_text.clone(),
            dedup_key: msg.dedup_key.clone(),
        });

        let mut need_reg_sync = false;
        if !msg.peer_ip.is_empty() && !msg.peer_name.is_empty() && msg.peer_ip != msg.peer_name {
            let entry = guard
                .peers
                .entry(msg.peer_ip.clone())
                .or_insert_with(|| PeerRow {
                    ip: msg.peer_ip.clone(),
                    ..Default::default()
                });
            if entry.last_nick != msg.peer_name {
                entry.last_nick = msg.peer_name.clone();
                let _ = self.flush_peers(&guard.peers);
            }
        } else if !msg.peer_ip.is_empty()
            && Self::peer_display_of(&guard.peers, &msg.peer_ip) == msg.peer_ip
        {
            need_reg_sync = true;
        }
        drop(guard);

        if need_reg_sync {
            self.sync_from_xpopup_registry();
        }

        Ok(Some(row_id))
    }

    pub fn set_peer_alias(&self, ip: &str, alias: &str) -> Result<(), String> {
        let mut guard = self.inner.lock().unwrap();
        let entry = guard
            .peers
            .entry(ip.trim().to_string())
            .or_insert_with(|| PeerRow {
                ip: ip.trim().to_string(),
                ..Default::default()
            });
        entry.alias = alias.trim().to_string();
        self.flush_peers(&guard.peers)
    }

    pub fn seed_peer_alias_if_empty(&self, ip: &str, alias: &str) -> Result<(), String> {
        let mut guard = self.inner.lock().unwrap();
        let entry = guard
            .peers
            .entry(ip.trim().to_string())
            .or_insert_with(|| PeerRow {
                ip: ip.trim().to_string(),
                ..Default::default()
            });
        if entry.alias.is_empty() {
            entry.alias = alias.trim().to_string();
            let _ = self.flush_peers(&guard.peers);
        }
        Ok(())
    }

    pub fn get_setting(&self, key: &str) -> Option<String> {
        self.inner.lock().unwrap().settings.get(key).cloned()
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), String> {
        let mut guard = self.inner.lock().unwrap();
        guard.settings.insert(key.to_string(), value.to_string());
        self.flush_settings(&guard.settings)
    }

    pub fn query_messages(&self, filter: &QueryFilter) -> Result<Vec<MessageRow>, String> {
        let guard = self.inner.lock().unwrap();
        let cutoff = filter.days.filter(|&d| d > 0).map(cutoff_string_days);
        let kw_lower = filter.keyword.trim().to_lowercase();
        let limit = if filter.limit > 0 {
            filter.limit as usize
        } else {
            500
        };

        let mut out = Vec::new();
        for m in guard.messages.iter().rev() {
            if (filter.direction == "IN" || filter.direction == "OUT") && m.direction != filter.direction {
                continue;
            }
            if let Some(ref c) = cutoff {
                if m.timestamp < *c {
                    continue;
                }
            }
            if filter.hide_auto && m.sender_nick.contains("AI발신") {
                continue;
            }
            let peer_display = Self::peer_display_of(&guard.peers, &m.peer_ip);
            if !kw_lower.is_empty() {
                let hit = m.body_text.to_lowercase().contains(&kw_lower)
                    || m.sender_nick.to_lowercase().contains(&kw_lower)
                    || m.peer_ip.to_lowercase().contains(&kw_lower)
                    || peer_display.to_lowercase().contains(&kw_lower);
                if !hit {
                    continue;
                }
            }
            let mut row = m.clone();
            row.peer_display = peer_display;
            out.push(row);
            if out.len() >= limit {
                break;
            }
        }
        Ok(out)
    }

    pub fn get_stats(&self) -> Stats {
        let guard = self.inner.lock().unwrap();
        let tp = today_prefix();
        let mut st = Stats::default();
        st.total = guard.messages.len() as i64;
        for m in &guard.messages {
            if m.timestamp.starts_with(&tp) {
                st.today += 1;
            }
            if m.direction == "IN" {
                st.in_count += 1;
            } else {
                st.out_count += 1;
            }
        }
        st
    }

    pub fn export_csv<P: AsRef<Path>>(&self, csv_path: P, filter: &QueryFilter) -> Result<usize, String> {
        let mut f = filter.clone();
        f.limit = 100_000;
        let rows = self.query_messages(&f)?;

        let mut out = Vec::with_capacity(rows.len() * 128 + 128);
        out.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
        out.extend_from_slice("ID,일시,구분,상대방,상대IP,발신닉네임,유형,본문\r\n".as_bytes());

        let csv_esc = |s: &str| -> String {
            if s.contains(',') || s.contains('"') || s.contains('\n') || s.contains('\r') {
                format!("\"{}\"", s.replace('"', "\"\""))
            } else {
                s.to_string()
            }
        };

        for r in &rows {
            let dir_kr = if r.direction == "IN" { "수신" } else { "발신" };
            let line = format!(
                "{},{},{},{},{},{},{},{}\r\n",
                r.id,
                csv_esc(&r.timestamp),
                dir_kr,
                csv_esc(&r.peer_display),
                csv_esc(&r.peer_ip),
                csv_esc(&r.sender_nick),
                csv_esc(&r.msg_type),
                csv_esc(&r.body_text),
            );
            out.extend_from_slice(line.as_bytes());
        }

        fs::write(csv_path, out).map_err(|e| format!("CSV 저장 실패: {e}"))?;
        Ok(rows.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_nouac_storage_roundtrip() {
        let tmp = std::env::temp_dir().join(format!("xpopup_nouac_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let db = tmp.join("history.tsv");

        {
            let st = MessageStorage::open(&db).unwrap();
            let ev = CapturedEvent {
                direction: "IN".into(),
                peer_ip: "192.168.0.125".into(),
                peer_name: "5진료실".into(),
                sender_nick: "5진료실".into(),
                msg_type: "TEXT".into(),
                body_text: "첫줄\n둘째줄".into(),
                dedup_key: "abc".into(),
            };
            assert!(st.save_message(&ev, Some("2026-12-30 08:30:00")).unwrap().is_some());
            assert!(st.save_message(&ev, Some("2026-12-30 08:30:02")).unwrap().is_none());
        }

        let st2 = MessageStorage::open(&db).unwrap();
        let rows = st2.query_messages(&QueryFilter::default()).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].peer_display, "5진료실");
        assert_eq!(rows[0].body_text, "첫줄\n둘째줄");

        let _ = fs::remove_dir_all(&tmp);
    }
}
