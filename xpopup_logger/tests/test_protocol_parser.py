import os
import struct
import unittest

from xpopup_logger.protocol_parser import (
    ParsedMessage,
    decode_rtf_to_text,
    parse_xpopup_blob,
    parse_xpopup_stream,
)

PROJECT_ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
S2_BLOB_PATH = os.path.join(PROJECT_ROOT, "rawcap_20260218_213734_983527_S2_blob.bin")


class TestProtocolParser(unittest.TestCase):
    def test_decode_rtf_cp949_korean_and_newlines(self):
        rtf = (
            b"{\\rtf1\\ansi\\ansicpg949\\deff0"
            b"{\\fonttbl{\\f0\\fnil\\fcharset129 \\'b1\\'bc\\'b8\\'b2\\'c3\\'bc;}}\r\n"
            b"\\viewkind4\\uc1\\pard\\lang1042\\f0\\fs18 "
            b"\\'be\\'c8\\'b3\\'e7\\'c7\\'cf\\'bc\\'bc\\'bf\\'e4\\par\r\n"
            b"Line 2 \\{braces\\} & \\\\slash\\par\r\n"
            b"\\pard\\par\r\n}"
        )
        text, images = decode_rtf_to_text(rtf)
        self.assertEqual(text, "안녕하세요\nLine 2 {braces} & \\slash")
        self.assertEqual(images, [])

    def test_decode_rtf_extracts_embedded_png_pict(self):
        png_bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR"
        png_hex = png_bytes.hex().encode("ascii")
        rtf = (
            b"{\\rtf1\\ansi\\ansicpg949\\deff0"
            b"{\\fonttbl{\\f0 Arial;}}"
            b"Hello {\\pict\\pngblip " + png_hex + b"} world\\par}"
        )
        text, images = decode_rtf_to_text(rtf)
        self.assertEqual(text, "Hello  world")
        self.assertEqual(len(images), 1)
        self.assertEqual(images[0][0], ".png")
        self.assertEqual(images[0][1], png_bytes)

    def test_parse_real_s2_blob(self):
        with open(S2_BLOB_PATH, "rb") as f:
            blob = f.read()
        parsed = parse_xpopup_blob(blob)
        self.assertIsNotNone(parsed)
        self.assertEqual(parsed["sender_nick"], "5진료실")
        self.assertEqual(parsed["sender_cn"], "DR5JOO")
        self.assertEqual(parsed["sender_ip"], "192.168.0.125")
        self.assertEqual(parsed["body_text"], "1234test테스트")
        self.assertEqual(parsed["images"], [])

    def test_parse_full_stream_outgoing_message(self):
        with open(S2_BLOB_PATH, "rb") as f:
            blob = f.read()
        meta_fields = [
            "MSG", "HIDE", "X123-0.91", "1000-1000", "TEXT", "",
            "18", "49", "44", "77", "",
            "192.168.0.50", "AI발신전용", "NOTISERVER", "00:00:00:00:00:00",
            "X819579738-0.91", "7532-1627", "", "203", "4", "2040", "0",
            "4E4F5449534552564552", "", "", "", "", "", ""
        ]
        meta_line = ("\x02".join(meta_fields)).encode("cp949") + b"\r\n"
        stream = (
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
        msgs = parse_xpopup_stream(
            stream,
            src_ip="192.168.0.50",
            dst_ip="192.168.0.125",
            local_ip="192.168.0.50",
        )
        self.assertEqual(len(msgs), 1)
        m = msgs[0]
        self.assertIsInstance(m, ParsedMessage)
        self.assertEqual(m.direction, "OUT")
        self.assertEqual(m.peer_ip, "192.168.0.125")
        self.assertEqual(m.sender_nick, "AI발신전용")
        self.assertEqual(m.sender_cn, "NOTISERVER")
        self.assertEqual(m.msg_type, "TEXT")
        self.assertEqual(m.body_text, "1234test테스트")

    def test_ignore_smp_status_stream(self):
        smp_payload = b"SMP\x02*7525\x02B425\x02\x00\x00\x00"
        stream = (
            b"\r\n\r\n"
            b"sendfile\r\n"
            + f"multfileinfo,1,{len(smp_payload)},1000000\r\n".encode()
            + b"NULL\r\n"
            + f"{len(smp_payload)},0,0,_nextid$$$,MEMORY,20060224,\r\n".encode()
            + b"XMSG\x027525\r\n"
            + f"{len(smp_payload)},{len(smp_payload)}\r\n".encode()
            + smp_payload
            + b"sendend\r\n"
        )
        msgs = parse_xpopup_stream(
            stream,
            src_ip="192.168.0.50",
            dst_ip="192.168.0.125",
            local_ip="192.168.0.50",
        )
        self.assertEqual(msgs, [])

    def test_parse_direct_file_transfer_stream(self):
        file_bytes = b"PDF-CONTENT-SAMPLE"
        stream = (
            b"\r\n\r\n"
            b"sendfile\r\n"
            + f"multfileinfo,1,{len(file_bytes)},1000000\r\n".encode()
            + b"NULL\r\n"
            + f"{len(file_bytes)},0,0,chart_result.pdf,FILE,20261229,\r\n".encode()
            + f"{len(file_bytes)},{len(file_bytes)}\r\n".encode()
            + file_bytes
            + b"sendend\r\n"
        )
        msgs = parse_xpopup_stream(
            stream,
            src_ip="192.168.0.125",
            dst_ip="192.168.0.50",
            local_ip="192.168.0.50",
        )
        self.assertEqual(len(msgs), 1)
        self.assertEqual(msgs[0].direction, "IN")
        self.assertEqual(msgs[0].peer_ip, "192.168.0.125")
        self.assertEqual(msgs[0].msg_type, "FILE")
        self.assertIn("chart_result.pdf", msgs[0].body_text)


if __name__ == "__main__":
    unittest.main()
