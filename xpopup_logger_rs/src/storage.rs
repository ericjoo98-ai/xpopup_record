use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use windows_sys::Win32::Foundation::SYSTEMTIME;
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;

use crate::protocol::ParsedMessage;

const SQLITE_OK: c_int = 0;
const SQLITE_ROW: c_int = 100;
const SQLITE_DONE: c_int = 101;
const SQLITE_OPEN_READWRITE: c_int = 0x0000_0002;
const SQLITE_OPEN_CREATE: c_int = 0x0000_0004;
const SQLITE_OPEN_FULLMUTEX: c_int = 0x0001_0000;
const SQLITE_TRANSIENT: isize = -1;

type FnOpenV2 = unsafe extern "C" fn(*const c_char, *mut *mut c_void, c_int, *const c_char) -> c_int;
type FnClose = unsafe extern "C" fn(*mut c_void) -> c_int;
type FnExec = unsafe extern "C" fn(*mut c_void, *const c_char, *const c_void, *mut c_void, *mut *mut c_char) -> c_int;
type FnFree = unsafe extern "C" fn(*mut c_void);
type FnPrepareV2 = unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut *mut c_void, *mut *const c_char) -> c_int;
type FnBindText = unsafe extern "C" fn(*mut c_void, c_int, *const c_char, c_int, isize) -> c_int;
type FnBindInt64 = unsafe extern "C" fn(*mut c_void, c_int, i64) -> c_int;
type FnStep = unsafe extern "C" fn(*mut c_void) -> c_int;
type FnColumnInt64 = unsafe extern "C" fn(*mut c_void, c_int) -> i64;
type FnColumnText = unsafe extern "C" fn(*mut c_void, c_int) -> *const u8;
type FnColumnBytes = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type FnFinalize = unsafe extern "C" fn(*mut c_void) -> c_int;
type FnLastInsertRowid = unsafe extern "C" fn(*mut c_void) -> i64;
type FnErrmsg = unsafe extern "C" fn(*mut c_void) -> *const c_char;

struct SqliteApi {
    open_v2: FnOpenV2,
    close: FnClose,
    exec: FnExec,
    free: FnFree,
    prepare_v2: FnPrepareV2,
    bind_text: FnBindText,
    bind_int64: FnBindInt64,
    step: FnStep,
    column_int64: FnColumnInt64,
    column_text: FnColumnText,
    column_bytes: FnColumnBytes,
    finalize: FnFinalize,
    last_insert_rowid: FnLastInsertRowid,
    errmsg: FnErrmsg,
}

static SQLITE_API: OnceLock<Result<SqliteApi, String>> = OnceLock::new();

fn load_sqlite_api() -> Result<&'static SqliteApi, String> {
    let res = SQLITE_API.get_or_init(|| unsafe {
        let name: Vec<u16> = "winsqlite3.dll\0".encode_utf16().collect();
        let hmod = LoadLibraryW(name.as_ptr());
        if hmod.is_null() {
            return Err("winsqlite3.dll 을 불러올 수 없습니다 (Windows 10/11 필요)".to_string());
        }
        macro_rules! load_fn {
            ($sym:literal, $ty:ty) => {{
                let cname = concat!($sym, "\0");
                let p = GetProcAddress(hmod, cname.as_ptr());
                match p {
                    Some(f) => std::mem::transmute::<_, $ty>(f),
                    None => return Err(format!("winsqlite3.dll 심볼 누락: {}", $sym)),
                }
            }};
        }
        Ok(SqliteApi {
            open_v2: load_fn!("sqlite3_open_v2", FnOpenV2),
            close: load_fn!("sqlite3_close", FnClose),
            exec: load_fn!("sqlite3_exec", FnExec),
            free: load_fn!("sqlite3_free", FnFree),
            prepare_v2: load_fn!("sqlite3_prepare_v2", FnPrepareV2),
            bind_text: load_fn!("sqlite3_bind_text", FnBindText),
            bind_int64: load_fn!("sqlite3_bind_int64", FnBindInt64),
            step: load_fn!("sqlite3_step", FnStep),
            column_int64: load_fn!("sqlite3_column_int64", FnColumnInt64),
            column_text: load_fn!("sqlite3_column_text", FnColumnText),
            column_bytes: load_fn!("sqlite3_column_bytes", FnColumnBytes),
            finalize: load_fn!("sqlite3_finalize", FnFinalize),
            last_insert_rowid: load_fn!("sqlite3_last_insert_rowid", FnLastInsertRowid),
            errmsg: load_fn!("sqlite3_errmsg", FnErrmsg),
        })
    });
    res.as_ref().map_err(|e| e.clone())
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
    // "YYYY-MM-DD HH:MM:SS" -> approximate monotonic seconds (same-day / short-window diff)
    if ts.len() < 19 {
        return None;
    }
    let y: i64 = ts[0..4].parse().ok()?;
    let mo: i64 = ts[5..7].parse().ok()?;
    let d: i64 = ts[8..10].parse().ok()?;
    let h: i64 = ts[11..13].parse().ok()?;
    let mi: i64 = ts[14..16].parse().ok()?;
    let s: i64 = ts[17..19].parse().ok()?;
    // Howard Hinnant civil-from-days formula for exact days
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
    // Civil date from days since 1970-01-01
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
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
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
    pub direction: String, // "ALL", "IN", "OUT"
    pub days: Option<i64>,
    pub keyword: String,
    pub hide_auto: bool,
    pub limit: i64,
}

struct DbHandle {
    ptr: *mut c_void,
}

// Protected by Mutex inside MessageStorage
unsafe impl Send for DbHandle {}

impl Drop for DbHandle {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            if let Ok(api) = load_sqlite_api() {
                unsafe { (api.close)(self.ptr) };
            }
            self.ptr = std::ptr::null_mut();
        }
    }
}

pub struct MessageStorage {
    api: &'static SqliteApi,
    db: Mutex<DbHandle>,
    pub db_path: PathBuf,
    pub attachments_dir: PathBuf,
}

impl MessageStorage {
    pub fn open<P: AsRef<Path>>(db_path: P, attachments_dir: Option<PathBuf>) -> Result<Self, String> {
        let api = load_sqlite_api()?;
        let db_path = db_path.as_ref().to_path_buf();
        if let Some(parent) = db_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| format!("DB 폴더 생성 실패: {e}"))?;
            }
        }
        let att_dir = attachments_dir.unwrap_or_else(|| {
            db_path
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .join("attachments")
        });

        let cpath = CString::new(db_path.to_string_lossy().as_bytes())
            .map_err(|_| "DB 경로에 NUL 문자가 포함됨".to_string())?;
        let mut ptr: *mut c_void = std::ptr::null_mut();
        let rc = unsafe {
            (api.open_v2)(
                cpath.as_ptr(),
                &mut ptr,
                SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE | SQLITE_OPEN_FULLMUTEX,
                std::ptr::null(),
            )
        };
        if rc != SQLITE_OK || ptr.is_null() {
            return Err(format!("SQLite 열기 실패 (code={rc})"));
        }

        let storage = Self {
            api,
            db: Mutex::new(DbHandle { ptr }),
            db_path,
            attachments_dir: att_dir,
        };
        storage.init_schema()?;
        Ok(storage)
    }

    fn exec_sql(&self, db: *mut c_void, sql: &str) -> Result<(), String> {
        let csql = CString::new(sql).map_err(|_| "SQL NUL error".to_string())?;
        let mut errmsg: *mut c_char = std::ptr::null_mut();
        let rc = unsafe {
            (self.api.exec)(
                db,
                csql.as_ptr(),
                std::ptr::null(),
                std::ptr::null_mut(),
                &mut errmsg,
            )
        };
        if rc != SQLITE_OK {
            let msg = if !errmsg.is_null() {
                let s = unsafe { CStr::from_ptr(errmsg) }.to_string_lossy().into_owned();
                unsafe { (self.api.free)(errmsg as *mut c_void) };
                s
            } else {
                self.last_err(db)
            };
            return Err(format!("SQLite exec 오류: {msg}"));
        }
        Ok(())
    }

    fn last_err(&self, db: *mut c_void) -> String {
        unsafe {
            let p = (self.api.errmsg)(db);
            if p.is_null() {
                "unknown sqlite error".to_string()
            } else {
                CStr::from_ptr(p).to_string_lossy().into_owned()
            }
        }
    }

    fn prepare(&self, db: *mut c_void, sql: &str) -> Result<*mut c_void, String> {
        let csql = CString::new(sql).map_err(|_| "SQL NUL".to_string())?;
        let mut stmt: *mut c_void = std::ptr::null_mut();
        let rc = unsafe {
            (self.api.prepare_v2)(db, csql.as_ptr(), -1, &mut stmt, std::ptr::null_mut())
        };
        if rc != SQLITE_OK || stmt.is_null() {
            return Err(format!("SQLite prepare 오류: {}", self.last_err(db)));
        }
        Ok(stmt)
    }

    fn bind_str(&self, stmt: *mut c_void, idx: c_int, val: &str) {
        unsafe {
            (self.api.bind_text)(
                stmt,
                idx,
                val.as_ptr() as *const c_char,
                val.len() as c_int,
                SQLITE_TRANSIENT,
            );
        }
    }

    fn col_str(&self, stmt: *mut c_void, col: c_int) -> String {
        unsafe {
            let ptr = (self.api.column_text)(stmt, col);
            if ptr.is_null() {
                return String::new();
            }
            let len = (self.api.column_bytes)(stmt, col).max(0) as usize;
            let slice = std::slice::from_raw_parts(ptr, len);
            String::from_utf8_lossy(slice).into_owned()
        }
    }

    fn init_schema(&self) -> Result<(), String> {
        let guard = self.db.lock().unwrap();
        let db = guard.ptr;
        self.exec_sql(
            db,
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;
             PRAGMA busy_timeout=5000;
             CREATE TABLE IF NOT EXISTS messages (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 timestamp TEXT NOT NULL,
                 direction TEXT NOT NULL,
                 local_ip TEXT NOT NULL,
                 peer_ip TEXT NOT NULL,
                 sender_nick TEXT NOT NULL DEFAULT '',
                 sender_cn TEXT NOT NULL DEFAULT '',
                 msg_type TEXT NOT NULL DEFAULT 'TEXT',
                 body_text TEXT NOT NULL DEFAULT '',
                 has_image INTEGER NOT NULL DEFAULT 0,
                 attachment_path TEXT NOT NULL DEFAULT '',
                 raw_size INTEGER NOT NULL DEFAULT 0,
                 dedup_key TEXT NOT NULL DEFAULT ''
             );
             CREATE TABLE IF NOT EXISTS peers (
                 ip TEXT PRIMARY KEY,
                 alias TEXT NOT NULL DEFAULT '',
                 last_nick TEXT NOT NULL DEFAULT '',
                 last_cn TEXT NOT NULL DEFAULT '',
                 updated_at TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS settings (
                 key TEXT PRIMARY KEY,
                 value TEXT NOT NULL DEFAULT ''
             );
             CREATE INDEX IF NOT EXISTS idx_messages_ts ON messages(timestamp DESC);
             CREATE INDEX IF NOT EXISTS idx_messages_dir_ts ON messages(direction, timestamp DESC);
             CREATE INDEX IF NOT EXISTS idx_messages_peer_ts ON messages(peer_ip, timestamp DESC);
             CREATE INDEX IF NOT EXISTS idx_messages_dedup ON messages(dedup_key, timestamp DESC);",
        )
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

        let guard = self.db.lock().unwrap();
        let db = guard.ptr;

        // 3-second dedup window
        if !msg.dedup_key.is_empty() {
            let stmt = self.prepare(
                db,
                "SELECT timestamp FROM messages WHERE dedup_key = ? ORDER BY id DESC LIMIT 1",
            )?;
            self.bind_str(stmt, 1, &msg.dedup_key);
            let step_rc = unsafe { (self.api.step)(stmt) };
            let prev_ts = if step_rc == SQLITE_ROW {
                Some(self.col_str(stmt, 0))
            } else {
                None
            };
            unsafe { (self.api.finalize)(stmt) };

            if let Some(prev) = prev_ts {
                if let (Some(a), Some(b)) = (parse_ts_seconds(&prev), parse_ts_seconds(&ts)) {
                    if (b - a).abs() <= 3 {
                        return Ok(None);
                    }
                }
            }
        }

        let att_path = self.save_attachments(&msg.images, &ts, &msg.dedup_key);
        let has_img: i64 = if msg.images.is_empty() { 0 } else { 1 };

        let stmt = self.prepare(
            db,
            "INSERT INTO messages (
                timestamp, direction, local_ip, peer_ip,
                sender_nick, sender_cn, msg_type, body_text,
                has_image, attachment_path, raw_size, dedup_key
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )?;
        self.bind_str(stmt, 1, &ts);
        self.bind_str(stmt, 2, &msg.direction);
        self.bind_str(stmt, 3, &msg.local_ip);
        self.bind_str(stmt, 4, &msg.peer_ip);
        self.bind_str(stmt, 5, &msg.sender_nick);
        self.bind_str(stmt, 6, &msg.sender_cn);
        self.bind_str(stmt, 7, &msg.msg_type);
        self.bind_str(stmt, 8, &msg.body_text);
        unsafe {
            (self.api.bind_int64)(stmt, 9, has_img);
        }
        self.bind_str(stmt, 10, &att_path);
        unsafe {
            (self.api.bind_int64)(stmt, 11, msg.raw_size as i64);
        }
        self.bind_str(stmt, 12, &msg.dedup_key);

        let rc = unsafe { (self.api.step)(stmt) };
        unsafe { (self.api.finalize)(stmt) };
        if rc != SQLITE_DONE {
            return Err(format!("INSERT 실패: {}", self.last_err(db)));
        }
        let row_id = unsafe { (self.api.last_insert_rowid)(db) };

        if !msg.peer_ip.is_empty() {
            if msg.direction == "IN" {
                let ps = self.prepare(
                    db,
                    "INSERT INTO peers (ip, alias, last_nick, last_cn, updated_at)
                     VALUES (?, '', ?, ?, ?)
                     ON CONFLICT(ip) DO UPDATE SET
                       last_nick = CASE WHEN excluded.last_nick != '' THEN excluded.last_nick ELSE peers.last_nick END,
                       last_cn = CASE WHEN excluded.last_cn != '' THEN excluded.last_cn ELSE peers.last_cn END,
                       updated_at = excluded.updated_at",
                )?;
                self.bind_str(ps, 1, &msg.peer_ip);
                self.bind_str(ps, 2, &msg.sender_nick);
                self.bind_str(ps, 3, &msg.sender_cn);
                self.bind_str(ps, 4, &ts);
                unsafe {
                    (self.api.step)(ps);
                    (self.api.finalize)(ps);
                }
            } else {
                let ps = self.prepare(
                    db,
                    "INSERT OR IGNORE INTO peers (ip, alias, last_nick, last_cn, updated_at)
                     VALUES (?, '', '', '', ?)",
                )?;
                self.bind_str(ps, 1, &msg.peer_ip);
                self.bind_str(ps, 2, &ts);
                unsafe {
                    (self.api.step)(ps);
                    (self.api.finalize)(ps);
                }
            }
        }

        Ok(Some(row_id))
    }

    pub fn set_peer_alias(&self, ip: &str, alias: &str) -> Result<(), String> {
        let ts = now_local_string();
        let guard = self.db.lock().unwrap();
        let db = guard.ptr;
        let stmt = self.prepare(
            db,
            "INSERT INTO peers (ip, alias, last_nick, last_cn, updated_at)
             VALUES (?, ?, '', '', ?)
             ON CONFLICT(ip) DO UPDATE SET
               alias = excluded.alias,
               updated_at = excluded.updated_at",
        )?;
        self.bind_str(stmt, 1, ip.trim());
        self.bind_str(stmt, 2, alias.trim());
        self.bind_str(stmt, 3, &ts);
        let rc = unsafe { (self.api.step)(stmt) };
        unsafe { (self.api.finalize)(stmt) };
        if rc != SQLITE_DONE {
            return Err(self.last_err(db));
        }
        Ok(())
    }

    pub fn seed_peer_alias_if_empty(&self, ip: &str, alias: &str) -> Result<(), String> {
        let ts = now_local_string();
        let guard = self.db.lock().unwrap();
        let db = guard.ptr;
        let stmt = self.prepare(
            db,
            "INSERT INTO peers (ip, alias, last_nick, last_cn, updated_at)
             VALUES (?, ?, '', '', ?)
             ON CONFLICT(ip) DO UPDATE SET
               alias = CASE WHEN peers.alias = '' THEN excluded.alias ELSE peers.alias END",
        )?;
        self.bind_str(stmt, 1, ip.trim());
        self.bind_str(stmt, 2, alias.trim());
        self.bind_str(stmt, 3, &ts);
        unsafe {
            (self.api.step)(stmt);
            (self.api.finalize)(stmt);
        }
        Ok(())
    }

    pub fn get_setting(&self, key: &str) -> Option<String> {
        let guard = self.db.lock().unwrap();
        let db = guard.ptr;
        let Ok(stmt) = self.prepare(db, "SELECT value FROM settings WHERE key = ?") else {
            return None;
        };
        self.bind_str(stmt, 1, key);
        let res = if unsafe { (self.api.step)(stmt) } == SQLITE_ROW {
            Some(self.col_str(stmt, 0))
        } else {
            None
        };
        unsafe { (self.api.finalize)(stmt) };
        res
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), String> {
        let guard = self.db.lock().unwrap();
        let db = guard.ptr;
        let stmt = self.prepare(
            db,
            "INSERT INTO settings (key, value) VALUES (?, ?)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        )?;
        self.bind_str(stmt, 1, key);
        self.bind_str(stmt, 2, value);
        let rc = unsafe { (self.api.step)(stmt) };
        unsafe { (self.api.finalize)(stmt) };
        if rc != SQLITE_DONE {
            return Err(self.last_err(db));
        }
        Ok(())
    }

    #[allow(dead_code)]
    pub fn list_peers(&self) -> Result<Vec<PeerRow>, String> {
        let guard = self.db.lock().unwrap();
        let db = guard.ptr;
        let stmt = self.prepare(
            db,
            "SELECT ip, alias, last_nick, last_cn FROM peers ORDER BY ip ASC",
        )?;
        let mut out = Vec::new();
        while unsafe { (self.api.step)(stmt) } == SQLITE_ROW {
            out.push(PeerRow {
                ip: self.col_str(stmt, 0),
                alias: self.col_str(stmt, 1),
                last_nick: self.col_str(stmt, 2),
                last_cn: self.col_str(stmt, 3),
            });
        }
        unsafe { (self.api.finalize)(stmt) };
        Ok(out)
    }

    pub fn query_messages(&self, filter: &QueryFilter) -> Result<Vec<MessageRow>, String> {
        let mut clauses: Vec<&str> = Vec::new();
        let mut str_params: Vec<String> = Vec::new();

        if filter.direction == "IN" || filter.direction == "OUT" {
            clauses.push("m.direction = ?");
            str_params.push(filter.direction.clone());
        }
        if let Some(d) = filter.days {
            if d > 0 {
                clauses.push("m.timestamp >= ?");
                str_params.push(cutoff_string_days(d));
            }
        }
        if filter.hide_auto {
            clauses.push("(m.sender_nick NOT LIKE '%AI발신%' AND m.sender_cn NOT IN ('NOTISERVER', 'AI-SENDER'))");
        }
        let kw = filter.keyword.trim();
        if !kw.is_empty() {
            let like = format!("%{kw}%");
            clauses.push(
                "(m.body_text LIKE ? OR m.sender_nick LIKE ? OR m.sender_cn LIKE ? \
                 OR m.peer_ip LIKE ? OR COALESCE(p.alias, '') LIKE ? OR COALESCE(p.last_nick, '') LIKE ?)",
            );
            for _ in 0..6 {
                str_params.push(like.clone());
            }
        }

        let where_sql = if clauses.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", clauses.join(" AND "))
        };
        let limit = if filter.limit > 0 { filter.limit } else { 500 };

        let sql = format!(
            "SELECT m.id, m.timestamp, m.direction, m.local_ip, m.peer_ip,
                    COALESCE(NULLIF(p.alias,''), NULLIF(p.last_nick,''), NULLIF(p.last_cn,''), m.peer_ip),
                    m.sender_nick, m.sender_cn, m.msg_type, m.body_text,
                    m.has_image, m.attachment_path, m.raw_size
             FROM messages m
             LEFT JOIN peers p ON m.peer_ip = p.ip
             {where_sql}
             ORDER BY m.timestamp DESC, m.id DESC
             LIMIT ?"
        );

        let guard = self.db.lock().unwrap();
        let db = guard.ptr;
        let stmt = self.prepare(db, &sql)?;
        for (idx, val) in str_params.iter().enumerate() {
            self.bind_str(stmt, (idx + 1) as c_int, val);
        }
        unsafe {
            (self.api.bind_int64)(stmt, (str_params.len() + 1) as c_int, limit);
        }

        let mut rows = Vec::new();
        while unsafe { (self.api.step)(stmt) } == SQLITE_ROW {
            rows.push(MessageRow {
                id: unsafe { (self.api.column_int64)(stmt, 0) },
                timestamp: self.col_str(stmt, 1),
                direction: self.col_str(stmt, 2),
                local_ip: self.col_str(stmt, 3),
                peer_ip: self.col_str(stmt, 4),
                peer_display: self.col_str(stmt, 5),
                sender_nick: self.col_str(stmt, 6),
                sender_cn: self.col_str(stmt, 7),
                msg_type: self.col_str(stmt, 8),
                body_text: self.col_str(stmt, 9),
                has_image: unsafe { (self.api.column_int64)(stmt, 10) } != 0,
                attachment_path: self.col_str(stmt, 11),
                raw_size: unsafe { (self.api.column_int64)(stmt, 12) },
            });
        }
        unsafe { (self.api.finalize)(stmt) };
        Ok(rows)
    }

    pub fn get_stats(&self) -> Stats {
        let guard = self.db.lock().unwrap();
        let db = guard.ptr;
        let mut st = Stats::default();
        let tp = format!("{}%", today_prefix());

        let count_one = |sql: &str, param: Option<&str>| -> i64 {
            let Ok(stmt) = self.prepare(db, sql) else {
                return 0;
            };
            if let Some(p) = param {
                self.bind_str(stmt, 1, p);
            }
            let val = if unsafe { (self.api.step)(stmt) } == SQLITE_ROW {
                unsafe { (self.api.column_int64)(stmt, 0) }
            } else {
                0
            };
            unsafe { (self.api.finalize)(stmt) };
            val
        };

        st.total = count_one("SELECT COUNT(*) FROM messages", None);
        st.today = count_one("SELECT COUNT(*) FROM messages WHERE timestamp LIKE ?", Some(&tp));
        st.in_count = count_one("SELECT COUNT(*) FROM messages WHERE direction = 'IN'", None);
        st.out_count = count_one("SELECT COUNT(*) FROM messages WHERE direction = 'OUT'", None);
        st
    }

    pub fn export_csv<P: AsRef<Path>>(&self, csv_path: P, filter: &QueryFilter) -> Result<usize, String> {
        let mut f = filter.clone();
        f.limit = 100_000;
        let rows = self.query_messages(&f)?;

        let mut out = Vec::with_capacity(rows.len() * 128 + 128);
        // UTF-8 BOM for Excel Korean compatibility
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
    fn test_storage_crud_dedup_alias_and_csv() {
        let tmp = std::env::temp_dir().join(format!("xpopup_rs_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let db_path = tmp.join("history.db");

        let store = MessageStorage::open(&db_path, Some(tmp.join("att"))).unwrap();

        let m_in = ParsedMessage {
            direction: "IN".into(),
            local_ip: "192.168.0.50".into(),
            peer_ip: "192.168.0.125".into(),
            sender_nick: "5진료실".into(),
            sender_cn: "DR5JOO".into(),
            sender_ip: "192.168.0.125".into(),
            msg_type: "TEXT".into(),
            body_text: "환자 차트 확인".into(),
            images: vec![],
            raw_size: 2059,
            dedup_key: "k1".into(),
        };
        let id1 = store.save_message(&m_in, Some("2026-12-29 09:00:00")).unwrap();
        assert!(id1.is_some());
        // Dedup within 3s
        let dup = store.save_message(&m_in, Some("2026-12-29 09:00:02")).unwrap();
        assert!(dup.is_none());

        let m_out = ParsedMessage {
            direction: "OUT".into(),
            local_ip: "192.168.0.50".into(),
            peer_ip: "192.168.0.125".into(),
            sender_nick: "AI발신전용".into(),
            sender_cn: "NOTISERVER".into(),
            sender_ip: "192.168.0.50".into(),
            msg_type: "IMAGE".into(),
            body_text: "캡처".into(),
            images: vec![(".png".into(), b"\x89PNG\r\n\x1a\nDATA".to_vec())],
            raw_size: 4000,
            dedup_key: "k2".into(),
        };
        let id2 = store.save_message(&m_out, Some("2026-12-29 09:01:00")).unwrap();
        assert!(id2.is_some());

        let rows = store.query_messages(&QueryFilter::default()).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].peer_display, "5진료실");
        assert!(Path::new(&rows[0].attachment_path).exists());

        let mut f_no_auto = QueryFilter::default();
        f_no_auto.hide_auto = true;
        let non_auto = store.query_messages(&f_no_auto).unwrap();
        assert_eq!(non_auto.len(), 1);
        assert_eq!(non_auto[0].direction, "IN");

        let csv_p = tmp.join("out.csv");
        let cnt = store.export_csv(&csv_p, &QueryFilter::default()).unwrap();
        assert_eq!(cnt, 2);
        assert!(csv_p.exists());

        drop(store);
        let _ = fs::remove_dir_all(&tmp);
    }
}
