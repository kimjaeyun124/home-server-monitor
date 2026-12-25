# Cloudflare Tunnel로 서비스 연결하기

Home Server Preview에서 **DNS → 도메인 옆 Tunnel**을 누른다. 선택한 도메인이 속한 계정의 터널이 표시된다. 도메인 목록을 볼 수 있어도 계정의 Tunnel 권한이 추가로 필요할 수 있다.

## 연결 준비

- **DNS → 연결 설정**에서 기존 계정의 권한을 확인한다. 앱의 **조회만**은 변경 요청을 차단한다. **편집 허용**을 선택해도 Cloudflare에서 부여한 권한 범위 안에서만 작업할 수 있다.
- [Cloudflare API 토큰](https://developers.cloudflare.com/fundamentals/api/get-started/create-token/)은 사용할 계정과 도메인으로 한정한다. 도메인 선택에는 Zone → Zone → Read, 레코드에는 Zone → DNS, 터널에는 Account → Cloudflare Tunnel이 필요하다. 조회만 하면 Read, 변경할 항목에는 Edit을 지정한다.
- 로그인 보호에는 Account → Access: Apps and Policies 권한이 필요하다. [Cloudflare Zero Trust](https://developers.cloudflare.com/cloudflare-one/access-controls/)에서 사용할 로그인 방법도 먼저 설정한다. 토큰을 교체할 때만 연결 설정에 새 토큰을 입력한다.

## 연결 순서

1. **Tunnel → 상세 보기**에서 상태, 커넥터 수와 버전, 서비스 경로를 확인한다. 터널이 없다면 **＋ 터널 만들기**로 원격 관리 터널을 만든다. 새 터널의 기본 응답은 404다. 로컬 관리 터널의 경로는 해당 서버의 `config.yml`에서 설정한다.
2. **Access → ＋ 이메일 인증**에서 사용할 호스트와 허용할 이메일 주소를 쉼표로 구분해 등록한다. 이 호스트만 사용하는 전용 앱과 허용 정책이 생성된다. 외부에서 만든 앱이나 공유 정책은 Cloudflare 콘솔에서 관리한다.
3. 연결할 서버에 커넥터가 있는지 확인한다. G10에 설치하려면 원격 관리 터널의 **G10 전용 커넥터 → 상태 조회 → 설치**에서 대상을 확인한다. 해당 터널의 기존 경로도 G10에 전달될 수 있으므로 전용 터널 사용을 권장한다.
4. **서비스 연결**에서 아래 대상 중 하나를 고르고 호스트 이름을 입력한다. 예를 들어 `example.test`에서 `app`을 입력하면 `app.example.test`가 된다. 루트는 `@`다.
5. 기본값인 **Access 인증 필수**로 정책과 호스트가 일치하는지 확인한 뒤 적용한다. **인터넷 공개**를 선택하면 로그인 보호를 확인하지 않고 연결하므로 외부에 공개할 서비스에만 사용한다. 적용하면 터널 경로와 프록시 CNAME이 생성된다.

| 대상 | 입력 및 확인 사항 |
| --- | --- |
| 직접 입력 | 커넥터에서 접근 가능한 HTTP 또는 HTTPS 주소를 입력한다. 예시는 `http://127.0.0.1:8080`이다. 경로, 쿼리, 인증 정보는 제외한다. |
| Docker | G10에서 실행 중인 컨테이너의 게시된 TCP 포트를 선택한다. Docker 상세 화면에서도 시작할 수 있다. G10 전용 커넥터 하나가 정상이어야 하며 컨테이너와 포트, 커넥터 ID를 다시 확인한다. |
| Proxmox 연결 | 신뢰할 수 있는 HTTPS 주소, `user@realm!token` 형식의 토큰 ID와 읽기 전용 비밀 값을 입력한다. 실행 중인 VM 또는 LXC의 IP와 서비스 포트를 선택한다. VM의 주소 조회에는 게스트 에이전트가 필요하다. 토큰은 창을 닫거나 연결을 해제하면 폐기한다. 게스트 제어 명령은 보내지 않는다. |

대상 IP는 터널 커넥터에서 접근할 수 있어야 한다. 게스트의 IP가 이후에 바뀌면 경로를 편집해 갱신한다.

## 운영과 복구

- 터널 화면을 보는 동안 목록이나 상세 정보를 1분마다 다시 조회한다. 설정 변경을 자동으로 재실행하지 않는다.
- 기존 경로와 다른 DNS 레코드가 충돌하거나 확인 중 설정이 바뀌면 작업을 중단한다. 경로와 DNS는 별도 요청이다. 응답이 끊기면 원격 상태를 먼저 조회한다. 경로만 남고 CNAME이 없을 때는 **DNS 복구**를 사용한다.
- 경로를 삭제하면 일치하는 프록시 CNAME을 먼저 제거한다. Access 정책은 별도로 남는다. 로그인 보호를 삭제하기 전에 와일드카드 등 다른 공개 경로가 없는지 확인한다.
- G10은 기존 SSH 연결 정보와 Python 3, Docker를 사용한다. 설치 시 `cloudflare/cloudflared:latest`를 호스트 네트워크로 실행한다. 터널 토큰은 G10 사용자 전용 `~/.home-server-tunnels/<터널 ID>.token`에 저장하고 읽기 전용으로 연결한다. 터널별 전용 컨테이너만 시작, 중지, 재시작할 수 있다.
- 철거할 때는 서비스 경로, 전용 커넥터 중지 및 제거, 터널 삭제 순서로 진행한다. 커넥터 제거 시 전용 토큰 파일도 제거한다. 터널 삭제는 커넥터가 없고 기본 404 설정만 남은 비활성 원격 터널에서 가능하다. 다른 도메인이나 사설 경로의 사용 여부도 확인한다.

[Cloudflare 원격 터널 문서](https://developers.cloudflare.com/cloudflare-one/networks/connectors/cloudflare-tunnel/get-started/create-remote-tunnel-api/) · [Access 정책 API](https://developers.cloudflare.com/api/zero-trust/access/policies/methods/create/) · [Proxmox 권한 관리](https://github.com/proxmox/pve-docs/blob/master/pveum.adoc)
