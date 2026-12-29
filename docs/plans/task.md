| ID | Task | Status | Verification |
|---|---|---|---|
| T1 | Design doc & implementation plan | DONE | `docs/plans/2026-12-29-xpopup-logger-*.md` created |
| T2 | Python Protocol & RTF parser (`protocol_parser.py`) | DONE | `test_protocol_parser.py` (6/6 PASS) |
| T3 | Python SQLite storage layer (`storage.py`) | DONE | `test_storage.py` (2/2 PASS) |
| T4 | Python low-overhead sniffer (`packet_sniffer.py`) | DONE | `test_packet_sniffer.py` (2/2 PASS) |
| T5 | Python Tkinter GUI & PyInstaller single EXE | DONE | `dist/XPopupLogger.exe` (10.89 MB) |
| T6 | Rust native Win32 port (`xpopup_logger_rs/`) & release EXE | DONE | `cargo test` (8/8 PASS, 0.04s); live 5진료실 capture verified |
| T7 | Custom icon & Windows system tray residency (`icon.rs`, `gui.rs`, `--tray`) | DONE | `--tray` smoke test passed (0 warnings) |
| T8 | First-run Task Scheduler autostart, single-instance guard & network-folder safety | DONE | `dist/XPopupLogger_Rust.exe` (628.5 KB, `Created by Dr.Joo`) |
| T9 | Windows 7 (32/64-bit) compatible packet build (`xpopup_logger_win7/`) | DONE | `dist/XPopupLogger_Win7.exe` (567.0 KB), 8/8 tests PASS, PE32 audit clean |
| T10 | No-UAC universal Win7+ Win32 UI monitor (`xpopup_logger_nouac/`) | DONE | `dist/XPopupLogger_NoUAC.exe` (460.0 KB), 4/4 tests PASS, zero sockets/admin imports, live `TRecvForm` capture verified (RAM 11.92 MB), pushed to GitHub |
