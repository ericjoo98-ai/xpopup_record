"""X-PopUp TCP 2040 protocol and CP949 RTF parser (standard library only)."""
from __future__ import annotations

import hashlib
import re
import struct
from dataclasses import dataclass, field
from typing import Dict, List, Optional, Tuple

XPOPUP_HEADER_PREFIX = b"X-PopUp Data["
BIN_BLOCK_FIXED = 1812

OFF_RTF_PTR = 0x16
OFF_TOTAL_PTR = 0x1E
OFF_RTF_LEN = 0x26
OFF_SENDER_CN = 0x124
OFF_SENDER_NICK = 0x149
OFF_SENDER_IP = 0x243
OFF_SENDER_MAC = 0x420

_SKIP_DESTINATIONS = frozenset({
    "fonttbl",
    "colortbl",
    "stylesheet",
    "info",
    "listtable",
    "listoverridetable",
    "revtbl",
    "header",
    "footer",
    "headerl",
    "headerr",
    "headerf",
    "footerl",
    "footerr",
    "footerf",
    "fldinst",
    "objclass",
    "objdata",
    "themedata",
    "colorschememapping",
    "datastore",
    "latentstyles",
    "mmathPr",
})

_FILE_META_RE = re.compile(
    rb"^(\d+),(\d+),(\d+),([^,\r\n]*),([^,\r\n]*),([^,\r\n]*),?$"
)
_CHUNK_HDR_RE = re.compile(rb"^(\d+),(\d+)$")


@dataclass
class ParsedMessage:
    direction: str  # "IN" or "OUT"
    local_ip: str
    peer_ip: str
    sender_nick: str
    sender_cn: str
    sender_ip: str
    msg_type: str  # "TEXT", "IMAGE", "FILE"
    body_text: str
    images: List[Tuple[str, bytes]] = field(default_factory=list)
    raw_size: int = 0
    dedup_key: str = ""


def _read_lp(bin_block: bytes, offset: int, encoding: str = "ascii") -> str:
    if offset < 0 or offset >= len(bin_block):
        return ""
    length = bin_block[offset]
    end = min(offset + 1 + length, len(bin_block))
    raw = bin_block[offset + 1 : end]
    raw = raw.split(b"\x00", 1)[0]
    return raw.decode(encoding, errors="replace").strip()


def _wrap_dib_as_bmp(dib_bytes: bytes) -> bytes:
    """Wrap raw DIB (BITMAPINFOHEADER + pixels) with a 14-byte BMP header."""
    if len(dib_bytes) < 40 or dib_bytes[:2] == b"BM":
        return dib_bytes
    header_size = struct.unpack_from("<I", dib_bytes, 0)[0]
    bpp = struct.unpack_from("<H", dib_bytes, 14)[0]
    clr_used = struct.unpack_from("<I", dib_bytes, 32)[0]
    if clr_used == 0 and bpp <= 8:
        clr_used = 1 << bpp
    pixel_offset = 14 + header_size + clr_used * 4
    file_size = 14 + len(dib_bytes)
    bmp_header = struct.pack("<2sIHHI", b"BM", file_size, 0, 0, pixel_offset)
    return bmp_header + dib_bytes


def decode_rtf_to_text(rtf_bytes: bytes) -> Tuple[str, List[Tuple[str, bytes]]]:
    """Decode CP949 RTF payload into clean UTF-8 text and extracted pict images."""
    if not rtf_bytes:
        return "", []

    # Trim trailing NULs
    data = rtf_bytes.rstrip(b"\x00")
    n = len(data)
    i = 0

    out_parts: List[str] = []
    byte_buf = bytearray()
    images: List[Tuple[str, bytes]] = []

    # Each stack frame: [uc_count, skip_mode, in_pict, pict_ext, pict_hex_chunks, has_ole]
    stack: List[List] = []
    uc = 1
    skip = False
    in_pict = False
    pict_ext = ".bin"
    pict_hex: List[bytes] = []
    ignorable_next = False
    skip_chars = 0
    saw_ole_object = False

    def flush_bytes() -> None:
        if byte_buf:
            out_parts.append(byte_buf.decode("cp949", errors="replace"))
            byte_buf.clear()

    while i < n:
        ch = data[i]

        if ch == 0x7B:  # '{'
            flush_bytes()
            stack.append([uc, skip, in_pict, pict_ext, pict_hex])
            if in_pict:
                pict_hex = []
            ignorable_next = False
            i += 1
            continue

        if ch == 0x7D:  # '}'
            flush_bytes()
            if in_pict and pict_hex:
                hex_joined = b"".join(pict_hex)
                hex_clean = re.sub(rb"[^0-9A-Fa-f]", b"", hex_joined)
                if len(hex_clean) >= 8:
                    if len(hex_clean) % 2 == 1:
                        hex_clean = hex_clean[:-1]
                    try:
                        img_bytes = bytes.fromhex(hex_clean.decode("ascii"))
                        if pict_ext == ".bmp":
                            img_bytes = _wrap_dib_as_bmp(img_bytes)
                        images.append((pict_ext, img_bytes))
                    except ValueError:
                        pass
            if stack:
                uc, skip, in_pict, pict_ext, pict_hex = stack.pop()
            else:
                skip = False
                in_pict = False
                pict_ext = ".bin"
                pict_hex = []
            ignorable_next = False
            i += 1
            continue

        if ch in (0x0D, 0x0A):  # CR / LF ignored in RTF source
            i += 1
            continue

        if ch == 0x5C:  # '\\'
            i += 1
            if i >= n:
                break
            nxt = data[i]

            # Ignorable destination marker \*
            if nxt == 0x2A:  # '*'
                ignorable_next = True
                i += 1
                continue

            # Hex escape \'xx
            if nxt == 0x27 and i + 2 < n:  # '\''
                hex_pair = data[i + 1 : i + 3]
                i += 3
                if skip_chars > 0:
                    skip_chars -= 1
                elif not skip and not in_pict:
                    try:
                        byte_buf.append(int(hex_pair, 16))
                    except ValueError:
                        pass
                ignorable_next = False
                continue

            # Escaped literal characters \\, \{, \}
            if nxt in (0x5C, 0x7B, 0x7D):
                i += 1
                if skip_chars > 0:
                    skip_chars -= 1
                elif not skip and not in_pict:
                    byte_buf.append(nxt)
                ignorable_next = False
                continue

            if nxt == 0x7E:  # \~ non-breaking space
                i += 1
                if not skip and not in_pict:
                    byte_buf.append(0x20)
                ignorable_next = False
                continue

            if nxt == 0x5F:  # \_ non-breaking hyphen
                i += 1
                if not skip and not in_pict:
                    byte_buf.append(0x2D)
                ignorable_next = False
                continue

            if nxt in (0x0D, 0x0A):  # escaped newline -> \par
                i += 1
                if not skip and not in_pict:
                    flush_bytes()
                    out_parts.append("\n")
                ignorable_next = False
                continue

            # Control word: [a-zA-Z]+ optionally followed by -?[0-9]+ and optional single space
            if (65 <= nxt <= 90) or (97 <= nxt <= 122):
                start = i
                while i < n and ((65 <= data[i] <= 90) or (97 <= data[i] <= 122)):
                    i += 1
                word = data[start:i].decode("ascii", errors="ignore")

                num_str = ""
                if i < n and (data[i] == 0x2D or (48 <= data[i] <= 57)):
                    num_start = i
                    if data[i] == 0x2D:
                        i += 1
                    while i < n and (48 <= data[i] <= 57):
                        i += 1
                    num_str = data[num_start:i].decode("ascii", errors="ignore")

                # Single space delimiter is consumed as part of control word
                if i < n and data[i] == 0x20:
                    i += 1

                if word == "pict":
                    in_pict = True
                    skip = False
                    pict_ext = ".bin"
                    pict_hex = []
                    ignorable_next = False
                    continue

                if word == "object":
                    saw_ole_object = True

                if in_pict:
                    if word == "pngblip":
                        pict_ext = ".png"
                    elif word == "jpegblip":
                        pict_ext = ".jpg"
                    elif word in ("dibitmap", "wbitmap"):
                        pict_ext = ".bmp"
                    elif word == "emfblip":
                        pict_ext = ".emf"
                    elif word == "wmetafile":
                        pict_ext = ".wmf"
                    ignorable_next = False
                    continue

                if ignorable_next or word in _SKIP_DESTINATIONS:
                    skip = True
                    ignorable_next = False
                    continue

                ignorable_next = False

                if skip:
                    continue

                if word in ("par", "line"):
                    flush_bytes()
                    out_parts.append("\n")
                elif word == "tab":
                    flush_bytes()
                    out_parts.append("\t")
                elif word == "uc" and num_str:
                    try:
                        uc = max(0, int(num_str))
                    except ValueError:
                        pass
                elif word == "u" and num_str:
                    try:
                        code = int(num_str)
                        if code < 0:
                            code += 65536
                        flush_bytes()
                        out_parts.append(chr(code))
                        skip_chars = uc
                    except (ValueError, OverflowError):
                        pass
                continue

            # Unknown control symbol: skip 1 byte
            i += 1
            ignorable_next = False
            continue

        # Normal character data
        if in_pict:
            # Consume up to next '{', '}', or '\\' quickly
            start = i
            while i < n and data[i] not in (0x7B, 0x7D, 0x5C):
                i += 1
            pict_hex.append(data[start:i])
            continue

        if skip:
            i += 1
            continue

        if skip_chars > 0:
            skip_chars -= 1
            i += 1
            continue

        byte_buf.append(ch)
        i += 1

    flush_bytes()
    text = "".join(out_parts)
    # Trim trailing whitespace/newlines added by X-PopUp's standard "\pard\par\r\n}"
    lines = text.splitlines()
    while lines and not lines[-1].strip():
        lines.pop()
    cleaned = "\n".join(line.rstrip() for line in lines)
    if not cleaned and saw_ole_object and not images:
        cleaned = "[첨부 개체/이미지]"
    return cleaned, images


def parse_xpopup_blob(blob: bytes) -> Optional[Dict]:
    """Parse an X-PopUp Data[203] binary blob into metadata, text, and images."""
    if not blob or not blob.startswith(XPOPUP_HEADER_PREFIX):
        return None

    # Header is 2 lines: "X-PopUp Data[203]\r\nhttp://www.xpopup.com\r\n"
    first_crlf = blob.find(b"\r\n")
    if first_crlf == -1:
        return None
    second_crlf = blob.find(b"\r\n", first_crlf + 2)
    if second_crlf == -1:
        return None
    hdr_end = second_crlf + 2

    if len(blob) < hdr_end + BIN_BLOCK_FIXED:
        # Fallback: try direct RTF scan if shorter custom blob
        rtf_idx = blob.find(b"{\\rtf")
        if rtf_idx == -1:
            return None
        text, images = decode_rtf_to_text(blob[rtf_idx:])
        return {
            "sender_cn": "",
            "sender_nick": "",
            "sender_ip": "",
            "sender_mac": "",
            "body_text": text,
            "images": images,
        }

    bin_block = blob[hdr_end : hdr_end + BIN_BLOCK_FIXED]
    rtf_ptr = struct.unpack_from("<H", bin_block, OFF_RTF_PTR)[0]
    rtf_len = struct.unpack_from("<H", bin_block, OFF_RTF_LEN)[0]

    sender_cn = _read_lp(bin_block, OFF_SENDER_CN, "ascii")
    sender_nick = _read_lp(bin_block, OFF_SENDER_NICK, "cp949")
    sender_ip = _read_lp(bin_block, OFF_SENDER_IP, "ascii")
    sender_mac = _read_lp(bin_block, OFF_SENDER_MAC, "ascii")

    # Locate RTF bytes safely
    rtf_bytes = b""
    if hdr_end <= rtf_ptr < len(blob) and blob[rtf_ptr : rtf_ptr + 5] == b"{\\rtf":
        if rtf_len > 0 and rtf_ptr + rtf_len <= len(blob):
            rtf_bytes = blob[rtf_ptr : rtf_ptr + rtf_len]
        else:
            rtf_bytes = blob[rtf_ptr:]
    else:
        rtf_idx = blob.find(b"{\\rtf", hdr_end)
        if rtf_idx != -1:
            rtf_bytes = blob[rtf_idx:]

    text, images = decode_rtf_to_text(rtf_bytes)
    return {
        "sender_cn": sender_cn,
        "sender_nick": sender_nick,
        "sender_ip": sender_ip,
        "sender_mac": sender_mac,
        "body_text": text,
        "images": images,
    }


def _parse_msg_meta(line: bytes) -> Dict[str, str]:
    """Parse 29-field MSG\\x02... line."""
    parts = line.split(b"\x02")
    info: Dict[str, str] = {}
    if len(parts) > 11:
        info["sender_ip"] = parts[11].decode("ascii", errors="replace").strip()
    if len(parts) > 12:
        info["sender_nick"] = parts[12].decode("cp949", errors="replace").strip()
    if len(parts) > 13:
        info["sender_cn"] = parts[13].decode("ascii", errors="replace").strip()
    if len(parts) > 14:
        info["sender_mac"] = parts[14].decode("ascii", errors="replace").strip()
    # Field [23] sometimes carries UTF-8 hex of sender nick
    if len(parts) > 23 and parts[23] and not info.get("sender_nick"):
        try:
            info["sender_nick"] = bytes.fromhex(parts[23].decode("ascii")).decode(
                "utf-8", errors="replace"
            )
        except Exception:
            pass
    return info


def stream_is_complete(stream_bytes: bytes) -> bool:
    """Quick check whether a client->server TCP 2040 stream has finished a payload."""
    if not stream_bytes:
        return False
    if b"sendend\r\n" in stream_bytes:
        return True
    # Also check if we have a file meta header and enough bytes after chunk header
    pos = stream_bytes.find(b"sendfile\r\n")
    if pos == -1:
        return False
    expected_size = 0
    cursor = pos
    while True:
        nl = stream_bytes.find(b"\r\n", cursor)
        if nl == -1:
            return False
        line = stream_bytes[cursor:nl]
        cursor = nl + 2
        m_file = _FILE_META_RE.match(line)
        if m_file:
            expected_size = int(m_file.group(1))
            continue
        if expected_size > 0:
            m_chunk = _CHUNK_HDR_RE.match(line)
            if m_chunk:
                chunk_len = int(m_chunk.group(1))
                total_len = int(m_chunk.group(2))
                need = max(expected_size, total_len)
                # Fast path for single-chunk transfer
                if chunk_len >= expected_size and len(stream_bytes) >= cursor + expected_size:
                    return True
                # Multi-chunk check
                got = 0
                c = cursor - (len(line) + 2)
                while got < need:
                    nl2 = stream_bytes.find(b"\r\n", c)
                    if nl2 == -1:
                        return False
                    mc = _CHUNK_HDR_RE.match(stream_bytes[c:nl2])
                    if not mc:
                        return False
                    clen = int(mc.group(1))
                    c = nl2 + 2
                    if len(stream_bytes) < c + clen:
                        return False
                    got += clen
                    c += clen
                return got >= expected_size
    return False


def parse_xpopup_stream(
    stream_bytes: bytes,
    src_ip: str,
    dst_ip: str,
    local_ip: str,
) -> List[ParsedMessage]:
    """Parse one TCP 2040 client->server stream into zero or more ParsedMessages."""
    if not stream_bytes:
        return []

    if src_ip == local_ip:
        direction = "OUT"
        peer_ip = dst_ip
    elif dst_ip == local_ip:
        direction = "IN"
        peer_ip = src_ip
    else:
        return []

    messages: List[ParsedMessage] = []
    n = len(stream_bytes)
    cursor = 0

    expected_size: Optional[int] = None
    filename = ""
    transfer_mode = ""
    msg_meta: Dict[str, str] = {}
    is_xmsg_control = False

    while cursor < n:
        nl = stream_bytes.find(b"\r\n", cursor)
        if nl == -1:
            break
        line = stream_bytes[cursor:nl]
        cursor = nl + 2

        if not line:
            continue

        if line == b"sendfile":
            expected_size = None
            filename = ""
            transfer_mode = ""
            msg_meta = {}
            is_xmsg_control = False
            continue

        if line == b"sendend":
            expected_size = None
            filename = ""
            transfer_mode = ""
            msg_meta = {}
            is_xmsg_control = False
            continue

        if line.startswith(b"MSG\x02"):
            msg_meta = _parse_msg_meta(line)
            is_xmsg_control = False
            continue

        if line.startswith(b"XMSG\x02"):
            is_xmsg_control = True
            continue

        m_file = _FILE_META_RE.match(line)
        if m_file:
            expected_size = int(m_file.group(1))
            filename = m_file.group(4).decode("cp949", errors="replace").strip()
            transfer_mode = m_file.group(5).decode("ascii", errors="replace").strip()
            continue

        if expected_size is not None:
            m_chunk = _CHUNK_HDR_RE.match(line)
            if m_chunk:
                chunk_len = int(m_chunk.group(1))
                payload_parts = bytearray()
                # Read first chunk
                if cursor + chunk_len <= n:
                    payload_parts.extend(stream_bytes[cursor : cursor + chunk_len])
                    cursor += chunk_len
                else:
                    # Incomplete transfer — still try to parse what we have if it's a blob
                    payload_parts.extend(stream_bytes[cursor:])
                    cursor = n

                # Read subsequent chunks if multi-chunk transfer
                while len(payload_parts) < expected_size and cursor < n:
                    nl2 = stream_bytes.find(b"\r\n", cursor)
                    if nl2 == -1:
                        break
                    mc2 = _CHUNK_HDR_RE.match(stream_bytes[cursor:nl2])
                    if not mc2:
                        break
                    clen = int(mc2.group(1))
                    cursor = nl2 + 2
                    take = min(clen, n - cursor)
                    payload_parts.extend(stream_bytes[cursor : cursor + take])
                    cursor += take

                payload = bytes(payload_parts)

                # Ignore SMP status/heartbeat packets
                if is_xmsg_control or payload.startswith(b"SMP\x02"):
                    expected_size = None
                    continue

                dedup_hash = hashlib.sha1(
                    f"{direction}|{src_ip}|{dst_ip}|".encode() + payload
                ).hexdigest()[:16]

                if payload.startswith(XPOPUP_HEADER_PREFIX):
                    blob_info = parse_xpopup_blob(payload)
                    if blob_info is not None:
                        sender_nick = (
                            msg_meta.get("sender_nick")
                            or blob_info.get("sender_nick")
                            or ""
                        )
                        sender_cn = (
                            msg_meta.get("sender_cn")
                            or blob_info.get("sender_cn")
                            or ""
                        )
                        sender_ip = (
                            msg_meta.get("sender_ip")
                            or blob_info.get("sender_ip")
                            or src_ip
                        )
                        images = blob_info.get("images", [])
                        body_text = blob_info.get("body_text", "")
                        if images and not body_text:
                            msg_type = "IMAGE"
                            body_text = f"[이미지 {len(images)}장]"
                        elif images:
                            msg_type = "IMAGE"
                        else:
                            msg_type = "TEXT"

                        messages.append(
                            ParsedMessage(
                                direction=direction,
                                local_ip=local_ip,
                                peer_ip=peer_ip,
                                sender_nick=sender_nick,
                                sender_cn=sender_cn,
                                sender_ip=sender_ip,
                                msg_type=msg_type,
                                body_text=body_text,
                                images=images,
                                raw_size=len(payload),
                                dedup_key=dedup_hash,
                            )
                        )
                elif filename and filename != "_nextid$$$":
                    # Direct file transfer
                    size_kb = len(payload) / 1024.0
                    body = f"[파일 전송] {filename} ({size_kb:.1f} KB)"
                    messages.append(
                        ParsedMessage(
                            direction=direction,
                            local_ip=local_ip,
                            peer_ip=peer_ip,
                            sender_nick=msg_meta.get("sender_nick", ""),
                            sender_cn=msg_meta.get("sender_cn", ""),
                            sender_ip=msg_meta.get("sender_ip", src_ip),
                            msg_type="FILE",
                            body_text=body,
                            images=[],
                            raw_size=len(payload),
                            dedup_key=dedup_hash,
                        )
                    )

                expected_size = None
                continue

    return messages
