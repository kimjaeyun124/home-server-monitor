# 아키텍처

## 실행 흐름

```mermaid
flowchart LR
  UI[macOS Tauri 앱<br/>React + TypeScript] -->|HTTPS REST / WSS| TS[Tailscale Serve]
  TS -->|127.0.0.1:8787| API[Gin API<br/>Bearer 인증]
  API --> HUB[WebSocket 공유 허브]
  API --> DB[(SQLite WAL)]
  COL[시스템 수집기<br/>gopsutil] --> HUB
  COL --> DB
  DOC[Docker 수집기<br/>Moby SDK] --> DPROXY[제한형 Unix 소켓 프록시]
  DPROXY -->|GET allowlist| SOCK[Docker Engine socket]
  DOC --> HUB
  DOC --> DB
```

## 책임 경계

### macOS 앱

- 서버 프로필과 알림 설정을 앱 설정 파일에 저장하고, 접근 토큰은 Keychain에 별도로 둡니다.
- 시스템 스냅샷과 Docker 데이터를 REST/WebSocket으로 받아 화면에 표시합니다.
- 연결이 끊기면 지수 백오프로 다시 연결합니다.
- 선택한 기록 범위에 맞춰 SQLite 집계 API를 조회합니다.
- 메뉴 막대에는 연결 상태와 CPU·메모리 비율을 표시하고, 메뉴 클릭으로 요약 팝오버를 엽니다.

### Go 에이전트

- 시스템 수집은 서버에서 한 번 수행하고 최신 스냅샷을 여러 클라이언트에 공유합니다.
- 시스템 정보는 1초, Docker 정보는 2초/5초, 기록은 10초 단위로 갱신합니다.
- SQLite에는 시스템 집계와 컨테이너별 누적 통계를 같은 트랜잭션으로 기록합니다.
- 기록 보존 정책은 기본 7일이며 1시간마다 지난 행을 정리합니다.
- Docker 접근 오류는 `docker.available=false`로 분리해 시스템 모니터링을 계속합니다.

### Docker 접근 제한

에이전트 계정이 `/var/run/docker.sock`에 직접 접근하지 않도록 별도 프록시 프로세스를 제공합니다. 프록시는 다음 요청만 허용합니다.

- `GET /_ping`, `GET /version`
- `GET /containers/json?all=1` (목록 응답을 이름, ID, 이미지, 상태 필드로 축소)
- `GET /containers/{id}/json` (ID와 시작 시각·상태만 반환)
- `GET /containers/{id}/stats?stream=false&one-shot=true`

그 밖의 Docker API 경로와 HTTP 메서드는 거부합니다. 프록시는 Unix 소켓으로만 제공하며, 에이전트와 공유하는 서비스 전용 그룹만 해당 소켓에 접근하게 합니다. 프록시 서비스 계정은 Docker 그룹 권한을 가지므로 보안 경계와 업데이트를 관리해야 합니다.

## 성능 및 상태 처리

- WebSocket 구독자마다 수집기를 만들지 않습니다. 허브의 각 클라이언트 큐는 한 샘플로 제한하고 늦은 클라이언트에는 최신값을 전달합니다.
- WebSocket 동시 연결 상한은 32개입니다.
- Docker 통계 조회는 한 번에 최대 4개 컨테이너로 제한하고, 요청별 타임아웃을 둡니다.
- 클라이언트 그래프는 한 화면에 최대 180개 데이터 점을 표시합니다.
- gopsutil 값이 없거나 장치 센서가 제공되지 않으면 null로 전달합니다.

## 설정 파일과 민감 데이터

- 서버 토큰은 macOS Keychain 서비스 `com.homeservermonitor.desktop`에 저장합니다.
- 에이전트 토큰은 systemd 환경 파일에서만 읽으며 로그에 남기지 않습니다.
- 앱 설정은 macOS 앱 설정 경로에 원자적으로 저장합니다.
- 에이전트 데이터베이스는 `HSM_DATA_DIR/metrics.sqlite3`에 두고 WAL 모드를 사용합니다.
- Tailscale Serve를 쓰면 외부 구간은 HTTPS/WSS로 보호하고, 에이전트 프로세스는 loopback에만 노출합니다.
