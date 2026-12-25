"""G10 전용 cloudflared. 토큰은 SSH 표준 입력과 소유자 전용 파일에서만 사용한다."""
from datetime import datetime, timedelta
import fcntl
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import sys
import uuid

LABEL = "com.homeservermonitor.tunnel"
IMAGE = "cloudflare/cloudflared:latest"


def docker(*args):
    return subprocess.run(["docker", *args], check=True, timeout=150, text=True,
                          capture_output=True, stdin=subprocess.DEVNULL).stdout.strip()


def check_port(request):
    cid, port = request["container"], int(request["port"])
    if not re.fullmatch("[0-9a-f]{64}", cid) or not 1 <= port <= 65535:
        raise ValueError()
    info = json.loads(docker("container", "inspect", cid))[0]
    if info["Id"] != cid or not info["State"]["Running"]:
        raise ValueError()
    ports = info["NetworkSettings"]["Ports"]
    if not any(binding["HostPort"] == str(port) and binding["HostIp"] in ("0.0.0.0", "127.0.0.1")
               for key, bindings in ports.items() if key.endswith("/tcp") for binding in bindings or []):
        raise ValueError()


def owned(name, tid):
    cid = docker("container", "ls", "-aq", "--no-trunc", "--filter", "name=^/" + name + "$")
    if not cid:
        return None
    info = json.loads(docker("container", "inspect", cid))[0]
    if (not re.fullmatch("[0-9a-f]{64}", cid) or info["Id"] != cid or info["Name"] != "/" + name
            or (info["Config"]["Labels"] or {}).get(LABEL) != tid
            or info["Config"]["Image"] != IMAGE or info["HostConfig"]["NetworkMode"] != "host"):
        raise ValueError()
    return info


def manage(req):
    tid, op = req["id"], req["op"]
    if str(uuid.UUID(tid)) != tid:
        raise ValueError()
    name = "hsm-cloudflared-" + tid
    folder = Path.home() / ".home-server-tunnels"
    if op not in ("check", "verify"):
        folder.mkdir(mode=0o700, exist_ok=True)
        meta = folder.lstat()
        if not stat.S_ISDIR(meta.st_mode) or meta.st_uid != os.getuid() or meta.st_mode & 0o077 or "," in str(folder):
            raise ValueError()
        lock = os.open(folder, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    secret = folder / (tid + ".token")
    info = owned(name, tid)
    if op == "install":
        token = req["token"]
        if info or not re.fullmatch(r"[A-Za-z0-9_+/=-]{16,8192}", token):
            raise ValueError()
        fd = os.open(secret, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600)
        with os.fdopen(fd, "w") as stream:
            stream.write(token)
        try:
            docker("run", "--detach", "--name", name, "--label", LABEL + "=" + tid,
                   "--restart", "unless-stopped", "--network", "host", "--read-only",
                   "--user", f"{os.getuid()}:{os.getgid()}", "--cap-drop", "ALL",
                   "--security-opt", "no-new-privileges", "--mount",
                   f"type=bind,src={secret},dst=/run/hsm-token,readonly", IMAGE, "tunnel",
                   "--no-autoupdate", "--metrics", "127.0.0.1:0", "run", "--token-file", "/run/hsm-token")
        except Exception:
            if owned(name, tid) is None:
                secret.unlink(missing_ok=True)
            raise
    elif op == "verify":
        if not info or not info["State"]["Running"]:
            raise ValueError()
        # 다른 호스트의 loopback 서비스로 연결되지 않도록 현재 프로세스의 커넥터 ID를 확인한다.
        started = info["State"]["StartedAt"]
        end = datetime.fromisoformat(started.split(".")[0].rstrip("Z")) + timedelta(seconds=45)
        logs = subprocess.run(["docker", "logs", "--since", started,
                               "--until", end.isoformat() + "Z", "--tail", "500",
                               info["Id"]], check=True, capture_output=True, timeout=10,
                              stdin=subprocess.DEVNULL)
        ids = re.findall(rb"Generated Connector ID:\s*([0-9a-f-]{36})", logs.stdout + logs.stderr)
        if not ids or ids[-1].decode() != req["connector"]:
            raise ValueError()
        check_port(req)
    elif op in ("start", "stop", "restart", "remove"):
        if not info or info["Id"] != req["expected"]:
            raise ValueError()
        if op == "remove":
            if info["State"]["Running"]:
                raise ValueError()
            docker("rm", info["Id"])
            secret.unlink(missing_ok=True)
        else:
            docker(op, info["Id"])
    elif op != "check":
        raise ValueError()
    after = owned(name, tid) if op not in ("check", "verify") else info
    return {"id": after["Id"] if after else "", "state": after["State"]["Status"] if after else "absent"}


if __name__ == "__main__":
    try:
        print(json.dumps(manage(json.load(sys.stdin))))
    except Exception:
        sys.exit(1)
