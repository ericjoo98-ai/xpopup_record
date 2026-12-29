"""Low-overhead Windows SIO_RCVALL raw socket sniffer & TCP 2040 stream reassembler."""
from __future__ import annotations

import ctypes
import socket
import struct
import threading
import time
from dataclasses import dataclass, field
from typing import Callable, Dict, Optional, Tuple

from xpopup_logger.protocol_parser import (
    ParsedMessage,
    parse_xpopup_stream,
    stream_is_complete,
)

TCP_FIN = 0x01
TCP_SYN = 0x02
TCP_RST = 0x04

MAX_FLOW_BYTES = 20 * 1024 * 1024  # 20 MB per flow safeguard


def is_admin() -> bool:
    try:
        return bool(ctypes.windll.shell32.IsUserAnAdmin())
    except Exception:
        return False


def detect_local_ip() -> str:
    """Detect the primary LAN IPv4 address used for clinic network traffic."""
    try:
        s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        s.connect(("192.168.0.1", 80))
        ip = s.getsockname()[0]
        s.close()
        if ip and not ip.startswith("127."):
            return ip
    except Exception:
        pass
    try:
        ip = socket.gethostbyname(socket.gethostname())
        if ip and not ip.startswith("127."):
            return ip
    except Exception:
        pass
    return "127.0.0.1"


@dataclass
class _FlowState:
    src_ip: str
    dst_ip: str
    base_seq: Optional[int] = None
    segments: Dict[int, bytes] = field(default_factory=dict)
    total_bytes: int = 0
    last_seen: float = 0.0
    flushed: bool = False

    def add_segment(self, seq: int, payload: bytes, now: float) -> None:
        self.last_seen = now
        if not payload:
            return
        if self.total_bytes >= MAX_FLOW_BYTES:
            return
        if self.base_seq is None:
            self.base_seq = seq
        else:
            rel = (seq - self.base_seq) & 0xFFFFFFFF
            if rel > 0x80000000:
                self.base_seq = seq
        prev = self.segments.get(seq)
        if prev is None or len(payload) > len(prev):
            delta = len(payload) - (len(prev) if prev else 0)
            self.segments[seq] = payload
            self.total_bytes += delta

    def assemble(self) -> bytes:
        if not self.segments or self.base_seq is None:
            return b""
        base = self.base_seq
        ordered = sorted(
            self.segments.items(),
            key=lambda kv: (kv[0] - base) & 0xFFFFFFFF,
        )
        out = bytearray()
        cur_end = 0
        for seq, data in ordered:
            rel = (seq - base) & 0xFFFFFFFF
            if rel < cur_end:
                overlap = cur_end - rel
                if overlap >= len(data):
                    continue
                data = data[overlap:]
                rel = cur_end
            out.extend(data)
            cur_end = rel + len(data)
        return bytes(out)


class TCPStreamReassembler:
    """Reassembles IPv4/TCP streams targeting port 2040 with minimal overhead."""

    def __init__(
        self,
        local_ip: str,
        target_port: int = 2040,
        on_message: Optional[Callable[[ParsedMessage], None]] = None,
        idle_timeout_sec: float = 30.0,
    ) -> None:
        self.local_ip = local_ip
        self.target_port = target_port
        self.on_message = on_message
        self.idle_timeout_sec = idle_timeout_sec
        self._flows: Dict[Tuple[str, int, str, int], _FlowState] = {}
        self.packets_matched = 0
        self.messages_emitted = 0

    def _emit_flow(self, key: Tuple[str, int, str, int], remove: bool = True) -> None:
        flow = self._flows.get(key)
        if flow is None:
            return
        if not flow.flushed and flow.segments:
            assembled = flow.assemble()
            msgs = parse_xpopup_stream(
                assembled,
                src_ip=flow.src_ip,
                dst_ip=flow.dst_ip,
                local_ip=self.local_ip,
            )
            flow.flushed = True
            for msg in msgs:
                self.messages_emitted += 1
                if self.on_message:
                    self.on_message(msg)
        if remove:
            self._flows.pop(key, None)

    def feed_raw_packet(
        self, buf: memoryview, n: int, now: Optional[float] = None
    ) -> bool:
        """Process one raw IPv4 packet. Returns True if it matched target TCP port."""
        if n < 40:
            return False
        v_ihl = buf[0]
        if (v_ihl >> 4) != 4 or buf[9] != 6:  # IPv4 + TCP only
            return False
        ihl = (v_ihl & 0x0F) << 2
        if ihl < 20 or n < ihl + 20:
            return False

        # Only client -> server packets destined to X-PopUp port 2040
        dst_port = (buf[ihl + 2] << 8) | buf[ihl + 3]
        if dst_port != self.target_port:
            return False

        self.packets_matched += 1
        src_port = (buf[ihl] << 8) | buf[ihl + 1]
        seq = struct.unpack_from("!I", buf, ihl + 4)[0]
        tcp_hdr_len = ((buf[ihl + 12] >> 4) & 0x0F) << 2
        flags = buf[ihl + 13]

        data_start = ihl + tcp_hdr_len
        if data_start > n:
            return True

        # Handle both Ethernet padding and Windows LSO (ip_total_len == 0)
        ip_total_len = (buf[2] << 8) | buf[3]
        if data_start <= ip_total_len <= n:
            data_end = ip_total_len
        else:
            data_end = n

        src_ip = socket.inet_ntoa(bytes(buf[12:16]))
        dst_ip = socket.inet_ntoa(bytes(buf[16:20]))
        if src_ip != self.local_ip and dst_ip != self.local_ip:
            return True

        ts = time.monotonic() if now is None else now
        key = (src_ip, src_port, dst_ip, dst_port)

        if flags & TCP_SYN:
            # Fresh connection on same 4-tuple resets previous state
            self._flows[key] = _FlowState(
                src_ip=src_ip,
                dst_ip=dst_ip,
                base_seq=(seq + 1) & 0xFFFFFFFF,
                last_seen=ts,
            )
            return True

        flow = self._flows.get(key)
        if flow is None:
            if data_end <= data_start:
                return True
            flow = _FlowState(src_ip=src_ip, dst_ip=dst_ip, last_seen=ts)
            self._flows[key] = flow

        if data_end > data_start and not flow.flushed:
            payload = bytes(buf[data_start:data_end])
            flow.add_segment(seq, payload, ts)
            # Immediate real-time flush as soon as full X-PopUp payload arrives
            if b"sendend\r\n" in payload or (
                flow.total_bytes >= 100 and stream_is_complete(flow.assemble())
            ):
                self._emit_flow(key, remove=False)

        if flags & (TCP_FIN | TCP_RST):
            self._emit_flow(key, remove=True)

        return True

    def sweep_idle_flows(self, now: Optional[float] = None) -> int:
        if not self._flows:
            return 0
        ts = time.monotonic() if now is None else now
        stale = [
            k
            for k, f in self._flows.items()
            if (ts - f.last_seen) >= self.idle_timeout_sec
        ]
        for k in stale:
            self._emit_flow(k, remove=True)
        return len(stale)


class XPopupSniffer:
    """Background thread capturing TCP 2040 traffic via Windows SIO_RCVALL."""

    def __init__(
        self,
        local_ip: Optional[str] = None,
        target_port: int = 2040,
        on_message: Optional[Callable[[ParsedMessage], None]] = None,
        on_error: Optional[Callable[[str], None]] = None,
    ) -> None:
        self.local_ip = local_ip or detect_local_ip()
        self.target_port = target_port
        self.on_message = on_message
        self.on_error = on_error

        self.reassembler = TCPStreamReassembler(
            local_ip=self.local_ip,
            target_port=self.target_port,
            on_message=on_message,
        )
        self._stop_event = threading.Event()
        self._paused = False
        self._thread: Optional[threading.Thread] = None
        self.running = False
        self.last_error = ""
        self.packets_seen = 0

    def start(self) -> bool:
        if self.running:
            return True
        if not is_admin():
            self.last_error = "관리자 권한이 없어 읽기 전용 모드로 실행됩니다."
            if self.on_error:
                self.on_error(self.last_error)
            return False

        # Test socket open synchronously so caller knows immediately if bind succeeded
        try:
            sock = self._open_raw_socket()
        except Exception as e:
            self.last_error = f"패킷 감시 시작 실패: {e}"
            if self.on_error:
                self.on_error(self.last_error)
            return False

        self._stop_event.clear()
        self.running = True
        self.last_error = ""
        self._thread = threading.Thread(
            target=self._run_loop, args=(sock,), name="XPopupSniffer", daemon=True
        )
        self._thread.start()
        return True

    def _open_raw_socket(self) -> socket.socket:
        sock = socket.socket(socket.AF_INET, socket.SOCK_RAW, socket.IPPROTO_IP)
        sock.bind((self.local_ip, 0))
        sock.setsockopt(socket.IPPROTO_IP, socket.IP_HDRINCL, 1)
        # Increase OS receive buffer so burst LAN traffic doesn't drop packets
        try:
            sock.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 4 * 1024 * 1024)
        except OSError:
            pass
        sock.ioctl(socket.SIO_RCVALL, socket.RCVALL_ON)
        sock.settimeout(0.5)
        return sock

    def _run_loop(self, sock: socket.socket) -> None:
        buf = bytearray(65535)
        mv = memoryview(buf)
        port_hi = (self.target_port >> 8) & 0xFF
        port_lo = self.target_port & 0xFF
        last_sweep = time.monotonic()

        try:
            while not self._stop_event.is_set():
                try:
                    n, _ = sock.recvfrom_into(buf)
                except socket.timeout:
                    now = time.monotonic()
                    if now - last_sweep >= 5.0:
                        self.reassembler.sweep_idle_flows(now)
                        last_sweep = now
                    continue
                except OSError:
                    if self._stop_event.is_set():
                        break
                    raise

                self.packets_seen += 1
                if self._paused or n < 40:
                    continue

                # Ultra-fast inline pre-filter: IPv4 + TCP + dst_port == 2040
                if buf[9] != 6:
                    continue
                v_ihl = buf[0]
                if (v_ihl >> 4) != 4:
                    continue
                ihl = (v_ihl & 0x0F) << 2
                if n < ihl + 20:
                    continue
                if buf[ihl + 2] != port_hi or buf[ihl + 3] != port_lo:
                    continue

                self.reassembler.feed_raw_packet(mv, n)

                now = time.monotonic()
                if now - last_sweep >= 5.0:
                    self.reassembler.sweep_idle_flows(now)
                    last_sweep = now
        except Exception as e:
            self.last_error = str(e)
            if self.on_error:
                self.on_error(self.last_error)
        finally:
            self.running = False
            try:
                sock.ioctl(socket.SIO_RCVALL, socket.RCVALL_OFF)
            except Exception:
                pass
            try:
                sock.close()
            except Exception:
                pass

    def pause(self) -> None:
        self._paused = True

    def resume(self) -> None:
        self._paused = False

    @property
    def paused(self) -> bool:
        return self._paused

    def stop(self) -> None:
        self._stop_event.set()
        if self._thread and self._thread.is_alive():
            self._thread.join(timeout=2.0)
        self.running = False
