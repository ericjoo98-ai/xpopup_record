"""
X-PopUp 메시지 송신기 (bit-perfect, S2 성공 blob 기반 템플릿).

왜 기존 스크립트는 빈 메시지를 띄웠는가 (원인):
  - 실제 팝업 본문은 blob 안의 RTF 영역(offset 1854)에 있다.
  - v14~v16 시리즈는 SMP 패킷(151B)만 보내 RTF가 없어 빈 메시지가 떴다.
  - 구 xpopup_send.py는 blob은 보냈지만:
      (1) RTF 뒤 "\r\n\x00" 트레일러 중 "\r\n"을 누락해 RTF 파싱이 깨졌고
      (2) sender IP 자리(0x243)에 target IP를 썼으며
      (3) 닉네임에 강제 "5" 접두사를 붙였고 (5진료실의 5를 규칙으로 오해)
      (4) 핸드셰이크 순서가 S2 검증 순서와 달랐다.

S2 성공 캡처(rawcap_20260218_213734_983527_S2_blob.bin, 2059B) 기반 템플릿:
  blob = 헤더(42B) + bin_block(고정 1812B) + RTF(가변) + b"\r\n\x00"
  - bin_block[0x16] = RTF offset = 항상 1854 (42 + 1812)
  - bin_block[0x1e] = total size pointer = len(blob) + 2
  - bin_block[0x124] = sender CN      (length-prefixed, ASCII)
  - bin_block[0x149] = sender nick    (length-prefixed, CP949)
  - bin_block[0x557] = sender CN 반복 (length-prefixed, ASCII)
  - bin_block[0x279] = receiver token (length-prefixed, ASCII)
  - bin_block[0x420] = sender MAC     (length-prefixed, ASCII)
  - bin_block[0x243] = sender IP      (length-prefixed, ASCII)  [S2: 192.168.0.125]

핸드셰이크 (rawcap_20260218_213511.log S2 검증):
  recv "Hello XFileSender\r\n"
  send "\r\n" "\r\n" (빈 ID/PW)
  recv "idpwok\r\n"
  send "sendfile\r\n"  -> recv "sendok\r\n"
  send "multfileinfo,1,<SIZE>,1000000\r\n"
  send "NULL\r\n"
  send "<SIZE>,0,0,_nextid$$$,MEMORY,20060224,\r\n"
  send MSG meta (29개 \x02 필드 + \r\n)
  recv "sendstate,ok\r\n"  recv "filestart,0,0\r\n"
  send "<SIZE>,<SIZE>\r\n" + blob
  recv "recvok\r\n"
  send "sendend\r\n"
"""
import argparse
import os
import random
import socket
import struct
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
TEMPLATE_BLOB = os.path.join(HERE, "rawcap_20260218_213734_983527_S2_blob.bin")

HEADER = b"X-PopUp Data[203]\r\nhttp://www.xpopup.com\r\n"  # 42 bytes
BIN_BLOCK_FIXED = 1812                       # bin_block 고정 영역
RTF_OFFSET = len(HEADER) + BIN_BLOCK_FIXED   # = 1854, 항상 고정

# bin_block 내부 offset (bin_block 시작 기준)
OFF_RTF_PTR = 0x16           # u16: RTF 본문의 blob 내 offset (항상 1854)
OFF_TOTAL_PTR = 0x1e         # u16: total size pointer = len(blob) + 2
OFF_RTF_LEN = 0x26           # u16: RTF 본문 길이 + 트레일러 3바이트 (\r\n\x00)
                             #       ★ 누락하면 메시지 길이 변할 때 xpopup이
                             #         RTF를 못 찾고 offset 0부터 읽어 헤더 노출
OFF_SENDER_CN = 0x124
OFF_SENDER_NICK = 0x149
OFF_SENDER_CN2 = 0x557
OFF_RECV_TOKEN = 0x279
OFF_SENDER_MAC = 0x420
OFF_SENDER_IP = 0x243          # length byte가 이 자리, data는 +1부터

# 각 length-prefixed 슬롯의 안전한 최대 data 길이.
# S2에서 인접 유효 필드까지의 갭을 바탕으로 클리어가 다음 필드를
# 덮어쓰지 않도록 제한. (예: MAC 0x420 뒤 0x439에 OS string이 있으므로
# 24바이트까지만 클리어)
# receiver token(0x279)은 뒤에 receiver resolution(0x28E)/버전(0x299)
# 등 수신자 메타가 이어지므로 토큰 길이까지만 패치하고 클리어 금지.
SLOT_LIMIT = {
    OFF_SENDER_CN:   36,    # 0x124 -> 다음 0x149 (nick)
    OFF_SENDER_NICK: 247,   # 0x149 -> 다음 0x243 (IP)
    OFF_SENDER_IP:   53,    # 0x243 -> 다음 0x279 (token)
    OFF_RECV_TOKEN:  15,    # 0x279 -> 토큰 최대 15B까지만 (뒤 메타 보존) ★
    OFF_SENDER_MAC:  19,    # 0x420 -> 다음 필드 0x434 전까지 (MAC 17B + 여유 2)
    OFF_SENDER_CN2:  41,    # 0x557 -> 다음 0x581 (윈도우 제목)
}
DEFAULT_SLOT = 31           # 슬롯 지정 없을 때 기본값 (대부분 필드 길이 < 31)


def recv_line(sock, timeout=8):
    sock.settimeout(timeout)
    buf = b""
    try:
        while not buf.endswith(b"\r\n"):
            b = sock.recv(1)
            if not b:
                break
            buf += b
    except socket.timeout:
        pass
    return buf


def make_rtf(message_text):
    """메시지 -> X-PopUp 호환 RTF (CP949 이스케이프, S2 형식 정확 매칭)."""
    body = ""
    for ch in message_text:
        for b in ch.encode("cp949", errors="replace"):
            if 0x20 <= b < 0x7F and chr(b) not in "\\{}":
                body += chr(b)
            else:
                body += "\\'" + format(b, "02x")
    rtf = (
        "{\\rtf1\\ansi\\ansicpg949\\deff0\\deflang1033\\deflangfe1042"
        "{\\fonttbl{\\f0\\fnil\\fcharset129 \\'b1\\'bc\\'b8\\'b2\\'c3\\'bc;}}\r\n"
        "\\viewkind4\\uc1\\pard\\lang1042\\f0\\fs18 "
        f"{body} \\par\r\n"
        "\\pard\\par\r\n"
        "}"
    )
    return rtf.encode("ascii")


def patch_lp(bin_block, off, data_bytes):
    """length-prefixed 필드 패치: [len][data...][0x00 패딩으로 잔재 제거].

    클리어 범위는 SLOT_LIMIT[off]로 제한해 다음 유효 필드를 덮어쓰지 않음.
    (예: MAC 필드 뒤의 OS string "Unknown 6.2B[9200]" 보호)
    """
    clear_max = SLOT_LIMIT.get(off, DEFAULT_SLOT)
    n = min(len(data_bytes), clear_max)
    bin_block[off] = n
    bin_block[off + 1:off + 1 + n] = data_bytes[:n]
    # 원래 데이터가 더 길었을 경우를 대비해 새 길이까지만 0 클리어
    for i in range(n, clear_max):
        if off + 1 + i < len(bin_block):
            bin_block[off + 1 + i] = 0
    return n


def build_blob(message, sender_nick, sender_cn, sender_ip, sender_mac,
               recv_token):
    """S2 템플릿을 로드해 최소 패치로 새 blob 생성 (bin_block 고정 1812B 유지)."""
    with open(TEMPLATE_BLOB, "rb") as f:
        tpl = bytearray(f.read())

    bin_block = bytearray(tpl[len(HEADER):len(HEADER) + BIN_BLOCK_FIXED])
    assert len(bin_block) == BIN_BLOCK_FIXED, \
        f"bin_block 크기 오류: {len(bin_block)} (템플릿이 손상됨)"

    # --- sender 필드 패치 ---
    cn_b = sender_cn.encode("ascii", errors="replace")
    nick_b = sender_nick.encode("cp949", errors="replace")
    ip_b = sender_ip.encode("ascii", errors="replace")
    mac_b = sender_mac.encode("ascii", errors="replace")
    tok_b = recv_token.encode("ascii", errors="replace")

    patch_lp(bin_block, OFF_SENDER_CN, cn_b)
    patch_lp(bin_block, OFF_SENDER_NICK, nick_b)
    patch_lp(bin_block, OFF_SENDER_CN2, cn_b)
    patch_lp(bin_block, OFF_RECV_TOKEN, tok_b)
    patch_lp(bin_block, OFF_SENDER_MAC, mac_b)
    patch_lp(bin_block, OFF_SENDER_IP, ip_b)

    # --- RTF 생성 + 포인터 갱신 ---
    rtf = make_rtf(message)
    struct.pack_into("<H", bin_block, OFF_RTF_PTR, RTF_OFFSET)
    # RTF 본문 길이 + 트레일러 3바이트(\r\n\x00) — S2에서 0x26=205(=202+3)로 검증.
    # 이 값을 안 고치면 메시지 길이가 달라질 때 xpopup이 RTF 영역을 못 찾고
    # blob offset 0부터 읽어 헤더/이진 잔재가 팝업 본문에 노출된다.
    rtf_with_trailer = rtf + b"\r\n\x00"
    struct.pack_into("<H", bin_block, OFF_RTF_LEN, len(rtf_with_trailer))

    # --- blob 조립 (RTF 뒤 "\r\n\x00" 트레일러 — S2 정확 매칭) ---
    blob = HEADER + bytes(bin_block) + rtf_with_trailer
    new_size = len(blob)
    struct.pack_into("<H", bin_block, OFF_TOTAL_PTR, new_size + 2)
    # total ptr 갱신 반영
    blob = HEADER + bytes(bin_block) + rtf_with_trailer
    assert len(blob) == new_size
    return blob


def make_meta_line(sender_ip, sender_nick, sender_cn, sender_mac,
                   recv_token, recv_resolution):
    """29필드 MSG meta 라인 (S2 구조 정확 매칭).

    메타 [12]=sender nick (CP949로 인코딩), [22]=CN ASCII hex,
    [23]=nick UTF-8 hex (CP949 아님 — S2에서 5진료실이 UTF-8 hex로 있었음).
    """
    s_token = f"X{random.randint(100000000, 9999999999)}-0.91"
    s_res = f"{random.randint(1000, 9999)}-{random.randint(1000, 9999)}"

    cn_hex = sender_cn.encode("ascii", errors="replace").hex().upper()
    nick_utf8_hex = sender_nick.encode("utf-8", errors="replace").hex().upper()

    fields = [
        "MSG",                          # [00] type
        "HIDE",                         # [01] display mode
        s_token,                        # [02] sender token
        s_res,                          # [03] sender resolution
        "TEXT",                         # [04] content type
        "",                             # [05]
        "18", "49", "44", "77",         # [06-09] popup x/y/w/h
        "",                             # [10]
        sender_ip,                      # [11] sender IP
        sender_nick,                    # [12] sender nick (CP949 인코딩)
        sender_cn,                      # [13] sender computer name
        sender_mac,                     # [14] sender MAC
        recv_token,                     # [15] receiver token
        recv_resolution,                # [16] receiver resolution
        "",                             # [17]
        "203",                          # [18] port group
        "4",                            # [19]
        "2040",                         # [20] port
        "0",                            # [21]
        cn_hex,                         # [22] CN ASCII hex
        nick_utf8_hex,                  # [23] nick UTF-8 hex
        "", "", "", "", "",            # [24-28]
    ]
    return ("\x02".join(fields)).encode("cp949") + b"\r\n"


def get_local_ip(target_ip):
    if target_ip in ("127.0.0.1", "localhost"):
        return "127.0.0.1"
    try:
        s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        s.connect(("192.168.0.1", 80))
        ip = s.getsockname()[0]
        s.close()
        return ip
    except Exception:
        return "127.0.0.1"


def send_message(target_ip, message, sender_nick="AI발신전용(답장인식불가)",
                 sender_cn="AI-SENDER", sender_ip=None, sender_mac=None,
                 recv_token="X819579738-0.91", recv_resolution="7532-1627",
                 port=2040, verbose=True):
    if sender_ip is None:
        sender_ip = get_local_ip(target_ip)
    if sender_mac is None:
        sender_mac = "00:00:00:00:00:00"

    blob = build_blob(message, sender_nick, sender_cn, sender_ip, sender_mac,
                      recv_token)
    blob_size = len(blob)
    meta = make_meta_line(sender_ip, sender_nick, sender_cn, sender_mac,
                          recv_token, recv_resolution)

    if verbose:
        print(f"[*] 대상: {target_ip}:{port}")
        print(f"[*] 발신: {sender_nick} / {sender_cn} / {sender_ip}")
        print(f"[*] 메시지: {message!r}")
        print(f"[*] blob 크기: {blob_size}B (RTF {blob_size - RTF_OFFSET - 3}B)")

    sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    sock.settimeout(20)
    try:
        sock.connect((target_ip, port))

        # 1. 배너
        banner = recv_line(sock)
        if verbose:
            print(f"[<] {banner.strip().decode('ascii', errors='replace')}")
        if b"Hello" not in banner:
            print("[X] 배너 오류: X-PopUp 서버가 아닙니다.")
            return False

        # 2. 빈 ID/PW
        sock.sendall(b"\r\n")
        sock.sendall(b"\r\n")
        resp = recv_line(sock)
        if verbose:
            print(f"[<] {resp.strip().decode('ascii', errors='replace')}")
        if b"idpwok" not in resp:
            print("[X] 인증 실패")
            return False

        # 3. sendfile
        sock.sendall(b"sendfile\r\n")
        resp = recv_line(sock)
        if verbose:
            print(f"[<] {resp.strip().decode('ascii', errors='replace')}")
        if b"sendok" not in resp:
            print("[X] sendfile 거부")
            return False

        # 4. file info + size_meta + MSG meta (S2 순서: 응답은 meta 이후에 옴)
        sock.sendall(f"multfileinfo,1,{blob_size},1000000\r\n".encode())
        sock.sendall(b"NULL\r\n")
        sock.sendall(f"{blob_size},0,0,_nextid$$$,MEMORY,20060224,\r\n".encode())
        sock.sendall(meta)

        # 5. 서버 준비 응답: sendstate,ok + filestart,0,0
        resp1 = recv_line(sock)
        resp2 = recv_line(sock)
        if verbose:
            print(f"[<] {resp1.strip().decode('ascii', errors='replace')}")
            print(f"[<] {resp2.strip().decode('ascii', errors='replace')}")
        if b"filestart" not in resp1 and b"filestart" not in resp2:
            print("[X] filestart 응답 없음 — 서버가 메타를 거부했을 수 있음")
            return False

        # 6. blob 전송
        sock.sendall(f"{blob_size},{blob_size}\r\n".encode())
        sock.sendall(blob)
        if verbose:
            print(f"[>] blob {blob_size}B 전송 완료")

        # 7. blob 후 응답 수집 (xpopup은 SMP ACK를 보낸 뒤 recvok 응답)
        #    첫 응답: "SMP\x02*MSG\x02..." (수신 ACK — 메시지 처리됨을 의미)
        #    또는:   "recvok\r\n"
        responses = []
        smp_ack = False
        recv_ok = False
        # 최대 3라인까지 drain
        for _ in range(3):
            line = recv_line(sock, timeout=15)
            if not line:
                break
            responses.append(line)
            if line.startswith(b"SMP"):
                smp_ack = True
            if b"recvok" in line:
                recv_ok = True
            if verbose:
                print(f"[<] {line.strip().decode('ascii', errors='replace')}")

        # 8. 종료
        try:
            sock.sendall(b"sendend\r\n")
            tail = recv_line(sock, timeout=3)
            if tail:
                responses.append(tail)
                if b"recvok" in tail:
                    recv_ok = True
                if verbose:
                    print(f"[<] {tail.strip().decode('ascii', errors='replace')}")
        except Exception:
            pass

        # SMP ACK가 오면 메시지가 정상 수신·처리된 것 (핵심 성공 신호)
        # recvok은 파일 전송 완료 확인 (부가 신호)
        ok = smp_ack or recv_ok
        if verbose:
            tag = "성공" if ok else "실패"
            detail = []
            if smp_ack: detail.append("SMP-ACK(메시지수신)")
            if recv_ok: detail.append("recvok(전송완료)")
            print(f"[{tag}] {'/'.join(detail) if detail else '응답없음'}")
        return ok

    except Exception as e:
        print(f"[X] 오류: {e}")
        return False
    finally:
        sock.close()


def main():
    p = argparse.ArgumentParser(
        description="X-PopUp 메시지 송신 (bit-perfect blob 기반)")
    p.add_argument("target", nargs="?", default="127.0.0.1",
                   help="대상 IP/호스트 (기본: 127.0.0.1)")
    # -m 와 --message-file 중 하나만 필수. AHK/배치에서 줄바꿈·따옴표·한글이
    # 포함된 본문을 안전하게 넘기기 위해 파일 경로로 받는 옵션을 둔다.
    grp = p.add_mutually_exclusive_group(required=True)
    grp.add_argument("-m", "--message", help="전송할 메시지 (본문에 줄바꿈/따옴표가 \
                     있으면 --message-file 권장)")
    grp.add_argument("--message-file",
                     help="메시지 본문이 담긴 파일 경로 (UTF-8). 줄바꿈·특수문자 \
                     안전 전달용. AHK 연동 시 이 옵션 사용 권장.")
    p.add_argument("--nick", default="AI발신전용(답장인식불가)",
                   help="발신자 닉네임 (CP949)")
    p.add_argument("--cn", default="AI-SENDER", help="발신자 컴퓨터명")
    p.add_argument("--sip", default=None, help="발신 IP (기본: 자동)")
    p.add_argument("--mac", default=None, help="발신 MAC (기본: 00:..:00)")
    p.add_argument("--port", type=int, default=2040)
    args = p.parse_args()

    if args.message_file:
        # UTF-8(BOM 허용)로 읽어 개행을 그대로 보존.
        with open(args.message_file, "r", encoding="utf-8-sig") as f:
            message = f.read()
        # 파일 끝에 AHK가 붙인 여분의 빈 줄/공백이 있으면 정리.
        message = message.rstrip("\n")
    else:
        message = args.message

    ok = send_message(args.target, message, sender_nick=args.nick,
                      sender_cn=args.cn, sender_ip=args.sip,
                      sender_mac=args.mac, port=args.port)
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
