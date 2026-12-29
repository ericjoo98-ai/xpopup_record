import os
import socket
import struct
import unittest

from xpopup_logger.packet_sniffer import TCPStreamReassembler

PROJECT_ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
S2_BLOB_PATH = os.path.join(PROJECT_ROOT, "rawcap_20260218_213734_983527_S2_blob.bin")


def build_ipv4_tcp_packet(
    src_ip: str,
    src_port: int,
    dst_ip: str,
    dst_port: int,
    seq: int,
    flags: int,
    payload: bytes,
    lso_zero_len: bool = False,
) -> bytes:
    ip_total = 0 if lso_zero_len else (20 + 20 + len(payload))
    ip_hdr = struct.pack(
        "!BBHHHBBH4s4s",
        0x45,  # version 4, IHL 5 (20 bytes)
        0,
        ip_total,
        1234,
        0,
        64,
        6,  # TCP
        0,
        socket.inet_aton(src_ip),
        socket.inet_aton(dst_ip),
    )
    tcp_hdr = struct.pack(
        "!HHLLBBHHH",
        src_port,
        dst_port,
        seq & 0xFFFFFFFF,
        0,
        (5 << 4),  # data offset 5 (20 bytes)
        flags,
        65535,
        0,
        0,
    )
    return ip_hdr + tcp_hdr + payload


class TestPacketSniffer(unittest.TestCase):
    def _make_sample_stream(self) -> bytes:
        with open(S2_BLOB_PATH, "rb") as f:
            blob = f.read()
        meta_fields = [
            "MSG", "HIDE", "X1-0.91", "1000-1000", "TEXT", "",
            "18", "49", "44", "77", "",
            "192.168.0.125", "5진료실", "DR5JOO", "90:DE:80:80:EC:6F",
            "X2-0.91", "1000-1000", "", "203", "4", "2040", "0",
            "4452354A4F4F", "", "", "", "", "", ""
        ]
        meta_line = ("\x02".join(meta_fields)).encode("cp949") + b"\r\n"
        return (
            b"\r\n\r\n"
            b"sendfile\r\n"
            + f"multfileinfo,1,{len(blob)},1000000\r\n".encode()
            + b"NULL\r\n"
            + f"{len(blob)},0,0,_nextid$$$,MEMORY,20060224,\r\n".encode()
            + meta_line
            + f"{len(blob)},{len(blob)}\r\n".encode()
            + blob
            + b"sendend\r\n"
        )

    def test_segmented_out_of_order_and_duplicate_packets(self):
        captured = []
        reasm = TCPStreamReassembler(
            local_ip="192.168.0.50",
            target_port=2040,
            on_message=captured.append,
        )
        stream = self._make_sample_stream()

        # Non-2040 noise packet (e.g. MySQL 3306) must be ignored immediately
        noise = build_ipv4_tcp_packet(
            "192.168.0.125", 50000, "192.168.0.50", 3306, 100, 0x18, b"SELECT 1"
        )
        reasm.feed_raw_packet(memoryview(noise), len(noise))
        self.assertEqual(len(reasm._flows), 0)

        # Split stream into 3 segments, send out of order + duplicate + LSO zero len
        c1 = stream[:400]
        c2 = stream[400:1500]
        c3 = stream[1500:]
        base_seq = 10000

        syn = build_ipv4_tcp_packet("192.168.0.125", 55123, "192.168.0.50", 2040, base_seq - 1, 0x02, b"")
        p1 = build_ipv4_tcp_packet("192.168.0.125", 55123, "192.168.0.50", 2040, base_seq, 0x18, c1)
        p2 = build_ipv4_tcp_packet("192.168.0.125", 55123, "192.168.0.50", 2040, base_seq + len(c1), 0x18, c2, lso_zero_len=True)
        p3 = build_ipv4_tcp_packet("192.168.0.125", 55123, "192.168.0.50", 2040, base_seq + len(c1) + len(c2), 0x18, c3)
        fin = build_ipv4_tcp_packet("192.168.0.125", 55123, "192.168.0.50", 2040, base_seq + len(stream), 0x11, b"")

        # Out-of-order delivery + duplicate p2
        for pkt in (syn, p2, p1, p2, p3, fin):
            reasm.feed_raw_packet(memoryview(pkt), len(pkt))

        self.assertEqual(len(captured), 1)
        self.assertEqual(captured[0].direction, "IN")
        self.assertEqual(captured[0].peer_ip, "192.168.0.125")
        self.assertEqual(captured[0].sender_nick, "5진료실")
        self.assertEqual(captured[0].body_text, "1234test테스트")
        self.assertEqual(len(reasm._flows), 0)

    def test_idle_flow_eviction(self):
        captured = []
        reasm = TCPStreamReassembler(
            local_ip="192.168.0.50",
            target_port=2040,
            on_message=captured.append,
            idle_timeout_sec=5.0,
        )
        p = build_ipv4_tcp_packet(
            "192.168.0.50", 51000, "192.168.0.125", 2040, 1000, 0x18, b"\r\n\r\nsendfile\r\n"
        )
        reasm.feed_raw_packet(memoryview(p), len(p), now=100.0)
        self.assertEqual(len(reasm._flows), 1)
        reasm.sweep_idle_flows(now=110.0)
        self.assertEqual(len(reasm._flows), 0)


if __name__ == "__main__":
    unittest.main()
