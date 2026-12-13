#!/usr/bin/env bash
# GitHub 임시 실행기 안에서만 새 컨테이너를 하나 생성합니다.
set -euo pipefail
[[ ${RUNNER_ENVIRONMENT:-} = github-hosted && ${GITHUB_ACTIONS:-} = true ]]
[[ "$(ps -o comm= -p 1)" = systemd && ! -e /etc/home-server-monitor ]]
[[ -z ${DOCKER_HOST:-} && "$(docker context inspect --format '{{.Endpoints.docker.Host}}')" = unix:///var/run/docker.sock ]]
cd "$RUNNER_TEMP/dist/home-server-monitor-linux-amd64"
tar -C /usr/bin -cf - busybox | docker import - hsm-test:local >/dev/null
id=$(docker run -d --network none --name hsm-ci-check hsm-test:local /busybox sleep 1200)
trap 'sudo systemctl stop home-server-monitor-agent home-server-monitor-docker-proxy || true; docker rm -f "$id" >/dev/null' EXIT
sudo ./install.sh agent-docker
sudo systemctl enable --now home-server-monitor-docker-proxy home-server-monitor-agent
sudo python3 - "$id" <<'PY'
import http.client, json, pathlib, sys, time
token = next(row.split("=",1)[1] for row in pathlib.Path("/etc/home-server-monitor/agent.env").read_text().splitlines() if row.startswith("HSM_AUTH_TOKEN="))
for _ in range(30):
    try:
        conn = http.client.HTTPConnection("127.0.0.1", 8787, timeout=3)
        conn.request("GET", "/api/v1/docker/containers", headers={"Authorization":"Bearer "+token})
        response = conn.getresponse()
        data = json.load(response)
        if response.status == 200 and data.get("available") and any(
            item["id"] == sys.argv[1] and item["state"] == "running" for item in data.get("containers") or []
        ):
            assert data["controlEnabled"] is False
            print("PASS Docker container discovered through read-only proxy, HTTP 200")
            break
    except OSError:
        pass
    time.sleep(2)
else:
    raise SystemExit("Docker container not discovered")
PY
