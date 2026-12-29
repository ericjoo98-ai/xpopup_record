//! Pure-Rust crash-safe JSONL storage for Windows 7 compatibility (zero winsqlite3.dll dependency).
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use windows_sys::Win32::Foundation::SYSTEMTIME;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;

use crate::protocol::ParsedMessage;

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

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct MessageRow {
    pub id: i64,
    pub timestamp: String,
    pub direction: String,
    pub local_ip: String,
    pub peer_ip: String,
    pub peer_display: String,
    pub sender_nick: String,
    pub sender_cn: String,
    pub msg_type: String,
    pub body_text: String,
    pub has_image: bool,
    pub attachment_path: String,
    pub raw_size: i64,
    pub dedup_key: String,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
pub struct PeerRow {
    pub ip: String,
    pub alias: String,
    pub last_nick: String,
    pub last_cn: String,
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
    pub attachments_dir: PathBuf,
}

impl MessageStorage {
    pub fn open<P: AsRef<Path>>(db_path: P, attachments_dir: Option<PathBuf>) -> Result<Self, String> {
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

        let att_dir = attachments_dir.unwrap_or_else(|| parent.join("attachments"));
        let peers_path = parent.join("peers.tsv");
        let settings_path = parent.join("settings.tsv");

        // Ensure main history file exists
        if !db_path.exists() {
            fs::write(&db_path, b"").map_err(|e| format!("기록 파일 생성 실패: {e}"))?;
        }

        let mut inner = StoreInner {
            messages: Vec::new(),
            peers: HashMap::new(),
            settings: HashMap::new(),
            next_id: 1,
        };

        // Load peers
        if let Ok(content) = fs::read_to_string(&peers_path) {
            for line in content.lines() {
                let cols: Vec<&str> = line.split('\t').collect();
                if cols.len() >= 4 && !cols[0].is_empty() {
                    let ip = unescape_field(cols[0]);
                    inner.peers.insert(
                        ip.clone(),
                        PeerRow {
                            ip,
                            alias: unescape_field(cols[1]),
                            last_nick: unescape_field(cols[2]),
                            last_cn: unescape_field(cols[3]),
                        },
                    );
                }
            }
        }

        // Load settings
        if let Ok(content) = fs::read_to_string(&settings_path) {
            for line in content.lines() {
                if let Some((k, v)) = line.split_once('\t') {
                    inner.settings.insert(unescape_field(k), unescape_field(v));
                }
            }
        }

        // Load messages
        if let Ok(content) = fs::read_to_string(&db_path) {
            for line in content.lines() {
                if line.is_empty() {
                    continue;
                }
                let cols: Vec<&str> = line.split('\t').collect();
                if cols.len() < 13 {
                    continue;
                }
                let id: i64 = cols[0].parse().unwrap_or(inner.next_id);
                if id >= inner.next_id {
                    inner.next_id = id + 1;
                }
                let peer_ip = unescape_field(cols[4]);
                inner.messages.push(MessageRow {
                    id,
                    timestamp: unescape_field(cols[1]),
                    direction: unescape_field(cols[2]),
                    local_ip: unescape_field(cols[3]),
                    peer_ip: peer_ip.clone(),
                    peer_display: peer_ip,
                    sender_nick: unescape_field(cols[5]),
                    sender_cn: unescape_field(cols[6]),
                    msg_type: unescape_field(cols[7]),
                    body_text: unescape_field(cols[8]),
                    has_image: cols[9] == "1",
                    attachment_path: unescape_field(cols[10]),
                    raw_size: cols[11].parse().unwrap_or(0),
                    dedup_key: unescape_field(cols[12]),
                });
            }
        }

        Ok(Self {
            inner: Mutex::new(inner),
            db_path,
            peers_path,
            settings_path,
            attachments_dir: att_dir,
        })
    }

    fn peer_display_of(peers: &HashMap<String, PeerRow>, peer_ip: &str) -> String {
        if let Some(p) = peers.get(peer_ip) {
            if !p.alias.is_empty() {
                return p.alias.clone();
            }
            if !p.last_nick.is_empty() {
                return p.last_nick.clone();
            }
            if !p.last_cn.is_empty() {
                return p.last_cn.clone();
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
                "{}\t{}\t{}\t{}\n",
                escape_field(&p.ip),
                escape_field(&p.alias),
                escape_field(&p.last_nick),
                escape_field(&p.last_cn),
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

    fn save_attachments(&self, images: &[(String, Vec<u8>)], ts: &str, dedup_key: &str) -> String {
        if images.is_empty() {
            return String::new();
        }
        let _ = fs::create_dir_all(&self.attachments_dir);
        let safe_ts = ts.replace('-', "").replace(':', "").replace(' ', "_");
        let tag = if dedup_key.len() >= 8 { &dedup_key[..8] } else { "img" };
        let mut paths = Vec::new();
        for (idx, (ext, bytes)) in images.iter().enumerate() {
            let ext_dot = if ext.starts_with('.') {
                ext.clone()
            } else {
                format!(".{ext}")
            };
            let p = self.attachments_dir.join(format!("{safe_ts}_{tag}_{idx}{ext_dot}"));
            if fs::write(&p, bytes).is_ok() {
                paths.push(p.to_string_lossy().into_owned());
            }
        }
        paths.join(";")
    }

    pub fn save_message(&self, msg: &ParsedMessage, ts_override: Option<&str>) -> Result<Option<i64>, String> {
        let ts = ts_override
            .map(|s| s.to_string())
            .unwrap_or_else(now_local_string);

        let mut guard = self.inner.lock().unwrap();

        // 3-second dedup window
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

        let att_path = self.save_attachments(&msg.images, &ts, &msg.dedup_key);
        let has_img = !msg.images.is_empty();
        let row_id = guard.next_id;
        guard.next_id += 1;

        let line = format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            row_id,
            escape_field(&ts),
            escape_field(&msg.direction),
            escape_field(&msg.local_ip),
            escape_field(&msg.peer_ip),
            escape_field(&msg.sender_nick),
            escape_field(&msg.sender_cn),
            escape_field(&msg.msg_type),
            escape_field(&msg.body_text),
            if has_img { "1" } else { "0" },
            escape_field(&att_path),
            msg.raw_size,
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
            local_ip: msg.local_ip.clone(),
            peer_ip: msg.peer_ip.clone(),
            peer_display: msg.peer_ip.clone(),
            sender_nick: msg.sender_nick.clone(),
            sender_cn: msg.sender_cn.clone(),
            msg_type: msg.msg_type.clone(),
            body_text: msg.body_text.clone(),
            has_image: has_img,
            attachment_path: att_path,
            raw_size: msg.raw_size as i64,
            dedup_key: msg.dedup_key.clone(),
        });

        // Auto-learn peer info
        if !msg.peer_ip.is_empty() {
            let entry = guard
                .peers
                .entry(msg.peer_ip.clone())
                .or_insert_with(|| PeerRow {
                    ip: msg.peer_ip.clone(),
                    ..Default::default()
                });
            let mut changed = false;
            if msg.direction == "IN" {
                if !msg.sender_nick.is_empty() && entry.last_nick != msg.sender_nick {
                    entry.last_nick = msg.sender_nick.clone();
                    changed = true;
                }
                if !msg.sender_cn.is_empty() && entry.last_cn != msg.sender_cn {
                    entry.last_cn = msg.sender_cn.clone();
                    changed = true;
                }
            }
            if changed {
                let _ = self.flush_peers(&guard.peers);
            }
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
            if filter.hide_auto
                && (m.sender_nick.contains("AI발신")
                    || m.sender_cn == "NOTISERVER"
                    || m.sender_cn == "AI-SENDER")
            {
                continue;
            }
            let peer_display = Self::peer_display_of(&guard.peers, &m.peer_ip);
            if !kw_lower.is_empty() {
                let hit = m.body_text.to_lowercase().contains(&kw_lower)
                    || m.sender_nick.to_lowercase().contains(&kw_lower)
                    || m.sender_cn.to_lowercase().contains(&kw_lower)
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
        out.extend_from_slice("ID,일시,구분,상대방,상대IP,발신닉네임,발신PC명,유형,본문,첨부경로\r\n".as_bytes());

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
                "{},{},{},{},{},{},{},{},{},{}\r\n",
                r.id,
                csv_esc(&r.timestamp),
                dir_kr,
                csv_esc(&r.peer_display),
                csv_esc(&r.peer_ip),
                csv_esc(&r.sender_nick),
                csv_esc(&r.sender_cn),
                csv_esc(&r.msg_type),
                csv_esc(&r.body_text),
                csv_esc(&r.attachment_path),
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
    fn test_win7_pure_rust_storage_persistence_and_csv() {
        let tmp = std::env::temp_dir().join(format!("xpopup_win7_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let db_path = tmp.join("xpopup_history.tsv");

        {
            let store = MessageStorage::open(&db_path, Some(tmp.join("att"))).unwrap();
            let m_in = ParsedMessage {
                direction: "IN".into(),
                local_ip: "192.168.0.50".into(),
                peer_ip: "192.168.0.125".into(),
                sender_nick: "5진료실".into(),
                sender_cn: "DR5JOO".into(),
                sender_ip: "192.168.0.125".into(),
                msg_type: "TEXT".into(),
                body_text: "첫째 줄\n둘째 줄\t탭".into(),
                images: vec![],
                raw_size: 2059,
                dedup_key: "k1".into(),
            };
            assert!(store.save_message(&m_in, Some("2026-12-29 09:00:00")).unwrap().is_some());
            assert!(store.save_message(&m_in, Some("2026-12-29 09:00:01")).unwrap().is_none());
            store.set_setting("autostart_configured", "enabled").unwrap();
        }

        // Reopen from disk to verify crash-safe persistence
        let store2 = MessageStorage::open(&db_path, Some(tmp.join("att"))).unwrap();
        let rows = store2.query_messages(&QueryFilter::default()).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].peer_display, "5진료실");
        assert_eq!(rows[0].body_text, "첫째 줄\n둘째 줄\t탭");
        assert_eq!(store2.get_setting("autostart_configured").as_deref(), Some("enabled"));

        let csv_p = tmp.join("export.csv");
        assert_eq!(store2.export_csv(&csv_p, &QueryFilter::default()).unwrap(), 1);
        assert!(csv_p.exists());

        let _ = fs::remove_dir_all(&tmp);
    }
}
