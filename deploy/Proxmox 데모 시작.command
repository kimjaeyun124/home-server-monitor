#!/bin/sh
set -eu
dir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
app="$dir/Home Server Monitor.app"
server="$dir/proxmox-demo"

if [ ! -x "$server" ] || [ ! -d "$app" ]; then
  echo '시작 파일, proxmox-demo, Home Server Monitor.app을 같은 폴더에 두세요.' >&2
  exit 1
fi
/usr/bin/open -n "$app"
exec "$server"
