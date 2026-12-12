# Linux 서버 설치와 macOS 앱 연결

Linux 통합 배포본에는 역할별 설치 도구가 포함되어 있습니다. 웹을 먼저 설치하거나 여러 서버에서 같은 도구로 에이전트를 설치하려면 [배포 안내](../README.md)를 참고하세요. 아래 1~3절은 수동 설치 절차입니다.

## 1. Go 실행 파일 빌드

Ubuntu Server·Desktop이나 Proxmox VE 노드에 에이전트를 설치하면 해당 호스트의 CPU·RAM·디스크·네트워크를 수집합니다. VM 안에 설치하면 그 게스트의 지표를 수집합니다. Proxmox 클러스터의 VM·LXC 목록 및 제어는 별도의 관리 기능입니다.

배포 압축 파일을 받았다면 `uname -m`에 맞게 `x86_64`는 `linux-amd64`, `aarch64`는 `linux-arm64`를 선택합니다. 압축을 푼 디렉터리에서 실행 파일을 설치하고 2절로 이동합니다.

```sh
sudo install -m 0755 bin/home-server-monitor-agent /usr/local/bin/
# 이 호스트의 Docker도 모니터링할 경우
sudo install -m 0755 bin/home-server-monitor-docker-proxy /usr/local/bin/
```

소스에서 빌드하려면 Go 1.26 이상 환경에서 다음 명령을 실행합니다. 예시는 x86-64입니다.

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
# Docker를 사용하는 호스트에서만 아래 두 줄을 실행합니다.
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

설치 후 서비스를 시작합니다. Docker가 없는 호스트에서는 에이전트 서비스만 설치하고 시작하면 됩니다.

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

## 4. 맥 앱에서 접속할 HTTPS 주소 설정

### 같은 네트워크에서 직접 연결

Mac에서 해석할 수 있는 서버 이름과 그 이름이 SAN에 포함된 인증서, 일치하는 개인 키를 준비합니다. IP로 접속할 경우 인증서의 IP SAN에 해당 주소가 있어야 합니다. 사설 CA를 쓴다면 Mac이 해당 CA를 신뢰해야 합니다.

```sh
sudo install -d -o root -g home-server-monitor -m 0750 /etc/home-server-monitor /etc/home-server-monitor/tls
sudo install -o root -g home-server-monitor -m 0640 fullchain.pem /etc/home-server-monitor/tls/fullchain.pem
sudo install -o root -g home-server-monitor -m 0640 privkey.pem /etc/home-server-monitor/tls/privkey.pem
```

`/etc/home-server-monitor/agent.env`에서 아래 예시의 IP를 서버의 LAN 주소로 바꿉니다. 방화벽은 접속할 Mac이나 관리용 LAN에서 이 포트로 들어오는 연결을 허용해야 합니다.

```ini
HSM_LISTEN_ADDRESS=192.168.1.10:8787
HSM_TLS_CERT_FILE=/etc/home-server-monitor/tls/fullchain.pem
HSM_TLS_KEY_FILE=/etc/home-server-monitor/tls/privkey.pem
```

`sudo systemctl restart home-server-monitor-agent`를 실행합니다. 맥 앱에서 **서버 추가 → 서버 주소**에 포트를 포함한 주소(예: `https://server.home.arpa:8787`)와 접근 토큰을 입력하고 **연결 테스트**를 누릅니다. 인증서 갱신 후에는 파일을 교체하고 서비스를 재시작합니다.

### Tailscale Serve로 연결

Ubuntu 서버에 Tailscale을 연결한 뒤 loopback 에이전트를 tailnet 전용 HTTPS 이름으로 제공하도록 설정합니다.

```sh
sudo tailscale serve --bg --https=443 http://127.0.0.1:8787
sudo tailscale serve status
```

macOS 앱의 서버 주소에는 출력된 MagicDNS 이름의 HTTPS URL을 입력합니다. 예: `https://g10.example-tailnet.ts.net`. HTTPS 주소는 기본 포트 443을 쓰므로 앱의 HTTP 포트 설정값을 붙이지 않습니다. tailnet ACL로 접속 가능한 사용자와 기기를 제한하고 `tailscale funnel`이나 공유기 포트 포워딩은 사용하지 마세요.

### Cloudflare Tunnel로 연결

1. 서버의 에이전트를 `127.0.0.1:8787`에서 HTTP로 실행합니다. Cloudflare Tunnel의 **Published application**에 SSH 도메인(예: `ssh.example.net`)을 만들고 서비스는 `ssh://localhost:22`로 지정합니다. 같은 도메인을 Cloudflare Access의 self-hosted 앱으로 보호하고 허용할 사용자만 등록합니다. [Cloudflare SSH 설정](https://developers.cloudflare.com/cloudflare-one/networks/connectors/cloudflare-tunnel/use-cases/ssh/ssh-cloudflared-authentication/)
2. 서버의 SSH에서 일반 사용자 계정에 비밀번호 인증을 허용합니다. 해당 계정에 `AuthenticationMethods password`와 `PasswordAuthentication yes`를 적용하면 서버도 비밀번호를 요구합니다. 모니터링은 SSH 로컬 포워딩이 필요하므로 `AllowTcpForwarding local`과 `PermitOpen 127.0.0.1:8787`을 해당 계정에 적용할 수 있습니다. 변경 전 `sudo sshd -t`로 확인합니다.
3. Mac에서 `cloudflared`를 설치합니다. Homebrew에서는 `brew install cloudflared`를 실행합니다.
4. 맥 앱에서 **서버 추가 → 연결 방식 → Cloudflare Tunnel**을 고르고 SSH 도메인, 서버 계정 이름, Go 에이전트 토큰을 입력합니다. Mac 로컬 포트는 서버마다 하나씩 지정합니다.
5. **터널 열기**를 눌러 Cloudflare Access 로그인 화면이 열리면 인증하고, macOS 터미널에 서버 계정 **SSH 비밀번호**를 입력합니다. 연결 메시지가 보이면 앱에서 **연결 테스트 → 추가**를 누릅니다. 모니터링 중에는 그 터미널 창을 열어 둡니다. 다시 열려면 앱 상단의 구름 아이콘을 누릅니다.

호스트 터미널은 앱 상단에서, 컨테이너 셸은 Docker 목록이나 상세 화면에서 엽니다. 새 세션마다 SSH 비밀번호를 입력합니다. 컨테이너는 실행 중이어야 하며 서버의 SSH 사용자가 `docker exec`를 실행할 권한이 필요합니다. VM이나 LXC별로 접근하려면 해당 게스트의 SSH 경로와 에이전트를 별도 서버로 등록합니다.

## 5. macOS 앱 빌드와 등록

macOS에서 다음 명령을 실행합니다.

```sh
cd apps/desktop
npm ci
npm run tauri build
```

생성된 `.app`/`.dmg`를 실행하고 서버 추가 창에서 다음 정보를 입력합니다.

- 이름: `G10` 등 식별하기 쉬운 이름
- 주소: LAN의 직접 HTTPS 주소(예: `https://server.home.arpa:8787`) 또는 Tailscale Serve HTTPS 주소
- 포트: HTTP 직결 연결에만 사용. HTTPS 기본 포트는 443
- 토큰: `/etc/home-server-monitor/agent.env`에 저장한 값
- 터미널 (SSH) 사용자 · 포트: 서버 터미널과 재시동을 쓸 때만 입력합니다(비워 두면 터미널 · 재시동 기능만 꺼짐). 자세한 준비는 [7. 터미널과 서버 전원](#7-터미널과-서버-전원-ssh)을 참고하세요.

- 링크 주소(선택): 설정 → 서버 → ‘Docker 링크’. Docker 화면에서 컨테이너의 웹 포트를 누르면 이 주소로 브라우저가 열립니다. 비워 두면 **Tailscale 주소가 기본**입니다(서버 주소나 SSH 호스트가 `*.ts.net` · `100.x` 주소일 때). 이 Mac에서 Tailscale이 켜져 있어야 접속됩니다.

macOS 알림은 처음 알림을 보낼 때 시스템 권한을 요청합니다. 토큰은 이 Mac의 Keychain에 저장됩니다.

컨테이너 링크가 Tailscale로 열리려면 컨테이너 포트가 서버의 Tailscale 주소에서 접속 가능해야 합니다. Docker는 `-p 8080:80`처럼 게시하면 모든 주소(0.0.0.0)에 열므로 Tailscale 주소로도 접속됩니다. `-p 127.0.0.1:8080:80`으로 게시한 포트는 서버 안에서만 열려 있어 앱이 링크를 만들지 않으며, Tailscale 주소에만 열고 싶다면 `-p 100.x.y.z:8080:80`처럼 서버의 Tailscale IP에 묶어 게시하세요(앱은 그 IP로 링크를 만듭니다). 호스트 네트워크(`--network host`) 컨테이너는 포트 매핑을 알 수 없어 링크를 만들지 못합니다.

## 6. 컨테이너 제어 (선택)

기본은 꺼짐(읽기 전용)입니다. Docker 화면에서 컨테이너를 시작·종료·재시작하려면 **프록시와 에이전트 양쪽**을 모두 켜야 합니다. 먼저 컨테이너 제어와 포트 표시를 지원하는 새 실행 파일 두 개를 `/usr/local/bin/`에 복사하세요.

```sh
# 1) Docker 프록시: start · stop · restart POST만 추가로 전달합니다.
sudo systemctl edit home-server-monitor-docker-proxy.service
#    열린 편집기에 다음 두 줄을 넣고 저장합니다.
#    [Service]
#    Environment=HSM_DOCKER_PROXY_ALLOW_CONTROL=true

# 2) 에이전트: /etc/home-server-monitor/agent.env 끝에 한 줄을 추가합니다.
echo 'HSM_DOCKER_CONTROL=true' | sudo tee -a /etc/home-server-monitor/agent.env

# 3) 두 서비스를 다시 시작합니다.
sudo systemctl restart home-server-monitor-docker-proxy.service home-server-monitor-agent.service
```

- 허용되는 것은 컨테이너 시작 · 종료 · 재시작뿐이며, 삭제 · 생성 · exec · 이미지 작업은 어느 설정에서도 허용하지 않습니다.
- 켜면 에이전트 토큰을 가진 사람이 서비스를 멈출 수 있습니다. 토큰을 안전하게 관리하고 Tailscale ACL로 접속 범위를 제한하세요. 에이전트는 현재 목록에 있는 컨테이너에만 요청하고, 컨테이너별 동시 작업 1건과 분당 30회 제한을 둡니다.
- 앱의 Docker 화면에 `docker.controlEnabled`가 `true`로 오면 행마다 시작 · 종료 · 재시작 단추가 나타납니다. 한쪽만 켜면 단추를 누를 때 어느 쪽이 꺼져 있는지 알려 줍니다.

## 7. 터미널과 서버 전원 (SSH)

터미널 · 재시동 · 전원 끄기는 에이전트를 거치지 않고 **Mac이 서버의 SSH에 직접 접속**합니다(Tailscale을 쓰면 같은 MagicDNS 이름으로 접속됩니다). 서버에는 추가로 설치할 것이 없고, 앱은 SSH 비밀번호를 저장하거나 입력받지 않습니다.

1. Mac에서 서버에 **키로 로그인**할 수 있어야 합니다. 터미널에서 `ssh kim@192.168.0.10`이 비밀번호 없이(또는 ssh-agent로) 들어가지는지 먼저 확인하세요. 앱은 같은 `~/.ssh/config`와 ssh-agent를 씁니다.
2. 앱의 서버 추가 시트 또는 설정 → 서버 → ‘터미널 (SSH)’에 사용자와 포트(기본 22)를 입력합니다. 서버 주소와 SSH 호스트가 다르면 ‘SSH 호스트’를 따로 지정합니다.
3. 처음 접속하는 서버는 호스트 키를 확인해야 합니다. 터미널(Terminal · Ghostty 또는 앱 안의 패널)을 열면 `Are you sure you want to continue connecting` 질문이 터미널 안에 나타나므로 지문을 확인하고 `yes`를 입력하세요. 재시동 · 전원 끄기는 이 확인이 끝난 서버에서만 동작합니다(묻지 않고 실패하며, 앱이 그 이유를 안내합니다).
4. **컨테이너 셸**(`docker exec`)을 쓰려면 SSH 사용자가 `docker` 그룹에 속해야 합니다. 그렇지 않다면 설정 → 서버 → ‘Docker 명령’에 `sudo docker`를 넣으세요(sudo 비밀번호는 터미널 안에서 직접 입력합니다).
5. **재시동 · 전원 끄기**는 서버에 비밀번호 없는 sudo 규칙이 있어야 합니다. 그 명령만 허용하는 규칙을 권장합니다(`command -v systemctl`로 경로를 확인하세요).

```sh
sudo visudo -f /etc/sudoers.d/home-server-monitor-power
# 사용자 이름은 앱에 입력한 SSH 사용자로 바꿉니다.
kim ALL=(root) NOPASSWD: /usr/bin/systemctl reboot, /usr/bin/systemctl poweroff
```

- 실행하는 명령은 설정 → 메뉴 막대 → ‘재시동 · 종료’에서 바꿀 수 있습니다(기본 `sudo -n systemctl reboot`, `sudo -n systemctl poweroff`). 재시동 · 종료 명령어가 들어 있고 셸 문법이 없는 명령만 저장됩니다.
- **컨테이너 포트(구버전 에이전트 한정)**: 6장의 새 에이전트로 업데이트하면 포트가 자동으로 표시됩니다. 업데이트 전에는 Docker 화면의 ‘SSH로 포트 가져오기’(또는 설정 → 서버 → ‘포트를 SSH로 조회’)를 켜면 앱이 같은 SSH 설정으로 읽기 전용 `docker ps`를 실행해 포트를 보여 줍니다. 이를 쓰려면 SSH 사용자가 비밀번호 없이 `docker ps`를 실행할 수 있어야 합니다: `docker` 그룹에 넣거나, ‘Docker 명령’을 `sudo -n docker`로 바꾸고 그 명령만 허용합니다(`command -v docker`로 경로 확인).

```sh
sudo visudo -f /etc/sudoers.d/home-server-monitor-ports
kim ALL=(root) NOPASSWD: /usr/bin/docker ps *
```

- **Docker 명령 입력줄(선택)**: 설정 → 서버 → ‘Docker 명령 허용’을 켜면(또는 Docker 화면 아래 입력줄을 처음 눌러 켜면) 앱이 같은 SSH 설정으로 입력한 `docker` 명령을 서버에서 실행합니다. SSH 사용자는 비밀번호 없이 docker를 실행할 수 있어야 합니다. `docker` 그룹에 넣는 것이 가장 간단하고(그 사용자는 서버를 폭넓게 제어할 수 있으니 주의), ‘Docker 명령’을 `sudo -n docker`로 바꿨다면 sudoers에서 쓸 하위 명령을 허용해야 합니다(모든 명령을 허용하려면 `kim ALL=(root) NOPASSWD: /usr/bin/docker *`). 서버의 `sh`(dash · bash 등 POSIX 셸)와 `kill` · `read`가 필요하고, 에이전트 · Docker 프록시와 무관하게 SSH로만 동작합니다. 읽기 명령은 바로, 변경 명령은 확인 뒤에, 지우거나 실행하는 명령은 확인과 “실행” 입력 뒤에 실행하며 `docker login`은 막혀 있습니다.
- **Docker 정리(컨테이너 · 이미지 · 볼륨 삭제, 선택)**: 설정 → 서버 → ‘Docker 정리 허용’을 켜면(또는 Docker 화면의 정리 단추를 처음 눌러 켜면) 앱이 같은 SSH 설정으로 `docker ps -a` · `docker images` · `docker volume ls` · `docker system df -v`를 한 번에 읽고, 사용자가 고른 항목만 `docker rm` · `docker rmi` · `docker volume rm`으로 지웁니다. SSH 사용자가 비밀번호 없이 이 명령들을 실행할 수 있어야 합니다. `docker` 그룹에 넣는 것이 가장 간단하고, ‘Docker 명령’을 `sudo -n docker`로 바꿨다면 필요한 하위 명령만 허용합니다(`command -v docker`로 경로 확인). 이 기능은 에이전트 · Docker 프록시와 무관하게 SSH로만 동작하며, 에이전트 업데이트가 필요 없습니다.

```sh
sudo visudo -f /etc/sudoers.d/home-server-monitor-cleanup
kim ALL=(root) NOPASSWD: /usr/bin/docker ps *, /usr/bin/docker images *, /usr/bin/docker volume ls *, /usr/bin/docker system df *, /usr/bin/docker rm *, /usr/bin/docker rmi *, /usr/bin/docker volume rm *
```

- **전원 끄기는 서버를 다시 켜는 방법이 앱에 없습니다.** 서버의 전원 버튼을 직접 누르거나 Wake-on-LAN 같은 별도 수단이 필요하며, 앱은 서버가 다시 켜지면 자동으로 다시 연결합니다. 그래서 서버 이름을 입력해야 실행됩니다.
- 터미널은 기본적으로 맥의 Terminal 새 창에서 열립니다. 설정 → 터미널에서 Ghostty 또는 ‘이 앱 안의 패널’로 바꿀 수 있습니다. 앱 안의 패널은 서버를 선택해도 자동으로 열리지 않으며(설정에서 켤 수 있음), 열 때 서버로 SSH 접속이 시작됩니다.

## 환경 변수

| 변수 | 기본값 | 의미 |
| --- | --- | --- |
| `HSM_AUTH_TOKEN` | 필수 | REST API 인증 토큰 |
| `HSM_LISTEN_ADDRESS` | `127.0.0.1:8787` | Gin API 대기 주소 |
| `HSM_TLS_CERT_FILE` | 비어 있음 | 직접 HTTPS를 위한 PEM 인증서 체인 파일 |
| `HSM_TLS_KEY_FILE` | 비어 있음 | 해당 인증서의 PEM 개인 키 파일 |
| `HSM_DATA_DIR` | `~/.local/share/home-server-monitor` | SQLite 데이터 디렉터리 |
| `HSM_DOCKER_HOST` | `unix:///run/home-server-monitor-docker-proxy/docker.sock` | 제한형 Docker 프록시 주소 |
| `HSM_SYSTEM_INTERVAL` | `1s` | 시스템 수집 간격 (`500ms`~`30s`) |
| `HSM_DOCKER_INTERVAL` | `2s` | Docker 수집 간격 (`1s`~`1m`) |
| `HSM_HISTORY_INTERVAL` | `10s` | SQLite 기록 간격 (`5s`~`10m`) |
| `HSM_RETENTION_DAYS` | `7` | 보존 기간 (`1`~`365`일) |
| `HSM_ALLOWED_ORIGINS` | Tauri 기본 목록 | 쉼표 구분 CORS 허용 Origin 목록 |
| `HSM_DOCKER_CONTROL` | `false` | 컨테이너 시작 · 종료 · 재시작 API 허용 (`true`/`false`, 잘못된 값이면 시작 실패) |
| `HSM_DOCKER_PROXY_ALLOW_CONTROL` | `false` | **Docker 프록시 서비스 전용.** 컨테이너 start · stop · restart POST 전달 허용 |

실서버 검증은 Linux 장비와 Docker 데몬에 서비스를 설치한 후 진행해야 합니다. 개발 Mac에서 확인한 Go 빌드는 Ubuntu 시스템 센서나 Docker 소켓의 실동작 검증을 대신하지 않습니다.
