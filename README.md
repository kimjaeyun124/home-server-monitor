# Home Server Monitor

Ubuntu 홈서버의 시스템 및 Docker 상태를 macOS에서 확인하는 모니터링 앱입니다. 화면과 동작은 제공된 `G10 Monitor.html` 및 Docker 디자인을 바탕으로 구현했습니다. 앱 이름은 **Home Server Monitor**로 정했습니다.

## 구성

- `apps/desktop`: React, TypeScript, Vite, Tauri 2 macOS 앱
- `agent`: Gin 기반 Go 에이전트와 제한된 Docker API Unix 소켓 프록시
- `docs`: 아키텍처, HTTP/WebSocket API, Ubuntu 배포 절차
- `deploy`: systemd 서비스 파일과 환경 파일 예시

## 빠른 시작

### macOS 앱

```sh
cd apps/desktop
npm ci
npm run tauri dev
```

앱 배포용 패키지는 macOS에서 다음 명령으로 생성합니다.

```sh
npm run tauri build
```

### Go 실행 파일 빌드

Go 1.26 이상이 필요합니다.

```sh
cd agent
go build -trimpath -o build/home-server-monitor-agent ./cmd/agent
go build -trimpath -o build/home-server-monitor-docker-proxy ./cmd/docker-proxy
```

토큰을 생성한 뒤 `HSM_AUTH_TOKEN` 환경 변수에 지정해야 에이전트가 시작됩니다.

```sh
./build/home-server-monitor-agent -generate-token
```

Ubuntu 설치 및 Tailscale 연결은 [배포 안내](docs/deployment.md)를 따르세요.

## 수집과 보존

- 시스템 CPU, 메모리, 네트워크, 디스크 정보는 기본 1초 간격으로 수집합니다.
- 하드웨어 온도는 센서가 제공할 때만 표시합니다. 센서가 없으면 `사용할 수 없음`으로 남습니다.
- Docker 목록과 상태는 5초, 리소스 통계는 2초 간격으로 조회합니다.
- SQLite 기록은 10초 단위로 쓰며 기본 보존 기간은 7일입니다.
- 수집 주기와 기록 보존 기간은 환경 변수로 조정할 수 있습니다.
- 모니터링 API에는 컨테이너 시작·중지·삭제 기능이 없습니다.

## 보안 경계

- API는 Bearer 토큰을 요구하며, WebSocket은 30초 만료·1회 사용 티켓으로 엽니다.
- 앱 토큰은 macOS Keychain에 저장합니다.
- 에이전트는 기본적으로 `127.0.0.1:8787`에 바인딩합니다. 원격 접속은 Tailscale Serve HTTPS를 권장합니다.
- Docker SDK는 agent 전용 Unix 소켓 프록시를 사용합니다. 프록시는 GET 요청 중 버전, 컨테이너 목록, 컨테이너 상세 상태, 단발 통계만 허용하고 목록·inspect 응답에서 불필요한 설정 값은 제거합니다.
- Docker 프록시 서비스 계정은 Docker 소켓 그룹에 속하므로 해당 계정 자체는 Docker 데몬 전체 권한을 갖습니다. 프록시는 접근 범위를 줄이지만, 프록시 프로세스가 침해되면 Docker 권한이 악용될 수 있습니다. 에이전트 서비스 계정에는 Docker 그룹을 부여하지 마세요.
- Tailscale Funnel이나 공개 포트 포워딩으로 에이전트를 인터넷에 공개하지 마세요.

## 검증 상태

프로젝트 생성 환경에서 프런트엔드 production build, Rust `cargo check`, Go `go build`를 확인합니다. Ubuntu 실서버, 실제 Docker 엔진, Tailscale HTTPS 및 macOS 알림 권한은 각 장비에서 별도 실환경 확인이 필요합니다.

자세한 내용은 [구조 설명](docs/architecture.md), [API 명세](docs/api.md), [배포 안내](docs/deployment.md)를 참조하세요.
