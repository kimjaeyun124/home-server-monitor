# Ubuntu / macOS 배포

## 1. Go 실행 파일 빌드

Ubuntu 서버에서 직접 빌드하거나 Go 1.26 이상 환경에서 Linux용 파일을 교차 빌드합니다. G10은 x86-64 CPU이므로 `amd64`를 사용합니다.

```sh
cd agent
GOOS=linux GOARCH=amd64 CGO_ENABLED=0 go build -trimpath -o build/home-server-monitor-agent ./cmd/agent
GOOS=linux GOARCH=amd64 CGO_ENABLED=0 go build -trimpath -o build/home-server-monitor-docker-proxy ./cmd/docker-proxy
```

두 실행 파일을 Ubuntu의 `/usr/local/bin/`으로 복사합니다.

## 2. 전용 계정과 Docker 프록시

프록시만 Docker 소켓 그룹 권한을 갖도록 서비스 계정을 분리합니다. Docker 그룹 권한은 Docker 데몬 전체 권한과 같으므로 `home-server-monitor` 에이전트 계정을 Docker 그룹에 추가하지 마세요.

```sh
sudo groupadd --system home-server-monitor
sudo useradd --system --no-create-home --shell /usr/sbin/nologin --gid home-server-monitor home-server-monitor
sudo useradd --system --no-create-home --shell /usr/sbin/nologin --gid home-server-monitor home-server-monitor-proxy
sudo usermod -aG docker home-server-monitor-proxy
```

`home-server-monitor-docker-proxy.service`는 `/run/home-server-monitor-docker-proxy/docker.sock`을 만들고 0660 권한으로 공유합니다. Docker 프록시는 loopback 네트워크 포트가 아닌 Unix 소켓만 사용합니다. `/var/run/docker.sock` 또는 다른 Docker API TCP 포트를 외부에 공개하지 마세요.

## 3. API 토큰과 systemd 설정

토큰을 로컬에서 생성합니다.

```sh
/usr/local/bin/home-server-monitor-agent -generate-token
```

출력된 토큰을 `/etc/home-server-monitor/agent.env`의 `HSM_AUTH_TOKEN`에 넣고, 파일 소유자를 `root:root`, 권한을 `0600`으로 설정합니다. 파일 예시는 [agent.env.example](../deploy/agent.env.example)입니다.

```sh
sudo install -d -m 0750 /etc/home-server-monitor
sudo install -o root -g root -m 0600 deploy/agent.env.example /etc/home-server-monitor/agent.env
sudoedit /etc/home-server-monitor/agent.env
```

배포 전에 다음 두 파일의 토큰 및 서버 환경을 확인합니다.

- [home-server-monitor-docker-proxy.service](../deploy/home-server-monitor-docker-proxy.service)
- [home-server-monitor-agent.service](../deploy/home-server-monitor-agent.service)

설치 후 서비스를 시작합니다.

```sh
sudo install -m 0644 deploy/home-server-monitor-agent.service /etc/systemd/system/
sudo install -m 0644 deploy/home-server-monitor-docker-proxy.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now home-server-monitor-docker-proxy.service home-server-monitor-agent.service
sudo systemctl status home-server-monitor-docker-proxy.service home-server-monitor-agent.service
```

에이전트는 기본적으로 `127.0.0.1:8787`에서만 대기합니다. 로컬에서 다음 명령으로 상태를 확인할 수 있습니다.

```sh
curl -H 'Authorization: Bearer <HSM_AUTH_TOKEN>' http://127.0.0.1:8787/api/v1/health
```

## 4. Tailscale Serve HTTPS

Ubuntu 서버에 Tailscale을 연결한 뒤 loopback 에이전트를 tailnet 전용 HTTPS 이름으로 제공하도록 설정합니다.

```sh
sudo tailscale serve --bg --https=443 http://127.0.0.1:8787
sudo tailscale serve status
```

macOS 앱의 서버 주소에는 출력된 MagicDNS 이름의 HTTPS URL을 입력합니다. 예: `https://g10.example-tailnet.ts.net`. HTTPS 주소는 기본 포트 443을 쓰므로 앱의 HTTP 포트 설정값을 붙이지 않습니다. tailnet ACL로 접속 가능한 사용자와 기기를 제한하고 `tailscale funnel`이나 공유기 포트 포워딩은 사용하지 마세요.

## 5. macOS 앱 빌드와 등록

macOS에서 다음 명령을 실행합니다.

```sh
cd apps/desktop
npm ci
npm run tauri build
```

생성된 `.app`/`.dmg`를 실행하고 서버 추가 창에서 다음 정보를 입력합니다.

- 이름: `G10` 등 식별하기 쉬운 이름
- 주소: `https://`로 시작하는 Tailscale Serve MagicDNS 주소
- 포트: HTTP 직결 연결에만 사용. HTTPS 기본 포트는 443
- 토큰: `/etc/home-server-monitor/agent.env`에 저장한 값

macOS 알림은 처음 알림을 보낼 때 시스템 권한을 요청합니다. 토큰은 이 Mac의 Keychain에 저장됩니다.

## 환경 변수

| 변수 | 기본값 | 의미 |
| --- | --- | --- |
| `HSM_AUTH_TOKEN` | 필수 | REST API 인증 토큰 |
| `HSM_LISTEN_ADDRESS` | `127.0.0.1:8787` | Gin API 대기 주소 |
| `HSM_DATA_DIR` | `~/.local/share/home-server-monitor` | SQLite 데이터 디렉터리 |
| `HSM_DOCKER_HOST` | `unix:///run/home-server-monitor-docker-proxy/docker.sock` | 제한형 Docker 프록시 주소 |
| `HSM_SYSTEM_INTERVAL` | `1s` | 시스템 수집 간격 (`500ms`~`30s`) |
| `HSM_DOCKER_INTERVAL` | `2s` | Docker 수집 간격 (`1s`~`1m`) |
| `HSM_HISTORY_INTERVAL` | `10s` | SQLite 기록 간격 (`5s`~`10m`) |
| `HSM_RETENTION_DAYS` | `7` | 보존 기간 (`1`~`365`일) |
| `HSM_ALLOWED_ORIGINS` | Tauri 기본 목록 | 쉼표 구분 CORS 허용 Origin 목록 |

실서버 검증은 Linux 장비와 Docker 데몬에 서비스를 설치한 후 진행해야 합니다. 개발 Mac에서 확인한 Go 빌드는 Ubuntu 시스템 센서나 Docker 소켓의 실동작 검증을 대신하지 않습니다.
