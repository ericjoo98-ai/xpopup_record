"""Tkinter desktop GUI for X-PopUp live packet logger and message history viewer."""
from __future__ import annotations

import os
import queue
import tkinter as tk
from tkinter import filedialog, messagebox, simpledialog, ttk
from typing import Any, Dict, List, Optional

from xpopup_logger.packet_sniffer import XPopupSniffer
from xpopup_logger.protocol_parser import ParsedMessage
from xpopup_logger.storage import MessageStorage

PERIOD_OPTIONS = [
    ("오늘", 1),
    ("최근 7일", 7),
    ("최근 30일", 30),
    ("전체 기간", None),
]

DIRECTION_OPTIONS = [
    ("전체", "ALL"),
    ("수신", "IN"),
    ("발신", "OUT"),
]


class PeerAliasDialog(tk.Toplevel):
    """Modal dialog to view and edit IP -> clinic room/PC aliases."""

    def __init__(self, parent: tk.Widget, storage: MessageStorage, on_saved) -> None:
        super().__init__(parent)
        self.title("상대 PC 별칭 관리")
        self.geometry("560x360")
        self.transient(parent)
        self.grab_set()
        self.storage = storage
        self.on_saved = on_saved

        top_lbl = ttk.Label(
            self,
            text="IP를 더블클릭하거나 선택 후 '별칭 수정'을 눌러 진료실/부서 이름을 지정하세요.",
        )
        top_lbl.pack(fill=tk.X, padx=10, pady=(10, 4))

        cols = ("ip", "alias", "last_nick", "last_cn")
        self.tree = ttk.Treeview(self, columns=cols, show="headings", height=11)
        self.tree.heading("ip", text="IP 주소")
        self.tree.heading("alias", text="지정 별칭")
        self.tree.heading("last_nick", text="자동인식 닉네임")
        self.tree.heading("last_cn", text="PC명")
        self.tree.column("ip", width=120)
        self.tree.column("alias", width=150)
        self.tree.column("last_nick", width=140)
        self.tree.column("last_cn", width=110)
        self.tree.pack(fill=tk.BOTH, expand=True, padx=10, pady=4)
        self.tree.bind("<Double-1>", lambda _e: self._edit_selected())

        btn_bar = ttk.Frame(self)
        btn_bar.pack(fill=tk.X, padx=10, pady=(4, 10))
        ttk.Button(btn_bar, text="별칭 수정", command=self._edit_selected).pack(
            side=tk.LEFT, padx=(0, 6)
        )
        ttk.Button(btn_bar, text="새 IP 추가", command=self._add_new).pack(side=tk.LEFT)
        ttk.Button(btn_bar, text="닫기", command=self.destroy).pack(side=tk.RIGHT)

        self._reload()

    def _reload(self) -> None:
        for item in self.tree.get_children():
            self.tree.delete(item)
        for p in self.storage.list_peers():
            self.tree.insert(
                "",
                tk.END,
                iid=p["ip"],
                values=(p["ip"], p["alias"], p["last_nick"], p["last_cn"]),
            )

    def _edit_selected(self) -> None:
        sel = self.tree.selection()
        if not sel:
            return
        ip = sel[0]
        cur_alias = self.tree.item(ip, "values")[1]
        new_alias = simpledialog.askstring(
            "별칭 수정", f"{ip} 의 별칭을 입력하세요 (비우면 자동인식 사용):", initialvalue=cur_alias, parent=self
        )
        if new_alias is not None:
            self.storage.set_peer_alias(ip, new_alias)
            self._reload()
            if self.on_saved:
                self.on_saved()

    def _add_new(self) -> None:
        ip = simpledialog.askstring("새 IP 추가", "IP 주소를 입력하세요 (예: 192.168.0.125):", parent=self)
        if not ip or not ip.strip():
            return
        alias = simpledialog.askstring("별칭 입력", f"{ip.strip()} 의 별칭을 입력하세요:", parent=self)
        if alias is not None:
            self.storage.set_peer_alias(ip.strip(), alias.strip())
            self._reload()
            if self.on_saved:
                self.on_saved()


class XPopupLoggerApp:
    """Main Tkinter desktop application combining live sniffer and searchable log viewer."""

    def __init__(
        self,
        root: tk.Tk,
        storage: MessageStorage,
        sniffer: XPopupSniffer,
    ) -> None:
        self.root = root
        self.storage = storage
        self.sniffer = sniffer
        self._event_queue: queue.Queue = queue.Queue()
        self._rows_by_id: Dict[str, Dict[str, Any]] = {}
        self._search_after_id: Optional[str] = None
        self._selected_row: Optional[Dict[str, Any]] = None

        self.root.title(f"X-PopUp 수발신 기록기 ({self.sniffer.local_ip}:2040)")
        self.root.geometry("980x660")
        self.root.minsize(780, 500)

        self._setup_style()
        self._build_ui()
        self.root.protocol("WM_DELETE_WINDOW", self._on_close)

        # Hook sniffer callbacks
        self.sniffer.on_message = self._on_sniffer_message
        self.sniffer.reassembler.on_message = self._on_sniffer_message
        self.sniffer.on_error = self._on_sniffer_error

        self.sniffer.start()
        self._update_status_bar()
        self._refresh_list()
        self._poll_events()

    def _setup_style(self) -> None:
        style = ttk.Style(self.root)
        for theme in ("vista", "xpnative", "clam"):
            if theme in style.theme_names():
                style.theme_use(theme)
                break
        default_font = ("Malgun Gothic", 9)
        self.root.option_add("*Font", default_font)
        style.configure("Treeview", rowheight=24, font=("Malgun Gothic", 9))
        style.configure("Treeview.Heading", font=("Malgun Gothic", 9, "bold"))

    def _build_ui(self) -> None:
        # 1. Top status & action bar
        top_bar = ttk.Frame(self.root, padding=(10, 8, 10, 4))
        top_bar.pack(fill=tk.X)

        self.status_dot = tk.Label(top_bar, text="●", font=("Malgun Gothic", 11))
        self.status_dot.pack(side=tk.LEFT)
        self.status_lbl = ttk.Label(top_bar, text="초기화 중...", font=("Malgun Gothic", 9, "bold"))
        self.status_lbl.pack(side=tk.LEFT, padx=(4, 14))

        self.stats_lbl = ttk.Label(top_bar, text="")
        self.stats_lbl.pack(side=tk.LEFT)

        ttk.Button(top_bar, text="새로고침", command=self._refresh_list).pack(side=tk.RIGHT, padx=(4, 0))
        ttk.Button(top_bar, text="CSV 내보내기", command=self._export_csv).pack(side=tk.RIGHT, padx=(4, 0))
        ttk.Button(top_bar, text="별칭 관리", command=self._open_alias_dialog).pack(side=tk.RIGHT, padx=(4, 0))
        self.pause_btn = ttk.Button(top_bar, text="일시정지", command=self._toggle_pause)
        self.pause_btn.pack(side=tk.RIGHT, padx=(4, 0))

        # 2. Filter bar
        flt_bar = ttk.Frame(self.root, padding=(10, 4, 10, 6))
        flt_bar.pack(fill=tk.X)

        ttk.Label(flt_bar, text="구분:").pack(side=tk.LEFT)
        self.dir_var = tk.StringVar(value="전체")
        dir_cb = ttk.Combobox(
            flt_bar,
            textvariable=self.dir_var,
            values=[label for label, _ in DIRECTION_OPTIONS],
            state="readonly",
            width=7,
        )
        dir_cb.pack(side=tk.LEFT, padx=(4, 10))
        dir_cb.bind("<<ComboboxSelected>>", lambda _e: self._refresh_list())

        ttk.Label(flt_bar, text="기간:").pack(side=tk.LEFT)
        self.period_var = tk.StringVar(value="최근 7일")
        period_cb = ttk.Combobox(
            flt_bar,
            textvariable=self.period_var,
            values=[label for label, _ in PERIOD_OPTIONS],
            state="readonly",
            width=10,
        )
        period_cb.pack(side=tk.LEFT, padx=(4, 10))
        period_cb.bind("<<ComboboxSelected>>", lambda _e: self._refresh_list())

        ttk.Label(flt_bar, text="검색:").pack(side=tk.LEFT)
        self.kw_var = tk.StringVar()
        kw_entry = ttk.Entry(flt_bar, textvariable=self.kw_var, width=28)
        kw_entry.pack(side=tk.LEFT, padx=(4, 6))
        kw_entry.bind("<Return>", lambda _e: self._refresh_list())
        self.kw_var.trace_add("write", lambda *_a: self._schedule_search())

        ttk.Button(flt_bar, text="초기화", command=self._reset_filters).pack(side=tk.LEFT, padx=(0, 12))

        self.hide_auto_var = tk.BooleanVar(value=False)
        ttk.Checkbutton(
            flt_bar,
            text="자동발신(AI) 숨기기",
            variable=self.hide_auto_var,
            command=self._refresh_list,
        ).pack(side=tk.LEFT)

        # 3. Main split pane (List top + Detail bottom)
        paned = ttk.PanedWindow(self.root, orient=tk.VERTICAL)
        paned.pack(fill=tk.BOTH, expand=True, padx=10, pady=(0, 10))

        # List frame
        list_frame = ttk.Frame(paned)
        cols = ("timestamp", "direction", "peer", "sender", "msg_type", "preview")
        self.tree = ttk.Treeview(list_frame, columns=cols, show="headings", selectmode="browse")
        self.tree.heading("timestamp", text="시간")
        self.tree.heading("direction", text="구분")
        self.tree.heading("peer", text="상대방")
        self.tree.heading("sender", text="발신자")
        self.tree.heading("msg_type", text="유형")
        self.tree.heading("preview", text="내용 미리보기")

        self.tree.column("timestamp", width=140, stretch=False)
        self.tree.column("direction", width=55, anchor=tk.CENTER, stretch=False)
        self.tree.column("peer", width=135, stretch=False)
        self.tree.column("sender", width=140, stretch=False)
        self.tree.column("msg_type", width=55, anchor=tk.CENTER, stretch=False)
        self.tree.column("preview", width=400, stretch=True)

        self.tree.tag_configure("IN", background="#F0F7FF")
        self.tree.tag_configure("OUT", background="#F4FBF4")

        vsb = ttk.Scrollbar(list_frame, orient=tk.VERTICAL, command=self.tree.yview)
        self.tree.configure(yscrollcommand=vsb.set)
        self.tree.pack(side=tk.LEFT, fill=tk.BOTH, expand=True)
        vsb.pack(side=tk.RIGHT, fill=tk.Y)
        self.tree.bind("<<TreeviewSelect>>", self._on_select_row)
        paned.add(list_frame, weight=3)

        # Detail frame
        detail_frame = ttk.Frame(paned, padding=(0, 6, 0, 0))
        meta_bar = ttk.Frame(detail_frame)
        meta_bar.pack(fill=tk.X, pady=(0, 4))

        self.detail_meta_lbl = ttk.Label(
            meta_bar,
            text="목록에서 메시지를 선택하면 전체 내용이 표시됩니다.",
            font=("Malgun Gothic", 9, "bold"),
        )
        self.detail_meta_lbl.pack(side=tk.LEFT)

        self.open_att_btn = ttk.Button(
            meta_bar, text="첨부 열기", command=self._open_attachment, state=tk.DISABLED
        )
        self.open_att_btn.pack(side=tk.RIGHT, padx=(4, 0))
        self.set_alias_btn = ttk.Button(
            meta_bar, text="이 상대 별칭 설정", command=self._quick_set_alias, state=tk.DISABLED
        )
        self.set_alias_btn.pack(side=tk.RIGHT, padx=(4, 0))
        self.copy_btn = ttk.Button(
            meta_bar, text="본문 복사", command=self._copy_detail, state=tk.DISABLED
        )
        self.copy_btn.pack(side=tk.RIGHT)

        text_wrap = ttk.Frame(detail_frame)
        text_wrap.pack(fill=tk.BOTH, expand=True)
        self.detail_text = tk.Text(
            text_wrap,
            wrap=tk.WORD,
            height=9,
            font=("Malgun Gothic", 10),
            bg="#FFFFFF",
            relief=tk.SOLID,
            borderwidth=1,
            padx=8,
            pady=6,
        )
        d_vsb = ttk.Scrollbar(text_wrap, orient=tk.VERTICAL, command=self.detail_text.yview)
        self.detail_text.configure(yscrollcommand=d_vsb.set, state=tk.DISABLED)
        self.detail_text.pack(side=tk.LEFT, fill=tk.BOTH, expand=True)
        d_vsb.pack(side=tk.RIGHT, fill=tk.Y)
        paned.add(detail_frame, weight=2)

    def _on_sniffer_message(self, msg: ParsedMessage) -> None:
        row_id = self.storage.save_message(msg)
        if row_id is not None:
            self._event_queue.put(("NEW_MSG", row_id))

    def _on_sniffer_error(self, err_msg: str) -> None:
        self._event_queue.put(("ERROR", err_msg))

    def _poll_events(self) -> None:
        need_refresh = False
        while True:
            try:
                kind, _payload = self._event_queue.get_nowait()
            except queue.Empty:
                break
            if kind == "NEW_MSG":
                need_refresh = True
            elif kind == "ERROR":
                self._update_status_bar()
        if need_refresh:
            self._refresh_list(preserve_selection=True)
            self._update_status_bar()
        self.root.after(400, self._poll_events)

    def _update_status_bar(self) -> None:
        if self.sniffer.running and not self.sniffer.paused:
            self.status_dot.configure(fg="#16A34A")
            self.status_lbl.configure(
                text=f"실시간 기록 중 ({self.sniffer.local_ip}:{self.sniffer.target_port})"
            )
            self.pause_btn.configure(text="일시정지", state=tk.NORMAL)
        elif self.sniffer.running and self.sniffer.paused:
            self.status_dot.configure(fg="#D97706")
            self.status_lbl.configure(text="기록 일시정지됨")
            self.pause_btn.configure(text="기록 재개", state=tk.NORMAL)
        else:
            self.status_dot.configure(fg="#DC2626")
            err = self.sniffer.last_error or "읽기 전용 모드 (관리자 권한으로 실행 필요)"
            self.status_lbl.configure(text=err)
            self.pause_btn.configure(text="일시정지", state=tk.DISABLED)

        st = self.storage.get_stats()
        self.stats_lbl.configure(
            text=f"전체 {st['total']}건 | 오늘 {st['today']}건 (수신 {st['in_count']} / 발신 {st['out_count']})"
        )

    def _current_filters(self) -> Dict[str, Any]:
        dir_map = dict(DIRECTION_OPTIONS)
        period_map = dict(PERIOD_OPTIONS)
        return {
            "direction": dir_map.get(self.dir_var.get(), "ALL"),
            "days": period_map.get(self.period_var.get(), None),
            "keyword": self.kw_var.get(),
            "hide_auto": self.hide_auto_var.get(),
            "limit": 500,
        }

    def _schedule_search(self) -> None:
        if self._search_after_id is not None:
            self.root.after_cancel(self._search_after_id)
        self._search_after_id = self.root.after(250, self._refresh_list)

    def _reset_filters(self) -> None:
        self.dir_var.set("전체")
        self.period_var.set("최근 7일")
        self.kw_var.set("")
        self.hide_auto_var.set(False)
        self._refresh_list()

    def _refresh_list(self, preserve_selection: bool = False) -> None:
        self._search_after_id = None
        prev_sel = self.tree.selection()[0] if (preserve_selection and self.tree.selection()) else None

        rows = self.storage.query_messages(**self._current_filters())
        for item in self.tree.get_children():
            self.tree.delete(item)
        self._rows_by_id.clear()

        for r in rows:
            iid = str(r["id"])
            self._rows_by_id[iid] = r
            dir_kr = "수신" if r["direction"] == "IN" else "발신"
            peer_txt = (
                f"{r['peer_display']} ({r['peer_ip']})"
                if r["peer_display"] != r["peer_ip"]
                else r["peer_ip"]
            )
            sender_txt = r["sender_nick"] or r["sender_cn"] or "-"
            preview = " ".join(r["body_text"].splitlines())[:120]
            if r["has_image"]:
                preview = "[이미지] " + preview
            self.tree.insert(
                "",
                tk.END,
                iid=iid,
                values=(r["timestamp"], dir_kr, peer_txt, sender_txt, r["msg_type"], preview),
                tags=(r["direction"],),
            )

        if prev_sel and prev_sel in self._rows_by_id:
            self.tree.selection_set(prev_sel)
        self._update_status_bar()

    def _on_select_row(self, _event=None) -> None:
        sel = self.tree.selection()
        if not sel:
            return
        row = self._rows_by_id.get(sel[0])
        if not row:
            return
        self._selected_row = row

        dir_kr = "수신" if row["direction"] == "IN" else "발신"
        sender_desc = row["sender_nick"]
        if row["sender_cn"]:
            sender_desc = f"{sender_desc} ({row['sender_cn']})" if sender_desc else row["sender_cn"]
        self.detail_meta_lbl.configure(
            text=f"[{dir_kr}] {row['timestamp']}  |  상대: {row['peer_display']} ({row['peer_ip']})  |  발신자: {sender_desc or '-'}"
        )

        self.detail_text.configure(state=tk.NORMAL)
        self.detail_text.delete("1.0", tk.END)
        self.detail_text.insert("1.0", row["body_text"])
        if row["attachment_path"]:
            self.detail_text.insert(tk.END, f"\n\n[저장된 첨부] {row['attachment_path']}")
        self.detail_text.configure(state=tk.DISABLED)

        self.copy_btn.configure(state=tk.NORMAL)
        self.set_alias_btn.configure(state=tk.NORMAL)
        has_att = bool(row["attachment_path"]) and any(
            os.path.exists(p) for p in row["attachment_path"].split(";") if p
        )
        self.open_att_btn.configure(state=tk.NORMAL if has_att else tk.DISABLED)

    def _copy_detail(self) -> None:
        if not self._selected_row:
            return
        self.root.clipboard_clear()
        self.root.clipboard_append(self._selected_row["body_text"])

    def _quick_set_alias(self) -> None:
        if not self._selected_row:
            return
        ip = self._selected_row["peer_ip"]
        cur = self._selected_row["peer_display"]
        init_val = "" if cur == ip else cur
        new_alias = simpledialog.askstring(
            "상대 별칭 설정",
            f"{ip} 의 표시 별칭을 입력하세요 (예: 5진료실):",
            initialvalue=init_val,
            parent=self.root,
        )
        if new_alias is not None:
            self.storage.set_peer_alias(ip, new_alias)
            self._refresh_list(preserve_selection=True)
            self._on_select_row()

    def _open_attachment(self) -> None:
        if not self._selected_row or not self._selected_row["attachment_path"]:
            return
        first_path = self._selected_row["attachment_path"].split(";")[0]
        if os.path.exists(first_path):
            os.startfile(first_path)

    def _open_alias_dialog(self) -> None:
        PeerAliasDialog(self.root, self.storage, on_saved=self._refresh_list)

    def _toggle_pause(self) -> None:
        if self.sniffer.paused:
            self.sniffer.resume()
        else:
            self.sniffer.pause()
        self._update_status_bar()

    def _export_csv(self) -> None:
        path = filedialog.asksaveasfilename(
            title="CSV로 내보내기",
            defaultextension=".csv",
            filetypes=[("CSV 파일", "*.csv"), ("모든 파일", "*.*")],
            initialfile="xpopup_messages.csv",
        )
        if not path:
            return
        filters = self._current_filters()
        filters.pop("limit", None)
        cnt = self.storage.export_csv(path, **filters)
        messagebox.showinfo("내보내기 완료", f"총 {cnt}건을 저장했습니다.\n{path}")

    def _on_close(self) -> None:
        if self.sniffer.running:
            ans = messagebox.askyesnocancel(
                "종료 확인",
                "창을 닫으면 실시간 수발신 기록도 중단됩니다.\n\n"
                "[예] 기록 중단 후 완전 종료\n"
                "[아니오] 작업표시줄로 최소화 (기록 유지)",
                parent=self.root,
            )
            if ans is None:
                return
            if ans is False:
                self.root.iconify()
                return
        self.sniffer.stop()
        self.storage.close()
        self.root.destroy()
