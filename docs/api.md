# HTTP / WebSocket API

기본 주소는 `http://127.0.0.1:8787`입니다. macOS 앱을 외부 네트워크에서 연결할 때는 Tailscale Serve HTTPS 주소를 등록합니다.

## 인증

모든 REST 경로는 다음 헤더가 필요합니다.

```http
Authorization: Bearer <HSM_AUTH_TOKEN>
```

토큰 발급은 `home-server-monitor-agent -generate-token` 명령으로 합니다. WebSocket은 브라우저 API에서 별도 인증 헤더를 지정할 수 없어 `GET /api/v1/auth/ws-ticket`으로 발급한 난수 티켓을 사용합니다. 티켓은 30초 뒤 만료되고 한 번만 사용할 수 있습니다.

허용 Origin은 `HSM_ALLOWED_ORIGINS`로 쉼표 구분 지정할 수 있습니다. 기본값은 `tauri://localhost`, `http://tauri.localhost`, `https://tauri.localhost`, `http://localhost:1420`입니다. 와일드카드 Origin은 허용하지 않습니다.

## 경로

| 메서드 | 경로 | 기능 |
| --- | --- | --- |
| GET | `/api/v1/health` | 에이전트 상태와 호스트 이름 |
| GET | `/api/v1/system/snapshot` | 시스템 및 Docker 최신 스냅샷 |
| GET | `/api/v1/history?range=5m` | 시스템 과거 기록 |
| GET | `/api/v1/auth/ws-ticket` | 1회용 WebSocket 티켓 발급 |
| GET | `/api/v1/stream?ticket=…` | 실시간 스냅샷 WebSocket |
| GET | `/api/v1/docker/containers` | Docker 요약과 컨테이너 목록 |
| GET | `/api/v1/docker/containers/{id}` | 컨테이너 현재 상태 |
| GET | `/api/v1/docker/containers/{id}/history?range=1h` | 컨테이너 과거 기록 |

기록 범위는 `5m`, `15m`, `1h`, `6h`, `24h`, `7d` 중 하나입니다. 잘못된 범위는 HTTP 400을 반환합니다.

## 실시간 메시지

서버는 연결 직후와 새 표본마다 다음 구조의 JSON을 보냅니다.

```json
{
  "type": "snapshot",
  "data": {
    "collectedAt": "2026-10-11T01:00:00Z",
    "system": { "cpu": { "usagePercent": 12.4 } },
    "docker": { "available": true, "containers": [] }
  }
}
```

실제 스냅샷에는 `AgentSnapshot`의 CPU, 메모리, 온도, 네트워크, 디스크, Docker 필드가 포함됩니다. 사용 불가능한 센서 값은 `null`이며, `docker.available=false`는 Docker API에 접근할 수 없다는 뜻입니다. 다른 시스템 값은 계속 제공됩니다.

## 과거 기록

시스템 `points` 각 항목은 시각, CPU 비율, 메모리 비율, 수신/송신 초당 바이트 평균을 포함합니다. 컨테이너 기록은 CPU 비율, 메모리 바이트, 누적 네트워크 바이트와 블록 I/O 바이트를 포함합니다. 기간이 긴 조회는 SQLite에서 시간 버킷 평균으로 줄여 반환합니다.

WebSocket 요청은 `Origin`이 앱 허용 목록에 있을 때만 업그레이드됩니다. 티켓 쿼리 값은 30초 동안만 유효하며, API 서버는 요청 URL이나 인증 헤더를 기본 로그에 기록하지 않습니다.
