#!/bin/sh
# 사용법: ./deploy/package-linux.sh [새 출력 폴더]
set -eu
umask 022
out=${1:-releases/linux}
mkdir -p "$out"
out=$(CDPATH= cd -- "$out" && pwd)
cd "$(dirname -- "$0")/.."
[ ! -e "$out/SHA256SUMS" ] || { echo "새 출력 폴더를 지정하세요." >&2; exit 1; }

work=$(mktemp -d "$out/.build.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
trap 'exit 1' INT HUP TERM
export CGO_ENABLED=0 GOOS=linux COPYFILE_DISABLE=1
export GOAMD64=v1 GOARM64=v8.0

go_root=$(go env GOROOT)
# Homebrew는 라이선스를 libexec 바깥에 설치합니다.
go_license=$go_root/LICENSE
[ -f "$go_license" ] || go_license=$go_root/../LICENSE
grep -q "The Go Authors" "$go_license" || { echo "Go 라이선스 파일을 확인하세요." >&2; exit 1; }

for arch in amd64 arm64; do
    export GOARCH=$arch
    name=home-server-monitor-linux-$arch
    pkg=$work/$name
    mkdir -p "$pkg/bin" "$pkg/deploy" "$pkg/docs" "$pkg/web/vendor" "$pkg/licenses"
    (
        cd agent
        for tool in agent docker-proxy web; do
            go build -mod=readonly -buildvcs=false -trimpath -ldflags='-s -w' \
                -o "$pkg/bin/home-server-monitor-$tool" "./cmd/$tool"
        done
        go list -mod=readonly -deps -f '{{with .Module}}{{if not .Main}}{{.Path}}@{{.Version}} {{.Dir}}{{end}}{{end}}' \
            ./cmd/agent ./cmd/docker-proxy ./cmd/web > "$work/modules"
    )
    cp "$go_license" "$pkg/licenses/Go-LICENSE"
    sort -u "$work/modules" > "$work/sorted"
    while read -r module dir; do
        [ -n "$dir" ] || continue
        dest="$pkg/licenses/$module"
        mkdir -p "$dest"
        find "$dir" -maxdepth 1 -type f \( -iname 'licen[sc]e*' -o -iname 'notice*' -o -iname copying \) \
            -exec cp {} "$dest/" \;
        [ -n "$(ls -A "$dest")" ] || { echo "라이선스 파일을 확인하세요. $module" >&2; exit 1; }
    done < "$work/sorted"

    # 허용한 파일만 묶습니다. 로컬 계정, 접속 정보, 실제 환경 파일은 복사하지 않습니다.
    printf '%s\n' "$arch" > "$pkg/ARCH"
    sed -e 's|(web-sharing.md)|(docs/web-sharing.md)|g' -e 's|(deployment.md)|(docs/deployment.md)|g' docs/linux-distribution.md > "$pkg/README.md"
    cp docs/web-sharing.md docs/deployment.md "$pkg/docs/"
    cp deploy/install.sh "$pkg/"
    cp deploy/start-web.sh "$pkg/start.sh"
    chmod 0755 "$pkg/start.sh" "$pkg/install.sh"
    cp deploy/agent.env.example deploy/web.env.example deploy/web-servers.example.json \
        deploy/home-server-monitor-agent.service deploy/home-server-monitor-docker-proxy.service \
        deploy/home-server-monitor-web.service deploy/home-server-monitor-web-check.service "$pkg/deploy/"
    cp apps/web/team.html apps/web/team.css apps/web/team.js apps/web/console.css "$pkg/web/"
    cp apps/web/vendor/lucide.js apps/web/vendor/LUCIDE-LICENSE "$pkg/web/vendor/"
    tar -C "$work" -czf "$work/$name.tar.gz" "$name"
done

(
    cd "$work"
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum ./*.tar.gz > SHA256SUMS
    else
        shasum -a 256 ./*.tar.gz > SHA256SUMS
    fi
    mv ./*.tar.gz SHA256SUMS "$out/"
)
echo "Linux 배포본과 SHA256SUMS 생성 완료 · $out"
