# 여러 서버에 Home Server Monitor 설치하기

Linux 한 대에 공유 웹을 설치하면 서버를 연결하기 전에도 계정을 만들고 팀원을 초대할 수 있습니다. 모니터링할 기기마다 에이전트를 설치해 같은 웹에 추가하세요. 서로 독립된 팀은 각자 웹을 설치해 별개의 계정과 설정을 사용합니다.

| 설치 위치 | 실행할 명령 | 설치 결과 |
| --- | --- | --- |
| 공유 웹을 운영할 기기 | `sudo ./install.sh web` | 웹과 오프라인 설정 검사 |
| 지표를 수집할 각 기기 | `sudo ./install.sh agent` | 시스템 지표 수집 |
| Docker도 확인할 기기 | `sudo ./install.sh agent-docker` | 에이전트와 읽기 전용 Docker 프록시 |

같은 기기에서 웹과 에이전트를 함께 운영할 수도 있습니다. 마지막 두 명령 중 하나를 선택하세요. 각 기기에서 처음 실행할 때만 필요한 역할을 설치합니다. `agent`로 다시 설치해도 이미 추가한 프록시가 제거되지는 않습니다.

## 1. 압축 풀기

systemd를 사용 중인 Ubuntu Server·Desktop, Debian, Proxmox VE 호스트 또는 Linux VM을 대상으로 합니다. VM 안에 에이전트를 설치하면 그 VM의 지표를 확인할 수 있습니다. Proxmox API를 통해 클러스터를 자동 등록하지 않습니다.

`uname -m` 결과가 `x86_64`면 `amd64`, `aarch64` 또는 `arm64`면 `arm64` 파일을 받으세요. 신뢰하는 배포자가 전달한 SHA256SUMS와 해당 압축 파일을 같은 폴더에 둡니다. 아래 명령의 첫 줄에서 기기에 맞는 값을 선택합니다.

```sh
arch=amd64
name=home-server-monitor-linux-$arch
grep -F "./$name.tar.gz" SHA256SUMS | sha256sum -c - &&
  tar -xzf "$name.tar.gz" && cd "$name"
```

검사가 실패하면 설치를 중단하세요. 실행 파일과 화면이 들어 있어 대상 서버에 Go나 Node.js가 필요하지 않습니다. `./start.sh -check`로 압축을 푼 자리에서 검사할 수 있습니다. 이 명령은 현재 셸의 환경을 사용합니다.

## 2. 서버 0대로 공유 웹 시작하기

```sh
sudo ./install.sh web
sudo systemctl start home-server-monitor-web-check
sudo systemctl enable --now home-server-monitor-web
sudo cat /var/lib/home-server-monitor-web/owner-setup.txt
```

설치 도구는 서비스 계정과 파일을 준비하고 systemd 설정을 다시 읽습니다. 서비스는 위의 시작 명령을 내릴 때 실행됩니다. 검사에 실패하면 `sudo journalctl -u home-server-monitor-web-check -n 20`으로 원인을 확인하세요. 검사 범위는 웹 파일, 포트 번호, 주소 형식, 목록과 토큰 설정입니다. 포트 점유 여부, DNS, 인증서, 실제 토큰 일치 여부와 통신은 확인하지 않습니다.

처음에는 웹이 `127.0.0.1:8080`에서만 열립니다. 다른 컴퓨터에서 접속할 때는 그 컴퓨터에서 다음 명령으로 연결한 채 브라우저에서 위 등록 링크를 엽니다. `user@web-host`를 웹 서버의 SSH 계정과 주소로 바꾸세요.

```sh
ssh -N -L 127.0.0.1:8080:127.0.0.1:8080 user@web-host
```

등록 링크는 30분 동안 한 번만 쓸 수 있습니다. 다른 사람에게 전달하지 마세요. 첫 등록 전에 만료됐다면 웹 서비스를 재시작하고 새 링크를 확인하세요. 소유자 등록 후 로그인해 **팀 관리 → 구성원 초대**를 엽니다. 서버가 0대이면 권한 없이 초대할 수 있습니다.

**여러 사람이 외부에서 접속할 때**는 웹과 같은 호스트의 HTTPS 프록시 또는 Cloudflare Tunnel을 `http://127.0.0.1:8080`에 연결합니다. 원래 Host와 Origin을 유지하고 도메인 루트에서 사용하세요. `sudoedit /etc/home-server-monitor-web/web.env`에서 `HSM_WEB_ORIGIN=https://monitor.example.net`을 실제 공개 주소로 바꿉니다. 포트를 바꾸면 프록시의 목적지도 맞추세요. 아래 4절에 따라 검사 후 재시작하고 새 주소에서 초대 링크를 만드세요. 도메인, 인증서, 터널은 별도로 준비합니다.

## 3. 모니터링할 기기 추가하기

각 서버의 CPU에 맞는 압축을 풀고 다음 명령을 실행합니다.

```sh
sudo ./install.sh agent
sudo systemctl enable --now home-server-monitor-agent
```

Docker가 있는 서버에서는 대신 다음을 실행합니다. Docker 그룹이 필요하며 에이전트 계정에 Docker 소켓 권한을 직접 주지 않습니다.

```sh
sudo ./install.sh agent-docker
sudo systemctl enable --now home-server-monitor-docker-proxy home-server-monitor-agent
```

각 서버의 `/etc/home-server-monitor/agent.env`에 고유한 `HSM_AUTH_TOKEN`이 생성됩니다. 이 파일은 관리자만 열 수 있습니다. 필요한 값만 웹 서버의 보호된 설정에 옮기세요. 토큰을 명령줄 인수, 서버 목록 JSON, 브라우저 또는 배포 파일에 넣지 마세요.

- 웹과 같은 기기라면 기본 주소 `http://127.0.0.1:8787`을 그대로 사용합니다.
- 별도 기기라면 해당 기기의 HTTPS 프록시를 로컬 에이전트에 연결하거나, `agent.env`에 `HSM_LISTEN_ADDRESS`와 `HSM_TLS_CERT_FILE`, `HSM_TLS_KEY_FILE`을 함께 설정합니다. 인증서에 맞는 호스트 이름을 사용하고 웹 서버에서 인증서 발급 기관을 신뢰하도록 설정하세요. 방화벽에서 웹 서버만 접근하도록 제한합니다. 변경 후 `sudo systemctl restart home-server-monitor-agent`를 실행하세요. [인증서와 Docker 설정](deployment.md)

## 4. 웹 서버에 목록 적용하기

웹을 설치한 기기에서 `sudoedit /etc/home-server-monitor-web/servers.json`을 실행합니다. 초기값은 `[]`입니다. 아래 예시는 로컬 한 대와 다른 기기 한 대입니다. 사용하지 않을 항목은 지우고 각 주소를 실제 값으로 바꾸세요.

```json
[
  {"name":"웹 호스트","url":"http://127.0.0.1:8787","tokenEnv":"HSM_AUTH_TOKEN"},
  {"name":"미디어 서버","url":"https://media-agent.example.net","tokenEnv":"HSM_MEDIA_TOKEN"}
]
```

`sudoedit /etc/home-server-monitor-web/web.env`에서 목록의 환경 변수 이름에 맞춰 `HSM_AUTH_TOKEN`과 `HSM_MEDIA_TOKEN`에 해당 기기의 토큰을 각각 넣으세요. 각 줄은 `이름=값` 형식입니다. 실제 값을 넣은 줄에는 앞에 `#`을 붙이지 마세요.

```sh
sudo systemctl start home-server-monitor-web-check &&
  sudo systemctl restart home-server-monitor-web
```

설정 검사에 실패하면 위 명령은 실행 중인 웹을 재시작하지 않습니다. 성공하면 소유자로 로그인해 서버별 지표를 확인하세요. **팀 관리 → 권한 관리**에서 필요한 사람에게만 새 서버의 조회 또는 운영 권한을 부여합니다. 권한은 주소를 기준으로 유지됩니다. 같은 주소를 다른 기기에 재사용할 때는 먼저 기존 권한을 회수하세요. [공유와 권한 안내](web-sharing.md)

## 5. 업데이트와 복구

- 업데이트 전 해당 서비스를 멈추고 웹의 `/etc/home-server-monitor-web`과 `/var/lib/home-server-monitor-web`, 에이전트의 `/etc/home-server-monitor`과 `/var/lib/home-server-monitor`를 권한까지 보존해 안전한 위치에 백업합니다.
- 새 압축을 풀어 같은 역할로 설치합니다. 설정과 데이터는 유지됩니다. 수정된 서비스 유닛은 덮어쓰지 않으므로 차이 안내가 나오면 새 파일과 비교하세요. 유닛을 변경하면 `sudo systemctl daemon-reload`를 실행합니다.
- 웹은 4절에 따라 검사 후 재시작합니다. 에이전트와 선택한 Docker 프록시도 재시작합니다. `enable --now`만으로 이미 실행 중인 프로세스가 교체되지는 않습니다.
- 복구 시 서비스를 멈추고 기존 배포본을 다시 설치한 뒤 같은 버전의 설정과 데이터 백업을 복원하세요. 한 계정 데이터 폴더는 웹 프로세스 한 개만 사용합니다. 독립된 새 설치에 기존 계정 DB나 토큰을 복제하지 마세요.
