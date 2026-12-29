"""Entrypoint for X-PopUp passive packet logger and history viewer."""
from __future__ import annotations

import argparse
import os
import signal
import sys
import time

# Allow running both as `python -m xpopup_logger.main`, `python xpopup_logger/main.py`,
# and as a PyInstaller frozen single-file executable.
_HERE = os.path.dirname(os.path.abspath(__file__))
_PARENT = os.path.dirname(_HERE)
if not getattr(sys, "frozen", False) and _PARENT not in sys.path:
    sys.path.insert(0, _PARENT)

from xpopup_logger.packet_sniffer import XPopupSniffer, detect_local_ip
from xpopup_logger.protocol_parser import ParsedMessage
from xpopup_logger.storage import MessageStorage


def get_app_dir() -> str:
    """Return the executable directory when frozen, or script directory otherwise."""
    if getattr(sys, "frozen", False):
        return os.path.dirname(os.path.abspath(sys.executable))
    return _HERE


DEFAULT_DB_PATH = os.path.join(get_app_dir(), "data", "xpopup_history.db")


def _seed_defaults(storage: MessageStorage) -> None:
    # Helpful clinic defaults (only applied if alias is currently empty)
    storage.seed_peer_alias_if_empty("192.168.0.125", "5진료실")


def run_cli(storage: MessageStorage, sniffer: XPopupSniffer) -> int:
    def on_msg(msg: ParsedMessage) -> None:
        row_id = storage.save_message(msg)
        if row_id is not None:
            tag = "IN " if msg.direction == "IN" else "OUT"
            preview = " ".join(msg.body_text.splitlines())[:80]
            print(
                f"[{tag}] #{row_id} peer={msg.peer_ip} nick={msg.sender_nick} "
                f"type={msg.msg_type} body={preview}",
                flush=True,
            )

    sniffer.on_message = on_msg
    sniffer.reassembler.on_message = on_msg
    sniffer.on_error = lambda e: print(f"[ERROR] {e}", flush=True)

    if not sniffer.start():
        print(f"[FAIL] {sniffer.last_error}", flush=True)
        return 1

    print(
        f"[READY] PID={os.getpid()} listening on {sniffer.local_ip}:{sniffer.target_port} "
        f"-> DB: {storage.db_path}",
        flush=True,
    )

    stop_flag = False

    def _sig(_signum, _frame):
        nonlocal stop_flag
        stop_flag = True

    signal.signal(signal.SIGINT, _sig)
    signal.signal(signal.SIGTERM, _sig)

    try:
        while not stop_flag and sniffer.running:
            time.sleep(0.3)
    finally:
        sniffer.stop()
        storage.close()
        print("[STOPPED] X-PopUp logger stopped cleanly.", flush=True)
    return 0


def run_gui(storage: MessageStorage, sniffer: XPopupSniffer) -> int:
    import tkinter as tk
    from xpopup_logger.viewer_gui import XPopupLoggerApp

    root = tk.Tk()
    XPopupLoggerApp(root, storage=storage, sniffer=sniffer)
    root.mainloop()
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="X-PopUp 수발신 패킷 기록기 및 조회창")
    parser.add_argument("--ip", default=None, help="감시할 로컬 NIC IP (기본: 자동 감지)")
    parser.add_argument("--port", type=int, default=2040, help="X-PopUp TCP 포트 (기본: 2040)")
    parser.add_argument("--db", default=DEFAULT_DB_PATH, help="SQLite DB 경로")
    parser.add_argument("--cli", action="store_true", help="GUI 없이 콘솔 모드로 실행")
    args = parser.parse_args()

    local_ip = args.ip or detect_local_ip()
    storage = MessageStorage(args.db)
    _seed_defaults(storage)
    sniffer = XPopupSniffer(local_ip=local_ip, target_port=args.port)

    if args.cli:
        return run_cli(storage, sniffer)
    return run_gui(storage, sniffer)


if __name__ == "__main__":
    sys.exit(main())
