# X-PopUp CLI 메시지 송신기 (`xpopup_send.py`) 상세 가이드

*Created by Dr.Joo*

GUI 자동화(마우스 클릭·창 조작) 없이 **TCP 2040 프로토콜로 직접 X-PopUp 팝업 메시지를 발송**하는 Python 3 CLI 도구입니다.  
Python 3 표준 라이브러리(`socket`, `struct`, `argparse`)만 사용하므로 별도 패키지 설치가 필요 없습니다.

---

## 필수 파일

| 파일 | 설명 |
|---|---|
| `xpopup_send.py` | 메인 CLI 송신 스크립트 |
| `rawcap_20260218_213734_983527_S2_blob.bin` | 필수 템플릿(2059B). `xpopup_send.py`와 **같은 폴더**에 위치해야 합니다. |
| `port_scanner.py` | LAN 내 X-PopUp(TCP 2040) 열린 PC 확인용 보조 스캐너 |

---

## 사용법 및 옵션

```powershell
python xpopup_send.py [target] (-m "<메시지>" | --message-file "<UTF-8 파일>") [옵션]
```

| 옵션 | 기본값 | 설명 |
|---|---|---|
| `target` | `127.0.0.1` | 대상 PC IP 또는 호스트명 |
| `-m`, `--message` | (택1 필수) | 전송할 메시지 본문 |
| `--message-file` | (택1 필수) | UTF-8 텍스트 파일 경로 (줄바꿈·따옴표·한글 안전 전달, AHK/배치 연동 권장) |
| `--nick` | `AI발신전용(답장인식불가)` | 발신자 닉네임 (CP949 자동 인코딩) |
| `--cn` | `AI-SENDER` | 발신자 PC명 (ASCII) |
| `--sip` | 자동 감지 | 발신 IP (생략 시 로컬 IP 자동 추정) |
| `--mac` | `00:00:00:00:00:00` | 발신 MAC |
| `--port` | `2040` | 대상 X-PopUp TCP 포트 |

### 종료 코드 (Exit Code)
- `0`: 성공 (`SMP-ACK` 또는 `recvok` 수신 확인)
- `1`: 실패 (연결 거부, 배너/인증 오류, 응답 없음)

---

## 사용 예제

```powershell
# 1) 로컬 자기 테스트
python xpopup_send.py 127.0.0.1 -m "안녕하세요 테스트"

# 2) LAN 피어 발송 (발신자 닉네임/PC명 지정)
python xpopup_send.py 192.168.0.125 -m "회의 5분 뒤 시작합니다" --nick "안내" --cn "NOTICE"

# 3) 줄바꿈·특수문자가 포함된 본문을 파일로 안전 발송
python xpopup_send.py 192.168.0.125 --message-file message.txt --nick "5진료실" --cn "DR5JOO"
```

---

## 프로토콜 구조 (TCP 2040)

```text
recv  Hello XFileSender\r\n
send  \r\n            (빈 ID)
send  \r\n            (빈 PW)
recv  idpwok\r\n
send  sendfile\r\n
recv  sendok\r\n
send  multfileinfo,1,<SIZE>,1000000\r\n
send  NULL\r\n
send  <SIZE>,0,0,_nextid$$$,MEMORY,20060224,\r\n
send  MSG meta  (29개 \x02 구분 필드 + \r\n)
recv  sendstate,ok\r\n
recv  filestart,0,0\r\n
send  <SIZE>,<SIZE>\r\n + blob
recv  SMP\x02*MSG\x02... (수신 ACK) / recvok\r\n
send  sendend\r\n
```

### Blob 레이아웃
```text
헤더(42B: "X-PopUp Data[203]\r\nhttp://www.xpopup.com\r\n")
+ bin_block(고정 1812B)
+ CP949 RTF 본문(가변)
+ \r\n\x00 (트레일러 3B)
```

| bin_block 오프셋 | 의미 |
|---|---|
| `0x16` | RTF 시작 오프셋 (고정 `1854`) |
| `0x1e` | 전체 크기 포인터 (`len(blob) + 2`) |
| `0x26` | RTF 길이 + 트레일러 3B (`\r\n\x00`) — 본문 길이 변경 시 필수 갱신 |
| `0x124` / `0x557` | 발신자 PC명 (CN) |
| `0x149` | 발신자 닉네임 (CP949) |
| `0x243` | 발신자 IP |
| `0x279` | 수신자 토큰 |
| `0x420` | 발신자 MAC |

---

## 문제 해결

| 증상 | 원인 및 조치 |
|---|---|
| `Connection refused` | 대상 PC에서 X-PopUp 미실행 또는 TCP 2040 방화벽 차단 |
| `[X] 배너 오류` | 대상 2040 포트에 X-PopUp이 아닌 다른 서비스가 바인딩됨 |
| `[X] filestart 응답 없음` | `MSG` 메타 거부 — 발신자 닉네임/CN/IP 값 확인 |
| `[실패] 응답없음` | 전송 후 `SMP-ACK`/`recvok` 미수신 — 방화벽·네트워크 상태 확인 |
