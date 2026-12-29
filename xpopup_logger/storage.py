"""SQLite WAL storage for X-PopUp message history and peer aliases."""
from __future__ import annotations

import csv
import datetime
import os
import sqlite3
import threading
from typing import Any, Dict, List, Optional

from xpopup_logger.protocol_parser import ParsedMessage

AUTO_SENDER_CNS = ("NOTISERVER", "AI-SENDER")


class MessageStorage:
    def __init__(self, db_path: str, attachments_dir: Optional[str] = None) -> None:
        self.db_path = os.path.abspath(db_path)
        db_dir = os.path.dirname(self.db_path)
        if db_dir:
            os.makedirs(db_dir, exist_ok=True)
        if attachments_dir is None:
            attachments_dir = os.path.join(db_dir, "attachments")
        self.attachments_dir = os.path.abspath(attachments_dir)
        self._lock = threading.RLock()
        self._conn = sqlite3.connect(self.db_path, check_same_thread=False)
        self._conn.row_factory = sqlite3.Row
        self._init_db()

    def _init_db(self) -> None:
        with self._lock:
            cur = self._conn.cursor()
            cur.execute("PRAGMA journal_mode=WAL;")
            cur.execute("PRAGMA synchronous=NORMAL;")
            cur.execute("PRAGMA busy_timeout=5000;")
            cur.execute(
                """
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
                """
            )
            cur.execute(
                """
                CREATE TABLE IF NOT EXISTS peers (
                    ip TEXT PRIMARY KEY,
                    alias TEXT NOT NULL DEFAULT '',
                    last_nick TEXT NOT NULL DEFAULT '',
                    last_cn TEXT NOT NULL DEFAULT '',
                    updated_at TEXT NOT NULL
                );
                """
            )
            cur.execute(
                "CREATE INDEX IF NOT EXISTS idx_messages_ts ON messages(timestamp DESC);"
            )
            cur.execute(
                "CREATE INDEX IF NOT EXISTS idx_messages_dir_ts ON messages(direction, timestamp DESC);"
            )
            cur.execute(
                "CREATE INDEX IF NOT EXISTS idx_messages_peer_ts ON messages(peer_ip, timestamp DESC);"
            )
            cur.execute(
                "CREATE INDEX IF NOT EXISTS idx_messages_dedup ON messages(dedup_key, timestamp DESC);"
            )
            self._conn.commit()

    def close(self) -> None:
        with self._lock:
            try:
                self._conn.close()
            except Exception:
                pass

    def _save_attachments(
        self, images: List[tuple], ts_str: str, dedup_key: str
    ) -> str:
        if not images:
            return ""
        os.makedirs(self.attachments_dir, exist_ok=True)
        safe_ts = ts_str.replace("-", "").replace(":", "").replace(" ", "_")
        tag = dedup_key[:8] if dedup_key else "img"
        saved_paths: List[str] = []
        for idx, (ext, raw_bytes) in enumerate(images):
            if not ext.startswith("."):
                ext = "." + ext
            fname = f"{safe_ts}_{tag}_{idx}{ext}"
            fpath = os.path.join(self.attachments_dir, fname)
            with open(fpath, "wb") as f:
                f.write(raw_bytes)
            saved_paths.append(fpath)
        return ";".join(saved_paths)

    def save_message(
        self, msg: ParsedMessage, timestamp: Optional[str] = None
    ) -> Optional[int]:
        ts_str = timestamp or datetime.datetime.now().strftime("%Y-%m-%d %H:%M:%S")
        with self._lock:
            cur = self._conn.cursor()

            # Short-window dedup (3 seconds) against double-flush / retransmission edge cases
            if msg.dedup_key:
                cur.execute(
                    """
                    SELECT timestamp FROM messages
                    WHERE dedup_key = ?
                    ORDER BY id DESC LIMIT 1
                    """,
                    (msg.dedup_key,),
                )
                row = cur.fetchone()
                if row:
                    try:
                        prev_dt = datetime.datetime.strptime(
                            row["timestamp"], "%Y-%m-%d %H:%M:%S"
                        )
                        curr_dt = datetime.datetime.strptime(
                            ts_str, "%Y-%m-%d %H:%M:%S"
                        )
                        if abs((curr_dt - prev_dt).total_seconds()) <= 3:
                            return None
                    except ValueError:
                        pass

            att_path = self._save_attachments(msg.images, ts_str, msg.dedup_key)
            has_image = 1 if msg.images else 0

            cur.execute(
                """
                INSERT INTO messages (
                    timestamp, direction, local_ip, peer_ip,
                    sender_nick, sender_cn, msg_type, body_text,
                    has_image, attachment_path, raw_size, dedup_key
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                """,
                (
                    ts_str,
                    msg.direction,
                    msg.local_ip,
                    msg.peer_ip,
                    msg.sender_nick,
                    msg.sender_cn,
                    msg.msg_type,
                    msg.body_text,
                    has_image,
                    att_path,
                    msg.raw_size,
                    msg.dedup_key,
                ),
            )
            row_id = cur.lastrowid

            # Auto-learn peer nickname/CN from incoming messages
            if msg.direction == "IN" and msg.peer_ip:
                cur.execute(
                    """
                    INSERT INTO peers (ip, alias, last_nick, last_cn, updated_at)
                    VALUES (?, '', ?, ?, ?)
                    ON CONFLICT(ip) DO UPDATE SET
                        last_nick = CASE WHEN excluded.last_nick != '' THEN excluded.last_nick ELSE peers.last_nick END,
                        last_cn = CASE WHEN excluded.last_cn != '' THEN excluded.last_cn ELSE peers.last_cn END,
                        updated_at = excluded.updated_at
                    """,
                    (msg.peer_ip, msg.sender_nick, msg.sender_cn, ts_str),
                )
            elif msg.peer_ip:
                cur.execute(
                    """
                    INSERT OR IGNORE INTO peers (ip, alias, last_nick, last_cn, updated_at)
                    VALUES (?, '', '', '', ?)
                    """,
                    (msg.peer_ip, ts_str),
                )

            self._conn.commit()
            return row_id

    def set_peer_alias(self, ip: str, alias: str) -> None:
        now = datetime.datetime.now().strftime("%Y-%m-%d %H:%M:%S")
        with self._lock:
            self._conn.execute(
                """
                INSERT INTO peers (ip, alias, last_nick, last_cn, updated_at)
                VALUES (?, ?, '', '', ?)
                ON CONFLICT(ip) DO UPDATE SET
                    alias = excluded.alias,
                    updated_at = excluded.updated_at
                """,
                (ip.strip(), alias.strip(), now),
            )
            self._conn.commit()

    def seed_peer_alias_if_empty(self, ip: str, alias: str) -> None:
        now = datetime.datetime.now().strftime("%Y-%m-%d %H:%M:%S")
        with self._lock:
            self._conn.execute(
                """
                INSERT INTO peers (ip, alias, last_nick, last_cn, updated_at)
                VALUES (?, ?, '', '', ?)
                ON CONFLICT(ip) DO UPDATE SET
                    alias = CASE WHEN peers.alias = '' THEN excluded.alias ELSE peers.alias END
                """,
                (ip.strip(), alias.strip(), now),
            )
            self._conn.commit()

    def list_peers(self) -> List[Dict[str, Any]]:
        with self._lock:
            cur = self._conn.execute(
                "SELECT ip, alias, last_nick, last_cn, updated_at FROM peers ORDER BY ip ASC"
            )
            return [dict(r) for r in cur.fetchall()]

    def query_messages(
        self,
        direction: str = "ALL",
        days: Optional[int] = None,
        keyword: str = "",
        hide_auto: bool = False,
        peer_ip: str = "",
        limit: int = 500,
        offset: int = 0,
    ) -> List[Dict[str, Any]]:
        clauses: List[str] = []
        params: List[Any] = []

        if direction in ("IN", "OUT"):
            clauses.append("m.direction = ?")
            params.append(direction)

        if days is not None and days > 0:
            if days == 1:
                cutoff = datetime.datetime.now().strftime("%Y-%m-%d 00:00:00")
            else:
                cutoff = (
                    datetime.datetime.now() - datetime.timedelta(days=days - 1)
                ).strftime("%Y-%m-%d 00:00:00")
            clauses.append("m.timestamp >= ?")
            params.append(cutoff)

        if peer_ip:
            clauses.append("m.peer_ip = ?")
            params.append(peer_ip)

        if hide_auto:
            clauses.append(
                "(m.sender_nick NOT LIKE '%AI발신%' AND m.sender_cn NOT IN (?, ?))"
            )
            params.extend(AUTO_SENDER_CNS)

        kw = keyword.strip()
        if kw:
            like = f"%{kw}%"
            clauses.append(
                "(m.body_text LIKE ? OR m.sender_nick LIKE ? OR m.sender_cn LIKE ? "
                "OR m.peer_ip LIKE ? OR COALESCE(p.alias, '') LIKE ? OR COALESCE(p.last_nick, '') LIKE ?)"
            )
            params.extend([like, like, like, like, like, like])

        where_sql = ("WHERE " + " AND ".join(clauses)) if clauses else ""
        sql = f"""
            SELECT
                m.*,
                COALESCE(
                    NULLIF(p.alias, ''),
                    NULLIF(p.last_nick, ''),
                    NULLIF(p.last_cn, ''),
                    m.peer_ip
                ) AS peer_display
            FROM messages m
            LEFT JOIN peers p ON m.peer_ip = p.ip
            {where_sql}
            ORDER BY m.timestamp DESC, m.id DESC
            LIMIT ? OFFSET ?
        """
        params.extend([limit, offset])

        with self._lock:
            cur = self._conn.execute(sql, params)
            return [dict(r) for r in cur.fetchall()]

    def get_stats(self) -> Dict[str, int]:
        today_prefix = datetime.datetime.now().strftime("%Y-%m-%d") + "%"
        with self._lock:
            cur = self._conn.cursor()
            total = cur.execute("SELECT COUNT(*) FROM messages").fetchone()[0]
            today = cur.execute(
                "SELECT COUNT(*) FROM messages WHERE timestamp LIKE ?",
                (today_prefix,),
            ).fetchone()[0]
            in_cnt = cur.execute(
                "SELECT COUNT(*) FROM messages WHERE direction = 'IN'"
            ).fetchone()[0]
            out_cnt = cur.execute(
                "SELECT COUNT(*) FROM messages WHERE direction = 'OUT'"
            ).fetchone()[0]
            return {
                "total": total,
                "today": today,
                "in_count": in_cnt,
                "out_count": out_cnt,
            }

    def export_csv(self, csv_path: str, **query_kwargs: Any) -> int:
        query_kwargs.setdefault("limit", 100000)
        rows = self.query_messages(**query_kwargs)
        with open(csv_path, "w", encoding="utf-8-sig", newline="") as f:
            writer = csv.writer(f)
            writer.writerow(
                [
                    "ID",
                    "일시",
                    "구분",
                    "상대방",
                    "상대IP",
                    "발신닉네임",
                    "발신PC명",
                    "유형",
                    "본문",
                    "첨부경로",
                ]
            )
            for r in rows:
                writer.writerow(
                    [
                        r["id"],
                        r["timestamp"],
                        "수신" if r["direction"] == "IN" else "발신",
                        r["peer_display"],
                        r["peer_ip"],
                        r["sender_nick"],
                        r["sender_cn"],
                        r["msg_type"],
                        r["body_text"],
                        r["attachment_path"],
                    ]
                )
        return len(rows)
