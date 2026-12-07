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
| POST | `/api/v1/docker/containers/{id}/{action}` | 컨테이너 `start` · `stop` · `restart` (기본 꺼짐, 아래 참고) |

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

실제 스냅샷에는 `AgentSnapshot`의 CPU, 메모리, 온도, 네트워크, 디스크, Docker 필드가 포함됩니다. Docker 컨테이너 항목에는 `startedAt`(마지막 시작 시각), `createdAt`, `restartCount`, `health`(healthcheck가 있을 때 `starting`·`healthy`·`unhealthy`)가 있고, 실행 중이 아닌 컨테이너에는 `exitCode`와 `finishedAt`도 포함됩니다. 구버전 에이전트는 이 필드를 보내지 않으며, 앱은 값이 없으면 `—`로 표시합니다. 컨테이너 `cpuPercent`는 docker stats 방식(코어 합산)입니다. 사용 불가능한 센서 값은 `null`이며, `docker.available=false`는 Docker API에 접근할 수 없다는 뜻입니다. 다른 시스템 값은 계속 제공됩니다.

## 과거 기록

시스템 `points` 각 항목은 시각, CPU 비율, 메모리 비율, CPU 온도(`temperatureCelsius`, 센서가 없으면 `null`), 수신/송신 초당 바이트 평균을 포함합니다. 컨테이너 기록은 CPU 비율, 메모리 바이트, 누적 네트워크 바이트와 블록 I/O 바이트를 포함합니다. 기간이 긴 조회는 SQLite에서 시간 버킷 평균으로 줄여 반환합니다.

WebSocket 요청은 `Origin`이 앱 허용 목록에 있을 때만 업그레이드됩니다. 티켓 쿼리 값은 30초 동안만 유효하며, API 서버는 요청 URL이나 인증 헤더를 기본 로그에 기록하지 않습니다.

## 컨테이너 제어

`POST /api/v1/docker/containers/{id}/{action}` (`action`: `start`, `stop`, `restart`)은 에이전트에 `HSM_DOCKER_CONTROL=true`가 설정되고 Docker 프록시에도 `HSM_DOCKER_PROXY_ALLOW_CONTROL=true`가 있어야 동작합니다. 기본은 꺼짐이며, 켜졌는지는 스냅샷의 `docker.controlEnabled`로 알 수 있습니다(구버전 에이전트는 이 필드가 없습니다).

- `{id}`는 현재 목록에 있는 컨테이너 ID의 앞 12자리 이상이며, 정확히 한 컨테이너와 맞아야 합니다. 본문은 필요 없습니다.
- 성공: `200 {"ok": true, "action": "stop", "id": "<전체 ID>"}`. 이미 그 상태인 컨테이너도 성공으로 봅니다(Docker 엔진의 304). 종료 · 재시작은 컨테이너가 정리되길 기다리느라 최대 약 140초 걸릴 수 있습니다.
- 실패는 `{"error": "...", "code": "..."}` 형태입니다.

| 상태 | `code` | 의미 |
| --- | --- | --- |
| 403 | `control-disabled` | 에이전트에서 컨테이너 제어가 꺼져 있음 |
| 403 | `proxy-forbidden` | Docker 프록시가 제어를 허용하지 않음 |
| 404 | — | 없는 컨테이너 또는 지원하지 않는 작업 |
| 409 | `busy` | 같은 컨테이너에 다른 작업이 진행 중(컨테이너별 동시 1건) |
| 409 | `state-conflict` | 컨테이너의 현재 상태에서 할 수 없는 작업 |
| 429 | `rate-limited` | 분당 30회 제한 초과 |
| 502 | `docker-unavailable` | Docker 엔진이 작업을 끝내지 못함(엔진의 오류 문구는 전달하지 않음) |
| 504 | `timeout` | 제한 시간 안에 끝나지 않음 |

성공한 작업은 에이전트가 Docker 목록을 곧바로 다시 조회해 스냅샷에 반영합니다. 요청은 허용 Origin 검사와 Bearer 인증을 거치며, `OPTIONS` 사전 요청은 `GET, POST, OPTIONS`를 허용합니다.

## 컨테이너 포트

스냅샷의 컨테이너 항목에는 `ports`(`hostIp`, `hostPort`, `containerPort`, `protocol`)와 `networkMode`가 있습니다. 호스트에 게시하지 않은 포트는 `hostPort`가 0이고 `hostIp`가 빈 문자열입니다. IPv4와 IPv6 와일드카드로 같이 게시된 포트는 하나로 합쳐 보내고, 서로 다른 바인드 주소는 각각 보냅니다. `networkMode`가 `host`이면 포트 매핑이 없습니다. 구버전 에이전트는 두 필드를 보내지 않으며, 이때 앱은 사용자가 켠 경우에 한해 SSH로 `docker ps`를 읽어 같은 모양으로 채웁니다([구조 설명](architecture.md#컨테이너-포트-ssh-대체-경로)).
