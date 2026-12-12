#!/bin/sh
# 직접 만든 배포본을 일반 사용자로 검사합니다. 실제 시스템 경로, 계정, 서비스는 건드리지 않습니다.
set -eu
[ "$(id -u)" != 0 ] || { echo "일반 사용자로 실행하세요." >&2; exit 1; }
out=$(CDPATH= cd -- "${1:-releases/linux}" && pwd)
cd "$(dirname -- "$0")/.."
work=$(mktemp -d "${TMPDIR:-/tmp}/hsm-verify.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
trap 'exit 1' INT HUP TERM
(
    cd "$out"
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum -c SHA256SUMS
    else
        shasum -a 256 -c SHA256SUMS
    fi
)

host=$(go env GOHOSTOS)-$(go env GOHOSTARCH)
for arch in amd64 arm64; do
    name=home-server-monitor-linux-$arch
    tar -xzf "$out/$name.tar.gz" -C "$work"
    pkg=$work/$name
    [ "$(cat "$pkg/ARCH")" = "$arch" ]
    [ -s "$pkg/licenses/Go-LICENSE" ] && [ -s "$pkg/web/vendor/LUCIDE-LICENSE" ] || exit 1
    if find "$pkg" \( -name '*.env' -o -name 'servers.json' -o -name '*.sqlite3*' -o -name 'owner-setup.txt' \) | grep -q .; then
        echo "배포본에 로컬 설정 또는 데이터가 포함되었습니다." >&2
        exit 1
    fi
    for tool in web agent docker-proxy; do
        binary=$pkg/bin/home-server-monitor-$tool
        [ -x "$binary" ]
        go version -m "$binary" > "$work/metadata"
        grep -q "GOARCH=$arch$" "$work/metadata"
        grep -q "GOOS=linux$" "$work/metadata"
        grep -q "CGO_ENABLED=0$" "$work/metadata"
    done
    if [ "$host" != "linux-$arch" ]; then
        echo "linux-$arch 메타데이터 검사 완료 · 임시 설치 실행에는 $host 빌드를 사용합니다."
        for tool in web agent; do
            (cd agent && CGO_ENABLED=0 GOOS=$(go env GOHOSTOS) GOARCH=$(go env GOHOSTARCH) \
                go build -mod=readonly -trimpath -o "$pkg/bin/home-server-monitor-$tool" "./cmd/$tool")
        done
    fi
    web="$work/web $arch"
    a="$work/agent A $arch"
    b="$work/agent B $arch"
    mkdir "$web" "$a" "$b"
    DESTDIR="$web" "$pkg/install.sh" web
    DESTDIR="$a" "$pkg/install.sh" agent
    DESTDIR="$b" "$pkg/install.sh" agent-docker
    [ ! -e "$web/etc/home-server-monitor/agent.env" ]
    [ ! -e "$a/usr/local/bin/home-server-monitor-docker-proxy" ]
    [ -x "$b/usr/local/bin/home-server-monitor-docker-proxy" ]
    agent_env=etc/home-server-monitor/agent.env
    grep -Eq '^HSM_AUTH_TOKEN=[a-zA-Z0-9_-]{43}$' "$a/$agent_env"
    grep -Eq '^HSM_AUTH_TOKEN=[a-zA-Z0-9_-]{43}$' "$b/$agent_env"
    if cmp -s "$a/$agent_env" "$b/$agent_env"; then
        echo "독립 설치에서 토큰 중복" >&2
        exit 1
    fi
    cfg=$web/etc/home-server-monitor-web
    app=$web/usr/local/lib/home-server-monitor-web
    check() {
        "$app/start.sh" -check -data "$work/no-state" -servers "$cfg/servers.json" "$@"
    }
    check
    if check -port 65536 2>/dev/null || check -origin http://example.test 2>/dev/null; then exit 1; fi
    cp "$pkg/deploy/web-servers.example.json" "$cfg/servers.json"
    unset HSM_AUTH_TOKEN HSM_MEDIA_TOKEN
    if check 2>/dev/null; then exit 1; fi
    HSM_AUTH_TOKEN=$(sed -n 's/^HSM_AUTH_TOKEN=//p' "$a/$agent_env")
    HSM_MEDIA_TOKEN=$(sed -n 's/^HSM_AUTH_TOKEN=//p' "$b/$agent_env")
    export HSM_AUTH_TOKEN HSM_MEDIA_TOKEN
    check -origin https://monitor.example.test
    [ ! -e "$work/no-state" ]
    printf '\nHSM_WEB_ORIGIN=https://monitor.example.test\n' >> "$cfg/web.env"
    cp "$cfg/web.env" "$work/saved.env"
    cp "$a/$agent_env" "$work/agent.env"
    DESTDIR="$a" "$pkg/install.sh" agent
    DESTDIR="$web" "$pkg/install.sh" web
    cmp "$work/agent.env" "$a/$agent_env"
    cmp "$work/saved.env" "$cfg/web.env"
    cmp "$pkg/deploy/web-servers.example.json" "$cfg/servers.json"
    rm "$app/web/team.js"
    if check 2>/dev/null; then exit 1; fi
done
echo "배포 파일, 역할별 임시 설치, 오프라인 검사, 설정 보존 검증 완료"
