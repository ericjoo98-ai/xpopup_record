# X-PopUp 수발신 패킷 기록기 및 조회창 설계 (Option 2)

## 1. 목적 및 제약 조건
- 기존 `xpopup.exe` 및 현재 PC의 자동발신(`redtelephone.ahk` + `xpopup_send.py`)은 **전혀 수정하거나 중단하지 않음**.
- 별도 드라이버(Npcap)나 외부 패키지 설치 없이 **Python 3 표준 라이브러리**만으로 동작.
- **초경량 리소스 설계**:
  - `recvfrom_into()` 사전 할당 64KB 버퍼 사용(패킷당 힙 할당 0).
  - 패킷 루프 최상단에서 IPv4 프로토콜 바이트(`buf[9] == 6`, TCP)와 TCP 목적지 포트(`dst_port == 2040`)만 2회 바이트 비교로 즉시 필터링 → 병원 LAN의 MySQL/EMR/DICOM 등 99.99% 비대상 트래픽을 마이크로초 단위로 폐기.
  - 스트림 버퍼는 진행 중인 TCP 2040 연결에만 일시 할당되며 완료 즉시 해제 + 30초 유휴 타임아웃 및 연결당 최대 크기 제한(20MB).
  - GUI는 SQLite 인덱스 기반 최근 500건 페이징 조회로 메모리 사용량 최소화(예상 CPU 0.1~0.5% 이하, RAM 20~35MB).

## 2. 아키텍처
```
xpopup_logger/
├── __init__.py
├── protocol_parser.py    # TCP 2040 스트림 파싱, bin_block 추출, CP949 RTF -> UTF-8 디코딩, 이미지/파일 감지
├── storage.py            # SQLite(WAL) 저장소, peers 별칭 자동학습/편집, 필터 검색, CSV 내보내기
├── packet_sniffer.py     # Windows SIO_RCVALL 로우소켓 + (src_ip,src_port,dst_ip,dst_port) TCP seq 재조립기
├── viewer_gui.py         # Tkinter 실시간 조회창 (검색/필터/복사/별칭편집/이미지열기/CSV내보내기)
├── main.py               # 진입점 (GUI 실행 + 관리자 권한 확인 + 헤드리스 --cli 모드 지원)
├── run_xpopup_logger.bat # 관리자 권한 자동 승격 실행기
└── tests/
    ├── test_protocol_parser.py
    ├── test_storage.py
    └── test_packet_sniffer.py
```

## 3. 프로토콜 파싱 규격 (TCP 2040)
- X-PopUp은 항상 송신측이 수신측 TCP 2040으로 접속:
  - `src_ip == local_ip and dst_port == 2040` → `OUT` (발신), `peer_ip = dst_ip`
  - `dst_ip == local_ip and dst_port == 2040` → `IN` (수신), `peer_ip = src_ip`
- 클라이언트→서버 스트림 파싱:
  1. `multfileinfo,<count>,<total_size>,...` / `<size>,0,0,<filename>,<mode>,<date>,\r\n`
  2. `MSG\x02...` (29필드 메타: `[11]=sender_ip`, `[12]=sender_nick(CP949)`, `[13]=sender_cn`, `[14]=sender_mac`, `[23]=nick_utf8_hex`)
  3. `<size>,<size>\r\n` 뒤 `<size>` 바이트 페이로드:
     - `X-PopUp Data[` 로 시작: 42B 헤더 + 1812B `bin_block` + RTF 추출 (`0x16` rtf_ptr, `0x26` rtf_len, `0x124` CN, `0x149` nick, `0x243` IP).
     - `SMP\x02` 로 시작: 상태/핑 패킷 → 기록 제외.
     - 일반 파일 전송(`filename != "_nextid$$$"`): `msg_type = "FILE"`로 파일명/크기 기록.
  4. RTF 디코딩: CP949 `\'xx` 이스케이프, `\par`/`\line`/`\tab`, `\uN` 유니코드, `{\fonttbl...}`/`{\colortbl...}`/`{\stylesheet...}`/`{\info...}` 스킵, `{\pict...}` HEX 이미지 추출(PNG/JPEG/BMP/WMF 감지 시 `attachments/` 저장).

## 4. SQLite 스키마 (`data/xpopup_history.db`)
- `messages`: `id`, `timestamp`, `direction`, `local_ip`, `peer_ip`, `sender_nick`, `sender_cn`, `msg_type`, `body_text`, `has_image`, `attachment_path`, `raw_size`, `dedup_key`
- `peers`: `ip` (PK), `alias`, `last_nick`, `last_cn`, `updated_at`
- WAL 모드 + `busy_timeout=5000` + 인덱스(`timestamp DESC`, `direction`, `peer_ip`).

## 5. 검증 계획
- 단위 테스트 (`unittest`): S2 실제 캡처 blob 파싱, CP949 RTF 특수문자/줄바꿈/이미지 추출, SMP 무시, TCP 분할/순서역전/재전송 재조립, SQLite 저장/필터/CSV 내보내기.
- 5진료실(`192.168.0.125`) 실전 테스트: 현재 PC에서 로거 실행 후 `xpopup_send.py` 발신 캡처 확인 + 수신 테스트 안내.
