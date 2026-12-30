# X-PopUp 수발신 자동기록기 (`XPopupLogger_NoUAC`)

*Created by Dr.Joo*

기존 Windows LAN 메신저 **X-PopUp**을 그대로 사용하면서, 별도 단축키(F9 등) 없이 **모든 수발신 메시지를 자동으로 기록·검색**할 수 있는 초경량 단일 실행 프로그램입니다.

---

## 바로 다운로드

아래 파일 **1개만 내려받아 더블클릭**하면 바로 실행됩니다. (Python · 드라이버 설치 불필요)

- **[XPopupLogger_NoUAC.exe 바로 다운로드 (523 KB)](https://github.com/ericjoo98-ai/xpopup_record/raw/main/releases/XPopupLogger_NoUAC.exe)**
- **지원 OS**: Windows 7 / 8 / 10 / 11 (32비트 · 64비트 모두 지원)
- **실행 권한**: **일반 사용자 권한 (관리자 권한 / UAC 불필요)**

---

## 설치 및 사용 방법

1. 위 링크에서 **`XPopupLogger_NoUAC.exe`**를 다운로드해 원하는 폴더(바탕화면, `C:\XPopupLogger\` 등)에 둡니다.
2. 파일을 더블클릭해 실행합니다.
   - 별도 관리자 권한(UAC) 없이 바로 실행됩니다.
   - **최초 1회 실행 시** Windows 로그인 시 자동 실행(`HKCU\...\Run`)이 자동 등록됩니다.
   - 이전 버전(`XPopupLogger_Rust.exe` / `XPopupLogger_Win7.exe`)이 설치되어 있던 PC에서는 자동으로 구버전을 종료·정리한 뒤 새 버전으로 교체합니다.
3. 우측 하단 **작업 트레이(빨간 말풍선 + 초록 점 아이콘)**에 상주하며 기존 X-PopUp의 수발신 내용을 자동 저장합니다.

### 주요 조작
- **트레이 아이콘 좌클릭**: 수발신 기록 조회·검색창 열기
- **창 닫기(`X`)**: 작업 트레이로 숨김 (기록 계속 유지)
- **트레이 아이콘 우클릭**: 기록창 열기/숨기기 · 기록 일시정지/재개 · CSV 내보내기 · 윈도우 시작 시 자동 실행 ON/OFF · 완전 종료
- **중복 실행 방지**: 이미 트레이에서 실행 중일 때 EXE를 다시 누르면 기존 기록창이 바로 앞으로 열립니다.

---

## 주요 기능

- **F9 단축키 불필요**: 평소처럼 X-PopUp으로 메시지를 보내고 받기만 하면 수신(`TRecvForm`)·발신(`TSendForm`) 내용이 모두 자동 기록됩니다. (`ESC` 또는 창 닫기 `X`로 취소한 작성창은 저장 제외)
- **초경량 네이티브 실행**: Rust + Win32 네이티브 GUI(`맑은 고딕`), 단일 파일 **523 KB**, 메모리 약 **12 MB**, 외부 DLL 의존성 없음
- **X-PopUp 별명 자동 연동**: `HKCU\Software\XWinPoP\ConnectNameLIST` 및 창 제목에서 X-PopUp 별명을 자동 동기화해 **`IP (X-PopUp 별명)`** 형태(예: `192.168.0.125 (5진료실)`)로 표시합니다.
- **검색 및 내보내기**: 구분(수신/발신), 기간(오늘/7일/30일/전체), 키워드 실시간 검색, 본문 복사, 상대방 별칭 설정, Excel 호환 CSV 내보내기(UTF-8 BOM)
- **포터블 저장 & 공유 폴더 안전장치**:
  - 로컬 폴더 실행 시 실행 파일 옆 `data\xpopup_history.tsv`에 포터블 저장
  - 공유(네트워크) 폴더 실행 시 다중 PC 충돌 방지를 위해 각 PC 로컬(`%LOCALAPPDATA%\XPopupLogger\`)에 자동 저장

---

## X-PopUp CLI 메시지 송신기 (`xpopup_send.py`)

GUI 클릭이나 마우스 매크로 없이 **명령줄(CLI)에서 TCP 2040으로 X-PopUp 팝업 메시지를 직접 발송**할 수 있습니다. (Python 3 표준 라이브러리만 사용, 별도 설치 불필요)

### 빠른 실행
- 필수 파일: [xpopup_send.py](xpopup_send.py) + [rawcap_20260218_213734_983527_S2_blob.bin](rawcap_20260218_213734_983527_S2_blob.bin) (같은 폴더에 위치)

```powershell
# 기본 텍스트 발송
python xpopup_send.py 192.168.0.125 -m "안녕하세요 테스트입니다" --nick "5진료실" --cn "DR5JOO"

# 줄바꿈·특수문자 포함 본문 발송 (UTF-8 파일, AHK/서버 연동 권장)
python xpopup_send.py 192.168.0.125 --message-file message.txt --nick "알림서버" --cn "NOTISERVER"
```

| 주요 옵션 | 기본값 | 설명 |
|---|---|---|
| `target` | `127.0.0.1` | 대상 PC IP 또는 호스트명 |
| `-m`, `--message` | (택1 필수) | 전송할 메시지 |
| `--message-file` | (택1 필수) | UTF-8 메시지 파일 경로 (줄바꿈·따옴표 안전 전달) |
| `--nick` | `AI발신전용(답장인식불가)` | 발신자 닉네임 (한글 CP949) |
| `--cn` | `AI-SENDER` | 발신자 PC명 (ASCII) |
| `--port` | `2040` | 대상 X-PopUp TCP 포트 |

- 종료 코드: `0`(전송 성공 — `SMP-ACK`/`recvok` 수신) / `1`(실패)
- 상세 프로토콜 구조, 바이너리 오프셋, 문제 해결은 **[CLI 상세 가이드 (docs/CLI_GUIDE.md)](docs/CLI_GUIDE.md)** 를 참고하세요.

---

## 소스 구성 및 빌드 참고

| 폴더 / 파일 | 설명 |
|---|---|
| `xpopup_logger_nouac/` | **메인 수발신 기록기 (무권한 · Win7~11 32비트 공용 Rust 소스)** — `build_nouac.bat`으로 빌드 |
| `releases/XPopupLogger_NoUAC.exe` | 바로 실행 가능한 배포용 단일 EXE |
| `xpopup_send.py` | **X-PopUp CLI 메시지 송신기** (`rawcap_..._S2_blob.bin` 템플릿 기반) |
| `port_scanner.py` | LAN 내 X-PopUp(TCP 2040) 피어 스캐너 |
| `docs/CLI_GUIDE.md` | CLI 송신기 상세 옵션·프로토콜·트러블슈팅 문서 |
| `xpopup_logger_rs/`, `xpopup_logger_win7/`, `xpopup_logger/` | 패킷 감시 방식 실험/참고 소스 |
