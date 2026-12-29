# X-PopUp Packet Logger & Viewer Implementation Plan

> **For Antigravity:** REQUIRED WORKFLOW: Execute task-by-task in single-flow mode, updating `docs/plans/task.md` as each task completes.

**Goal:** Build a zero-dependency, low-overhead Windows TCP 2040 X-PopUp packet logger and Tkinter history viewer in `xpopup_logger/` without modifying existing `xpopup.exe` or `redtelephone.ahk`.

**Architecture:** Separate pure-Python modules for protocol/RTF parsing (`protocol_parser.py`), SQLite WAL storage (`storage.py`), raw-socket SIO_RCVALL sniffer + TCP seq reassembler (`packet_sniffer.py`), and Tkinter GUI (`viewer_gui.py`), launched via `main.py` or `run_xpopup_logger.bat`.

**Tech Stack:** Python 3.13 standard library (`socket`, `struct`, `sqlite3`, `tkinter`, `threading`, `queue`, `csv`, `unittest`).

---

### Task 1: Protocol & RTF Parser (`xpopup_logger/protocol_parser.py`)
- **Tests:** `xpopup_logger/tests/test_protocol_parser.py`
  - Parse real S2 blob (`rawcap_20260218_213734_983527_S2_blob.bin`) → verify nick `5진료실`, CN `DR5JOO`, IP `192.168.0.125`, decoded text `1234test테스트`.
  - Parse full TCP client→server handshake + MSG meta + blob stream.
  - Verify `SMP\x02` heartbeat stream is ignored.
  - Verify CP949 multi-line RTF, escaped braces `\{ \}`, unicode `\uN`, and embedded `{\pict ...}` PNG/BMP extraction.
  - Verify direct file transfer stream (`filename != _nextid$$$`) produces `FILE` record.
- **Verify:** `python -m unittest xpopup_logger/tests/test_protocol_parser.py -v`

### Task 2: SQLite Storage Layer (`xpopup_logger/storage.py`)
- **Tests:** `xpopup_logger/tests/test_storage.py`
  - Initialize DB in WAL mode, insert IN/OUT messages, prevent duplicate `dedup_key` within short window.
  - Auto-learn peer `last_nick`/`last_cn` and allow manual `alias` override (`192.168.0.125 -> 5진료실`).
  - Query by direction, date range, keyword, hide-auto-sender flag, and limit/offset.
  - Export filtered results to UTF-8-SIG CSV (Excel-safe Korean).
- **Verify:** `python -m unittest xpopup_logger/tests/test_storage.py -v`

### Task 3: Low-Overhead Raw Socket Sniffer & TCP Reassembler (`xpopup_logger/packet_sniffer.py`)
- **Tests:** `xpopup_logger/tests/test_packet_sniffer.py`
  - Build synthetic IPv4+TCP packets (normal, segmented across 3 MTU chunks, out-of-order seq, duplicate retransmission, non-2040 noise packet).
  - Verify fast pre-filter skips non-TCP / non-2040 packets without buffering.
  - Verify reassembler stitches segmented blob in exact seq order and emits parsed `CapturedMessage` with `IN`/`OUT` direction.
  - Verify idle flow cleanup releases memory.
- **Verify:** `python -m unittest xpopup_logger/tests/test_packet_sniffer.py -v`

### Task 4: Tkinter History Viewer GUI & Entrypoint (`xpopup_logger/viewer_gui.py`, `main.py`, `run_xpopup_logger.bat`)
- Build clean, responsive Korean Tkinter UI:
  - Status bar (capture state, local IP, today/total count, pause/resume, CSV export, alias manager).
  - Filter bar (direction, period, keyword search, hide `AI발신전용` checkbox).
  - Treeview message list + detail pane (copy text, open attachment/folder).
  - Safe close/minimize handling and clean sniffer shutdown.
  - Admin elevation `.bat` launcher + read-only fallback when launched without admin rights.
- **Verify:** Headless smoke import & GUI widget instantiation test + `--cli` mode check.

### Task 5: End-to-End Verification & 5진료실 (`192.168.0.125`) Live Test
- Run full unit test suite.
- Start `xpopup_logger/main.py --cli` in background (record exact PID!), send a test message to `192.168.0.125` via existing `xpopup_send.py` (or verify capture on live TCP 2040 traffic), confirm DB entry recorded cleanly, measure CPU/RAM usage, and stop ONLY that exact PID.
