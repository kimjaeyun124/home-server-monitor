#!/bin/bash
# Docker 명령 입력줄의 서버 쪽 경로를 실제 ssh로 확인합니다(수동 실행).
# 실제 /usr/bin/ssh → 임시 loopback sshd(127.0.0.1:22722, 임시 키 · 임시 ssh-agent) → 로그인 셸 → 감시 스크립트 → 가짜 docker
# ~/.ssh/known_hosts에 임시 항목을 더했다가 끝나면 백업에서 복원하고 체크섬을 확인합니다. 실제 서버 · Tailscale에는 접속하지 않습니다.
# 사용: apps/desktop/tests/e2e-console-ssh.sh   (Rust 시험 e2e_real_ssh_loopback을 --ignored로 실행합니다)
set -u
D=$(mktemp -d "${TMPDIR:-/tmp}/hsm-e2e.XXXXXX"); chmod 700 "$D"
KH="$HOME/.ssh/known_hosts"
KH_EXISTED=0; [ -f "$KH" ] && KH_EXISTED=1
[ "$KH_EXISTED" = 1 ] && { cp -p "$KH" "$D/known_hosts.bak"; shasum -a 256 "$KH" | cut -d' ' -f1 > "$D/known_hosts.sha"; }
cleanup() {
  [ -f "$D/sshd.pid" ] && kill "$(cat "$D/sshd.pid")" 2>/dev/null
  [ -n "${SSH_AGENT_PID:-}" ] && kill "$SSH_AGENT_PID" 2>/dev/null
  if [ "$KH_EXISTED" = 1 ]; then
    cp -p "$D/known_hosts.bak" "$KH"
    [ "$(shasum -a 256 "$KH" | cut -d' ' -f1)" = "$(cat "$D/known_hosts.sha")" ] && echo "known_hosts 복원 확인(체크섬 일치)" || echo "!! known_hosts 체크섬 불일치"
  else
    rm -f "$KH"; echo "known_hosts 는 원래 없었으므로 삭제"
  fi
  rm -rf "$D"; echo "임시 폴더 삭제"
}
trap cleanup EXIT

ssh-keygen -q -t ed25519 -N "" -f "$D/host_key" -C hsm-e2e-host
ssh-keygen -q -t ed25519 -N "" -f "$D/client_key" -C hsm-e2e-client
cp "$D/client_key.pub" "$D/authorized_keys"; chmod 600 "$D/authorized_keys"
cat > "$D/sshd_config" <<CFG
Port 22722
ListenAddress 127.0.0.1
HostKey $D/host_key
PidFile $D/sshd.pid
AuthorizedKeysFile $D/authorized_keys
PasswordAuthentication no
KbdInteractiveAuthentication no
PubkeyAuthentication yes
UsePAM no
StrictModes no
LogLevel ERROR
PermitUserEnvironment no
CFG
/usr/sbin/sshd -D -e -f "$D/sshd_config" > "$D/sshd.log" 2>&1 &
for i in $(seq 1 50); do nc -z 127.0.0.1 22722 2>/dev/null && break; sleep 0.1; done
nc -z 127.0.0.1 22722 || { echo "sshd 시작 실패"; cat "$D/sshd.log"; exit 1; }

eval "$(ssh-agent -a "$D/agent.sock" -s)" > /dev/null
ssh-add -q "$D/client_key"
echo "[127.0.0.1]:22722 $(cut -d' ' -f1,2 "$D/host_key.pub")" >> "$KH"

cat > "$D/fake-docker" <<SCRIPT
#!/bin/sh
case "\$1" in
  ps) echo "CONTAINER ID   NAMES"; echo "abc123         web"; exit 0;;
  args) shift; for a in "\$@"; do printf '[%s]\n' "\$a"; done; exit 0;;
  fail) echo "boom" >&2; exit 3;;
  slow) sleep 2; echo done; exit 0;;
  logs) echo \$\$ > "$D/logs.pid"; i=0; while true; do echo "line \$i"; i=\$((i+1)); sleep 0.3; done;;
esac
SCRIPT
chmod 755 "$D/fake-docker"

echo "== 사전 확인: 실제 ssh로 loopback 접속"
SSH_AUTH_SOCK="$D/agent.sock" ssh -o BatchMode=yes -o ConnectTimeout=5 -T -p 22722 -- "$USER@127.0.0.1" 'echo login-ok; echo "login shell: $0"' 2>&1 | head -5

cd "$(cd "$(dirname "$0")" && pwd)/../src-tauri" && SSH_AUTH_SOCK="$D/agent.sock" HSM_E2E_PORT=22722 HSM_E2E_DOCKER="$D/fake-docker" HSM_E2E_PIDFILE="$D/logs.pid" cargo test --lib e2e_real_ssh_loopback -- --ignored --nocapture 2>&1 | grep -v "^\s*Compiling\|^warning\|Finished\|Running\|^$"
RC=${PIPESTATUS[0]}
echo "cargo exit: $RC"
echo "-- sshd.log --"; cat "$D/sshd.log" | head -10
