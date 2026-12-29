# X-PopUp 프로토콜 도구 모음 (수발신 자동기록기 & CLI 송신기)

*Created by Dr.Joo*

## 바로 다운로드 (단일 포터블 EXE)

별도 설치(Python / Npcap 등) 없이 **EXE 파일 1개만 내려받아 더블클릭**하면 바로 실행됩니다.

| 버전 | 지원 OS / 권한 | 용량 | 다운로드 |
|---|---|---|---|
| **무권한 범용 버전 (추천 ⭐)** | **Windows 7 / 8 / 10 / 11 (32/64-bit) · 관리자 권한/UAC 불필요** | **518 KB** | **[XPopupLogger_NoUAC.exe 바로 다운로드](https://github.com/ericjoo98-ai/xpopup_record/raw/main/releases/XPopupLogger_NoUAC.exe)** |
| 패킷 감시 버전 (Win10/11) | Windows 10 / 11 (64-bit, 관리자 권한 필요 · 이미지 첨부 추출 지원) | 628 KB | **[XPopupLogger_Rust.exe 바로 다운로드](https://github.com/ericjoo98-ai/xpopup_record/raw/main/releases/XPopupLogger_Rust.exe)** |
| 패킷 감시 버전 (Win7 공용) | Windows 7 / 8 / 10 / 11 (32/64-bit, 관리자 권한 필요 · 이미지 추출 지원) | 567 KB | **[XPopupLogger_Win7.exe 바로 다운로드](https://github.com/ericjoo98-ai/xpopup_record/raw/main/releases/XPopupLogger_Win7.exe)** |

### 사용 방법 (`XPopupLogger_NoUAC.exe` 기준 — 가장 간편)
1. **[XPopupLogger_NoUAC.exe](https://github.com/ericjoo98-ai/xpopup_record/raw/main/releases/XPopupLogger_NoUAC.exe)** 를 다운로드해 원하는 폴더(바탕화면, `C:\XPopupLogger\` 등)에 둡니다.
2. 더블클릭하면 **관리자 권한(UAC) 없이 바로 실행**됩니다.
3. 우측 하단 **작업 트레이(빨간 말풍선 아이콘)**에 상주하며 F9 단축키 없이도 기존 X-PopUp의 모든 수발신 텍스트를 자동 기록합니다.
   - **최초 1회 실행 시** 일반 사용자 자동 시작(`HKCU\...\Run`)이 자동 등록됩니다 (트레이 우클릭 메뉴에서 해제 가능).
   - **구버전 자동 교체**: 기존 `XPopupLogger_Rust.exe` / `XPopupLogger_Win7.exe`가 실행 중이거나 작업 스케줄러(`XPopupLogger_AutoStart`)에 등록돼 있으면 자동으로 종료·제거 후 새 버전으로 교체합니다.
   - **트레이 좌클릭**: 수발신 내역 조회·검색창 열기 / **창 닫기(`X`)**: 트레이로 숨김 (기록 계속 유지) / **트레이 우클릭 → 완전 종료**: 종료

---

## 구성 요소

Windows LAN 메신저 **X-PopUp**(v8.10, TCP 2040)을 위한 2가지 도구를 포함합니다.

1. **X-PopUp 수발신 자동기록기 & 조회창** (기존 X-PopUp을 그대로 쓰면서 수발신 자동 저장)
   - `xpopup_logger_nouac/` — **Rust 무권한 32비트 범용 (추천)** (Windows 7~11, UAC·관리자 권한·로우소켓 없음, ~518 KB 단일 EXE)
   - `xpopup_logger_rs/` — **Rust 패킷 감시 64비트** (Windows 10/11, `winsqlite3.dll`, ~628 KB 단일 EXE, 이미지 첨부 추출)
   - `xpopup_logger_win7/` — **Rust 패킷 감시 32비트** (Windows 7~11, 외부 DLL 없음, ~567 KB 단일 EXE)
   - `xpopup_logger/` — **Python 3 표준 라이브러리** 버전 (Tkinter GUI + SQLite WAL)
2. **X-PopUp CLI 메시지 송신기** (`xpopup_send.py`) — GUI 자동화 없이 TCP 2040으로 직접 팝업 발송

### 빠른 빌드 방법

- **Rust 무권한 범용 (Win7~11 32비트)**: `xpopup_logger_nouac\build_nouac.bat` 실행 → `dist\XPopupLogger_NoUAC.exe`
- **Rust 패킷 감시 (Win10/11 64비트)**: `xpopup_logger_rs\build_rust.bat` 실행 → `dist\XPopupLogger_Rust.exe`
- **Rust 패킷 감시 (Win7~11 32비트)**: `xpopup_logger_win7\build_win7.bat` 실행 → `dist\XPopupLogger_Win7.exe`
- **Python (단일 EXE)**: `xpopup_logger\build_exe.bat` 실행 → `dist\XPopupLogger.exe`

---

## X-PopUp CLI 메시지 송신기 (`xpopup_send.py`)

Windows XP 시절 한국산 LAN 인스턴트 메신저 **X-PopUp**(xpopup.exe, v8.10)에
CLI로 메시지를 보내는 도구.

X-PopUp은 GUI 전용이라 명령줄 입력이 없다. 이 도구는 와이어샤크/리버스 엔지니어링으로
잡아낸 **실제 성공 패킷(S2 캡처)**을 템플릿으로 삼아, 메시지 본문(RTF)과 발신자 정보만
최소 패치해 그대로 재전송한다. 과거 스크립트들이 빈 메시지를 띄우던 문제(RTF 누락 /
길이 포인터 미갱신)를 해결한 bit-perfect 구현이다.

---

## 파일 구성

| 파일/폴더 | 설명 |
|---|---|
| `xpopup_send.py` | **메인 송신 스크립트** (CLI) |
| `rawcap_20260218_213734_983527_S2_blob.bin` | ★필수 템플릿. 성공 캡처 1건의 blob(2059B). `xpopup_send.py`가 이 파일을 로드해 패치한다. **삭제/변경 금지** — 없으면 동작하지 않는다. |
| `port_scanner.py` | LAN 상의 X-PopUp 피어(포트 2040)를 찾는 보조 스캐너 |
| `redtelephone.ahk` | 사용자 산 AHK 자동화 스크립트 (본 도구와 무관, 보존용) |
| `xpopup203-8.10/` | 원본 X-PopUp 프로그램 (xpopup.exe, Readme.txt, XPopUp.txt, wait.msg) |
| `xpopup/` | 실행용 X-PopUp 복사본 (백그라운드 실행 중) |

> Python 3 표준 라이브러리만 사용한다(`socket`, `struct`, `argparse` 등). 별도 설치 불필요.

---

## 요구사항

1. Python 3.x
2. 수신측에 **X-PopUp이 실행 중**이어야 하며 TCP **2040** 포트가 열려 있어야 한다.
3. `rawcap_..._S2_blob.bin` 템플릿이 `xpopup_send.py`와 **같은 폴더**에 있어야 한다.

로컬 자기 테스트(127.0.0.1)는 X-PopUp이 `0.0.0.0:2040`에 바인드하므로 자신에게
그대로 보낼 수 있다. 단, 자기 자신에게 보내면 자신의 창에 팝업이 뜬다.

---

## 사용법

```
python xpopup_send.py [target] -m "<메시지>" [옵션]
```

### 인자

| 인자 | 기본값 | 설명 |
|---|---|---|
| `target` (위치, 생략가능) | `127.0.0.1` | 대상 IP/호스트 |
| `-m`, `--message` | (필수) | 전송할 메시지 |
| `--nick` | `AI발신` | 발신자 닉네임 (한글 CP949 인코딩) |
| `--cn` | `AI-SENDER` | 발신자 컴퓨터명 (ASCII) |
| `--sip` | 자동 | 발신 IP (생략 시 로컬 IP 자동 추정) |
| `--mac` | `00:00:00:00:00:00` | 발신 MAC |
| `--port` | `2040` | 대상 포트 |

### 종료 코드

- `0` = 성공 (SMP-ACK 수신 또는 `recvok` 확인)
- `1` = 실패 (배너/인증/전송 오류, 응답 없음)

### 예제

**1) 로컬 자기 테스트** — 같은 머신의 X-PopUp에 팝업 띄우기
```
python xpopup_send.py 127.0.0.1 -m "안녕하세요 테스트"
```

**2) LAN 피어에게 보내기**
```
python xpopup_send.py 192.168.0.250 -m "회의 5분 뒤 시작합니다"
```

**3) 발신자 정보 커스터마이징** (닉네임/컴퓨터명/IP/MAC)
```
python xpopup_send.py 192.168.0.250 -m "처방전 라인 대기" ^
  --nick "진료실5" --cn "MED-PC05" --sip 192.168.0.125 --mac 00:11:22:33:44:55
```
> cmd.exe 줄바꿈은 `^`, PowerShell은 백틱 `` ` `` `, bash는 `\` 를 쓴다.

**4) 호스트명 사용** (DNS/hosts 로 해석되는 경우)
```
python xpopup_send.py nurse-pc -m "3번 침상 벨 울림"
```

### 실행 화면 예시
```
[*] 대상: 192.168.0.250:2040
[*] 발신: AI발신 / AI-SENDER / 192.168.0.125
[*] 메시지: '안녕하세요 테스트'
[*] blob 크기: 2059B (RTF 202B)
[<] Hello XFileSender
[<] idpwok
[<] sendok
[<] sendstate,ok
[<] filestart,0,0
[>] blob 2059B 전송 완료
[<] SMP...
[성공] SMP-ACK(메시지수신)
```

---

## port_scanner.py — 피어 찾기

LAN에서 X-PopUp(포트 2040)이 켜진 머신을 찾는다. 대상 IP가 스크립트 안에
하드코딩되어 있으므로, 스캔할 대역/호스트로 수정 후 실행한다.

```
python port_scanner.py
```
기본은 `192.168.0.250`의 2040~2050 / 2420~2430 / 12040~12050 포트를 검사한다.
열린 포트가 있으면 `[+] TCP Port 2040 is OPEN` 형태로 출력한다.

---

## 프로토콜 구조 (참고)

X-PopUp 메시지 전송은 TCP 2040에서 아래 핸드셰이크를 따른다
(S2 성공 캡처 기준, `xpopup_send.py`가 그대로 재현):

```
recv  Hello XFileSender\r\n
send  \r\n            (빈 ID)
send  \r\n            (빈 PW)
recv  idpwok\r\n
send  sendfile\r\n
recv  sendok\r\n
send  multfileinfo,1,<SIZE>,1000000\r\n
send  NULL\r\n
send  <SIZE>,0,0,_nextid$$$,MEMORY,20060224,\r\n
send  MSG meta  (29개 \x02 필드 + \r\n)
recv  sendstate,ok\r\n
recv  filestart,0,0\r\n
send  <SIZE>,<SIZE>\r\n + blob
recv  SMP\x02*MSG\x02...  (수신 ACK = 핵심 성공 신호) 또는 recvok\r\n
send  sendend\r\n
```

**blob 구조** (전송 본문):
```
헤더(42B) + bin_block(고정 1812B) + RTF(가변) + \r\n\x00
```

bin_block 내 핵심 offset:
| offset | 의미 |
|---|---|
| `0x16` | RTF 본문 offset = 항상 1854 |
| `0x1e` | total size pointer = len(blob) + 2 |
| `0x26` | RTF 본문 길이 + 트레일러 3B (\r\n\x00) — ★길이가 바뀌면 반드시 갱신 |
| `0x124` | 발신자 컴퓨터명(CN) |
| `0x149` | 발신자 닉네임(CP949) |
| `0x243` | 발신자 IP |
| `0x279` | 수신자 token |
| `0x420` | 발신자 MAC |
| `0x557` | 발신자 CN(반복) |

> `0x26`(RTF 길이)을 안 고치면 메시지 길이가 S2와 다를 때 X-PopUp이 RTF 영역을
> 못 찾고 blob 시작점부터 읽어 헤더/이진 잔재가 팝업 본문에 그대로 노출된다.
> 이것이 과거 "빈 메시지/깨진 메시지" 문제의 핵심 원인이었다.

---

## 문제 해결

| 증상 | 원인 / 조치 |
|---|---|
| `[X] 배너 오류: X-PopUp 서버가 아닙니다.` | 대상 포트(2040)에 X-PopUp이 없거나 다른 서비스. `port_scanner.py`로 확인. |
| `[X] 인증 실패` | idpwok 이외 응답. 수신측 X-PopUp 버전/상태 확인. |
| `[X] filestart 응답 없음` | 서버가 MSG meta를 거부한 경우. 발신자 필드(닉네임/CN/IP/MAC) 값 확인. |
| `[실패] 응답없음` | blob은 갔으나 ACK/recvok 없음. 수신측 방화벽 또는 X-PopUp 미실행. |
| `Connection refused` | 2040 포트 안 열림. X-PopUp 실행 여부/방화벽 확인. |
| 팝업이 뜨는데 본문이 깨짐 | `0x26` RTF 길이 포인터 갱신 누락. 현재 `xpopup_send.py`는 자동 갱신하므로 정상 발생 X. |
| 한글이 깨져 보임 | 닉네임은 CP949로 인코딩됨. `--nick`에 한글 그대로 입력. |

**성공 신호**: `SMP-ACK(메시지수신)` 또는 `recvok(전송완료)` 중 하나라도 뜨면
메시지는 정상 수신·처리된 것이다. 둘 다 안 오면 실패.

---

## 비고

- 발신 IP(`--sip`) 생략 시 로컬 IP를 자동 추정한다(UDP 소켓으로 192.168.0.1 라우팅 조회).
  127.0.0.1 대상이면 발신 IP도 127.0.0.1로 고정.
- 자기 자신(127.0.0.1)에게 보내면 **자기 화면에** 팝업이 뜬다. 외부 피어 테스트는
  LAN상 다른 머신의 X-PopUp으로 해야 한다.
- UDP 7437은 X-PopUp의 접속 알림(beacon)용. 메시지 송신 자체는 TCP 2040만 사용한다.
- 원본 프로그램 사용법/저작권은 `xpopup203-8.10/Readme.txt`, `XPopUp.txt` 참조.
