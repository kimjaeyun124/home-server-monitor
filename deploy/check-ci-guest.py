"""일회용 CI 게스트 전용. 두 번째 부팅에서는 서비스 시작 명령을 실행하지 않습니다."""
import hashlib
import http.client
import json
import os
from pathlib import Path
import secrets
import signal
import subprocess
import time
import traceback


WEB = "home-server-monitor-web"
AGENT = "home-server-monitor-agent"
PROXY = "home-server-monitor-docker-proxy"
CHECK = WEB + "-check"
CFG = Path("/etc/home-server-monitor-web")
SERVERS = CFG / "servers.json"
ENV = CFG / "web.env"
AGENT_ENV = Path("/etc/home-server-monitor/agent.env")
DATA = Path("/var/lib/home-server-monitor-web")
STATE = Path("/root/hsm-test-state.json")
ORIGIN = "http://127.0.0.1:18090"
BOOT = Path("/proc/sys/kernel/random/boot_id").read_text().strip()


def report(msg):
    print("HSM-TEST", msg, flush=True)
    os.fsync(1)


def run(*cmd):
    if cmd[0] != "systemctl" or cmd[1] not in ("show", "is-active", "is-enabled"):
        report("STEP " + " ".join(cmd))
    limit = 300 if os.uname().machine == "aarch64" else 90
    return subprocess.check_output(cmd, text=True, stderr=subprocess.STDOUT, timeout=limit).strip()


def ctl(*args):
    return run("systemctl", *args)


def wait_for(fn, seconds=75):
    end = time.monotonic() + seconds
    while True:
        try:
            result = fn()
            if result:
                return result
        except (OSError, subprocess.CalledProcessError, http.client.HTTPException):
            pass
        if time.monotonic() > end:
            raise TimeoutError("readiness")
        time.sleep(1)


def request(path, body=None, cookie="", status=200, agent=False, token="", browser=False):
    client = http.client.HTTPConnection("127.0.0.1", 18787 if agent else 18090, timeout=55)
    # 실제 웹 백엔드는 에이전트로 브라우저의 Origin이나 쿠키를 전달하지 않습니다.
    headers = {}
    if not agent or browser:
        headers = {"Origin": ORIGIN, "Content-Type": "application/json", "X-HSM-Web": "1"}
    if cookie:
        headers["Cookie"] = cookie
    if token:
        headers["Authorization"] = "Bearer " + token
    try:
        client.request("GET" if body is None else "POST", path,
                       None if body is None else json.dumps(body), headers)
        res = client.getresponse()
        raw = res.read()
        assert res.status == status, f"{path} HTTP {res.status} expected {status}"
        if path == "/api/login":
            return res.getheader("Set-Cookie").split(";")[0]
        return json.loads(raw) if path.startswith("/api/") else raw
    finally:
        client.close()


def login(name, state):
    return request("/api/login", {"name": name, "password": state[name]})


def token():
    return next(v.split("=", 1)[1] for v in AGENT_ENV.read_text().splitlines()
                if v.startswith("HSM_AUTH_TOKEN="))


def fingerprint():
    return [hashlib.sha256(f.read_bytes()).hexdigest() for f in (AGENT_ENV, ENV, SERVERS)]


def ready():
    return b"team.js" in request("/")


def inspect_services():
    for unit in (WEB, AGENT, PROXY):
        assert ctl("is-enabled", unit) == "enabled"
        wait_for(lambda: ctl("is-active", unit) == "active")
        pid = int(ctl("show", "-p", "MainPID", "--value", unit))
        assert pid > 1 and Path(f"/proc/{pid}").owner() == ctl("show", "-p", "User", "--value", unit)
        started = ctl("show", "-p", "ActiveEnterTimestampMonotonic", "--value", unit)
        assert int(started) > 0
        report(f"{unit} enabled active pid={pid} since_boot_us={started}")
    assert Path("/run/home-server-monitor-docker-proxy/docker.sock").is_socket()
    for f, mode in [(ENV, 0o600), (SERVERS, 0o640), (AGENT_ENV, 0o600),
                    (DATA, 0o700), (DATA / "accounts.sqlite3", 0o600)]:
        assert f.stat().st_mode & 0o777 == mode, str(f)
    report("PASS service users, config and account file modes")


def check_agent():
    key = token()
    assert len(key) == 43
    request("/api/v1/health", agent=True, status=403, browser=True, token=key)
    request("/api/v1/health", agent=True, status=401)
    host = wait_for(lambda: request("/api/v1/health", agent=True, token=key).get("hostname"))
    data = request("/api/v1/system/snapshot", agent=True, token=key)
    assert data["system"]["hostname"] == host and not data["collectedAt"].startswith("0001")
    assert not data["docker"]["controlEnabled"]
    report("PASS agent health origin 403, unauthenticated 401, authorized 200, live snapshot 200, control off")


def install():
    assert not CFG.exists() and not AGENT_ENV.exists() and not DATA.exists()
    run("./install.sh", "web")
    assert json.loads(SERVERS.read_text()) == []
    ENV.write_text("HSM_WEB_PORT=18090\nHSM_WEB_ORIGIN=\n")
    ctl("start", CHECK)
    assert not (DATA / "accounts.sqlite3").exists()
    ctl("enable", "--now", WEB)
    wait_for(ready)
    link = DATA / "owner-setup.txt"
    assert link.stat().st_mode & 0o777 == 0o600
    state = {"boot": BOOT, "admin": secrets.token_urlsafe(24), "reader": secrets.token_urlsafe(24)}
    request("/api/registration", {"name": "admin", "password": state["admin"],
                                  "code": link.read_text().strip().split("#join=")[1]})
    owner = login("admin", state)
    assert not request("/api/me", cookie=owner)["servers"]
    invite = request("/api/invites", {"name": "reader", "access": {}}, owner)
    request("/api/registration", {"name": "reader", "password": state["reader"],
                                  "code": invite["url"].split("#join=")[1]})
    report("PASS offline check, web-only install, account setup and early invitation")
    run("./install.sh", "agent")
    AGENT_ENV.write_text(AGENT_ENV.read_text().replace("127.0.0.1:8787", "127.0.0.1:18787"))
    ctl("enable", "--now", AGENT)
    wait_for(lambda: request("/api/v1/health", agent=True, token=token())["status"] == "ok")
    check_agent()
    initial_key = token()
    # 게스트에는 Docker 그룹과 프록시만 설치합니다. 실제 엔진 검사는 별도 실행기에서 합니다.
    run("groupadd", "-f", "--system", "docker")
    run("./install.sh", "agent-docker")
    assert initial_key == token()
    ctl("enable", "--now", PROXY)
    ctl("restart", AGENT)
    run("systemd-analyze", "verify", *(name + ".service" for name in (WEB, CHECK, AGENT, PROXY)))
    report("PASS agent install, proxy upgrade, systemd-analyze verify")
    SERVERS.write_text(json.dumps([{"name": "CI", "url": "http://127.0.0.1:18787",
                                    "tokenEnv": "HSM_TEST_LOCAL"}]))
    bad = subprocess.run(["systemctl", "start", CHECK], capture_output=True)
    assert bad.returncode and ready()
    ENV.write_text(ENV.read_text() + "HSM_TEST_LOCAL=" + token() + "\n")
    ctl("start", CHECK)
    ctl("restart", WEB)
    wait_for(ready)
    assert not link.exists()
    reader = login("reader", state)
    me = request("/api/me", cookie=reader)
    assert not me["servers"]
    sid = request("/api/me", cookie=owner)["servers"][0]["id"]
    request(f"/api/servers/{sid}/snapshot", cookie=reader, status=403)
    request(f"/api/members/{me['id']}/access", {"access": {sid: "viewer"}}, owner)
    state.update(sid=sid, fingerprints=fingerprint())
    report("PASS invalid config rejected without downtime, server hidden until granted")
    run("./install.sh", "web")
    run("./install.sh", "agent-docker")
    assert fingerprint() == state["fingerprints"]
    ctl("restart", PROXY, AGENT, WEB)
    wait_for(ready)
    report("PASS reinstall preserved credentials and server list")
    STATE.write_text(json.dumps(state))
    return state


def check_recovery():
    # 모든 부팅 검사가 끝난 뒤 시험 기기에서 생성한 웹 서비스 한 개만 대상으로 합니다.
    pid = int(ctl("show", WEB, "-p", "MainPID", "--value"))
    assert pid > 1 and Path(f"/proc/{pid}").owner() == WEB
    assert Path(f"/proc/{pid}/exe").resolve() == Path("/usr/local/lib") / WEB / "bin" / WEB
    restarts = int(ctl("show", WEB, "-p", "NRestarts", "--value"))
    os.kill(pid, signal.SIGKILL)
    wait_for(lambda: ctl("show", WEB, "-p", "MainPID", "--value") not in ("0", str(pid)) and ready())
    new_pid = int(ctl("show", WEB, "-p", "MainPID", "--value"))
    assert int(ctl("show", WEB, "-p", "NRestarts", "--value")) > restarts
    report(f"PASS automatic recovery after web process failure pid={pid} new_pid={new_pid}")


def main():
    assert Path("/etc/systemd/system/hsm-ci.service").is_file() and os.getenv("INVOCATION_ID")
    assert Path("/proc/1/comm").read_text().strip() == "systemd"
    assert Path.cwd() == Path("/opt/hsm-ci") and os.getuid() == 0 and __debug__
    os.umask(0o077)
    report("starting guest verification")
    boot = 2 if STATE.exists() else 1
    report(f"boot={boot} boot_id={BOOT} arch={os.uname().machine} kernel={os.uname().release} pid1=systemd")
    if boot == 1:
        state = install()
    else:
        state = json.loads(STATE.read_text())
        assert BOOT != state["boot"]
        report("PASS different boot ID, checking services without starting them")
    inspect_services()
    assert fingerprint() == state["fingerprints"]
    wait_for(ready)
    check_agent()
    request("/api/me", status=401)
    for path in ("/servers.json", "/owner-setup.txt", "/accounts.sqlite3", "/web.env"):
        request(path, status=404)
    sid = state["sid"]
    for name in ("admin", "reader"):
        cookie = login(name, state)
        visible = request("/api/me", cookie=cookie)["servers"]
        assert len(visible) == 1 and visible[0]["id"] == sid
        assert visible[0]["role"] == ("owner" if name == "admin" else "viewer")
        data = request(f"/api/servers/{sid}/snapshot", cookie=cookie)
        assert data["system"]["hostname"] and token() not in json.dumps(data)
    request("/api/team", cookie=cookie, status=403)
    request(f"/api/servers/{sid}/containers/0123456789ab/stop", {}, cookie, status=403)
    report("PASS web 200, private files 404, owner/viewer login + snapshot 200, viewer control 403")
    if boot == 2:
        report("PASS automatic startup, configuration and accounts persisted")
        check_recovery()
        STATE.unlink()
    report(f"PASS boot {boot}")


if __name__ == "__main__":
    try:
        main()
    except Exception as exc:
        report(f"FAIL {type(exc).__name__} line={traceback.extract_tb(exc.__traceback__)[-1].lineno}")
        if isinstance(exc, AssertionError):
            report("check failed " + str(exc))
        if isinstance(exc, subprocess.CalledProcessError):
            report("command failed " + " ".join(exc.cmd))
            if exc.cmd[0] in ("systemctl", "systemd-analyze"):
                for line in (exc.output or "").splitlines()[-4:]:
                    if "home-server-monitor" in line and "TOKEN" not in line and "=" not in line:
                        report("service diagnostic " + line[:180])
        for unit in (WEB, AGENT, CHECK, PROXY):
            details = ctl("show", unit, "-p", "ActiveState", "-p", "Result", "-p", "ExecMainStatus")
            report(unit + " " + details.replace("\n", " "))
        raise SystemExit(1)
