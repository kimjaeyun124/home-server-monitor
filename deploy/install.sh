#!/bin/sh
# 압축을 푼 배포본에서 실행합니다. 서비스 시작은 관리자가 설정 확인 후 결정합니다.
set -eu
umask 077
PATH=/usr/sbin:/usr/bin:/sbin:/bin
export PATH
cd "$(dirname -- "$0")"
fail() { echo "$*" >&2; exit 1; }

[ "$#" -eq 1 ] || fail "사용법: ./install.sh web | agent | agent-docker"
role=$1
case "$role" in
    web|agent|agent-docker) ;;
    *) fail "설치 역할은 web, agent, agent-docker 중에서 선택하세요." ;;
esac

# DESTDIR는 일반 사용자가 임시 경로에 파일 배치를 검증할 때만 사용합니다.
root=${DESTDIR:-}
if [ -n "$root" ]; then
    [ "$(id -u)" != 0 ] && [ -d "$root" ] || fail "일반 사용자의 임시 폴더를 지정하세요."
    root=$(CDPATH= cd -- "$root" && pwd -P)
    [ "$root" != / ] || fail "임시 폴더를 확인하세요."
else
    [ "$(uname -s)" = Linux ] && [ -d /run/systemd/system ] || fail "systemd로 실행 중인 Linux가 필요합니다."
    [ "$(id -u)" = 0 ] || fail "sudo ./install.sh $role 로 실행하세요."
    case "$(uname -m)" in
        x86_64) arch=amd64 ;;
        aarch64|arm64) arch=arm64 ;;
        *) fail "지원하지 않는 CPU입니다." ;;
    esac
    [ "$(cat ARCH)" = "$arch" ] || fail "linux-$arch 배포본으로 다시 시도하세요."
    if [ "$role" = agent-docker ]; then
        getent group docker >/dev/null || fail "docker 그룹이 필요합니다. 시스템 지표만 수집하려면 agent를 선택하세요."
    fi
fi

service_user() {
    [ -z "$root" ] || return 0
    getent group "$2" >/dev/null || groupadd --system "$2"
    if ! getent passwd "$1" >/dev/null; then
        useradd --system --no-create-home --shell /usr/sbin/nologin --gid "$2" "$1"
    fi
    [ "$(id -u "$1")" != 0 ] && [ "$(id -gn "$1")" = "$2" ] || fail "기존 서비스 계정을 확인하세요. $1"
}

units=$root/etc/systemd/system
mkdir -p "$units"
copy_unit() {
    unit=home-server-monitor-$1.service
    if [ -e "$units/$unit" ] || [ -L "$units/$unit" ]; then
        cmp -s "deploy/$unit" "$units/$unit" || echo "기존 유닛 유지 · deploy/$unit 과 비교하세요." >&2
    else
        install -m 0644 "deploy/$unit" "$units/$unit"
    fi
}

# 기존 설정을 덮어쓰지 않으며, 생성 도중 중단되어도 불완전한 토큰 파일을 남기지 않습니다.
tmp=
trap 'if [ -n "$tmp" ]; then rm -f "$tmp"; fi' EXIT
trap 'exit 1' INT HUP TERM
install_config() {
    dest=$cfg/$1
    [ ! -L "$dest" ] && { [ ! -e "$dest" ] || [ -f "$dest" ]; } || fail "일반 설정 파일이 필요합니다. $dest"
    if [ ! -f "$dest" ]; then
        tmp=$(mktemp "$cfg/.init.XXXXXXXX")
        case "$1" in
            web.env) cat deploy/web.env.example > "$tmp" ;;
            servers.json) printf '[]\n' > "$tmp" ;;
            agent.env)
                token=$(bin/home-server-monitor-agent -generate-token)
                [ "${#token}" -eq 43 ] || fail "에이전트 토큰 생성에 실패했습니다."
                printf 'HSM_AUTH_TOKEN=%s\n' "$token" > "$tmp"
                sed '/^HSM_AUTH_TOKEN=/d' deploy/agent.env.example >> "$tmp"
                unset token ;;
        esac
        ln "$tmp" "$dest"
        rm "$tmp"
        tmp=
    fi
    if [ "$1" = servers.json ]; then
        [ -n "$root" ] || chown root:home-server-monitor-web "$dest"
        chmod 0640 "$dest"
    else
        [ -n "$root" ] || chown root:root "$dest"
        chmod 0600 "$dest"
    fi
}

if [ "$role" = web ]; then
    name=home-server-monitor-web
    service_user "$name" "$name"
    cfg=$root/etc/$name
    app=$root/usr/local/lib/$name
    install -d -m 0750 "$cfg"
    [ -n "$root" ] || chown "root:$name" "$cfg"
    install_config web.env
    install_config servers.json
    install -d -m 0755 "$app" "$app/bin" "$app/web" "$app/web/vendor"
    install -m 0755 bin/home-server-monitor-web "$app/bin/"
    install -m 0755 start.sh "$app/"
    install -m 0644 web/team.html web/team.css web/team.js web/console.css "$app/web/"
    install -m 0644 web/vendor/lucide.js web/vendor/LUCIDE-LICENSE "$app/web/vendor/"
    copy_unit web
    copy_unit web-check
else
    name=home-server-monitor
    service_user "$name" "$name"
    cfg=$root/etc/$name
    install -d -m 0750 "$cfg"
    [ -n "$root" ] || chown "root:$name" "$cfg"
    install_config agent.env
    bin=$root/usr/local/bin
    [ -d "$bin" ] || install -d -m 0755 "$bin"
    install -m 0755 bin/home-server-monitor-agent "$bin/"
    copy_unit agent
    if [ "$role" = agent-docker ]; then
        service_user home-server-monitor-proxy "$name"
        install -m 0755 bin/home-server-monitor-docker-proxy "$bin/"
        copy_unit docker-proxy
    fi
fi

if [ -z "$root" ]; then
    systemctl daemon-reload
    echo "설치 완료 · $cfg 설정을 확인한 뒤 README.md에 따라 서비스를 시작하세요."
else
    echo "임시 설치 완료 · $role (서비스와 시스템 계정 변경 없음)"
fi
