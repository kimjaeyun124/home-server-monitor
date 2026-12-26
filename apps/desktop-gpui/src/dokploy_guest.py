"""선택한 게스트에서만 실행한다. API 키와 원본 응답을 파일이나 인수에 넣지 않는다."""
import http.client
import json
import re
import sys
import urllib.parse

LIMIT = 4 * 1024 * 1024
TYPES = {
    "application": ("applications", "applicationId", "applicationStatus", "deployment.all"),
    "compose": ("compose", "composeId", "composeStatus", "deployment.allByCompose"),
}


class Failure(Exception):
    pass


def require(ok, code="invalid"):
    if not ok:
        raise Failure(code)


def text(value, limit=160):
    require(isinstance(value, str) and 0 < len(value) <= limit)
    require(all(c.isprintable() for c in value))
    return value


def identifier(value):
    require(isinstance(value, str) and re.fullmatch(r"[A-Za-z0-9_-]{1,128}", value))
    return value


def unique(rows, key):
    require(isinstance(rows, list))
    seen = set()
    for item in rows:
        require(isinstance(item, dict))
        value = identifier(item.get(key))
        require(value not in seen)
        seen.add(value)
        yield item


class Dokploy:
    def __init__(self, port, key):
        require(type(port) is int and 0 < port <= 65535)
        require(isinstance(key, str) and re.fullmatch(r"[!-~]{1,768}", key))
        self.port = port
        self.headers = {"x-api-key": key, "Accept": "application/json",
                        "Content-Type": "application/json"}

    def api(self, method, query=None, body=None):
        # http.client는 환경 프록시, 리디렉션, POST 재전송을 사용하지 않는다.
        conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=9)
        path = "/api/" + method
        if query:
            path += "?" + urllib.parse.urlencode(query)
        try:
            if body is None:
                conn.request("GET", path, headers=self.headers)
            else:
                conn.request("POST", path, json.dumps(body).encode(), self.headers)
            response = conn.getresponse()
            if response.status == 401:
                raise Failure("key")
            if response.status == 403:
                raise Failure("denied")
            if response.status == 404:
                raise Failure("missing")
            if response.status == 429:
                raise Failure("limited")
            require(200 <= response.status < 300, "unconfirmed" if body else "http")
            length = response.length
            raw = response.read(LIMIT + 1)
            require(len(raw) <= LIMIT, "unconfirmed" if body else "large")
            # 자체 설치 버전은 큐에 넣은 뒤 반환값이 없기도 한다. 잘린 응답은 제외한다.
            if body and method == "application.redeploy" and not raw and (
                    response.status == 204 or length == 0 or response.chunked):
                return None
            parsed = json.loads(raw)
            require(not (isinstance(parsed, dict) and (
                parsed.get("error") or parsed.get("success") is False)),
                    "unconfirmed" if body else "invalid")
            return parsed
        except (ValueError, OSError, http.client.HTTPException):
            raise Failure("unconfirmed" if body else "connection") from None
        finally:
            conn.close()

    def projects(self):
        projects = []
        service_ids = set()
        for p in unique(self.api("project.all"), "projectId"):
            project = {"id": p["projectId"], "name": text(p["name"]), "environments": []}
            # 환경 도입 이전 형식은 프로젝트에 서비스를 직접 포함한다.
            legacy = "environments" not in p
            if legacy:
                require("applications" in p or "compose" in p)
            environments = [p] if legacy else unique(p["environments"], "environmentId")
            for e in environments:
                env = {"id": "" if legacy else e["environmentId"],
                       "name": "기본" if legacy else text(e["name"]), "services": []}
                for kind, (group, key, status, _) in TYPES.items():
                    for service in unique(e.get(group, []), key):
                        sid = service[key]
                        require((kind, sid) not in service_ids)
                        service_ids.add((kind, sid))
                        env["services"].append({
                            "id": sid, "kind": kind, "name": text(service["name"]),
                            "status": text(service.get(status) or "unknown", 32)
                        })
                project["environments"].append(env)
            projects.append(project)
        return projects

    def detail(self, target, projects):
        kind = target["kind"]
        require(kind in TYPES)
        _, key, status, endpoint = TYPES[kind]
        sid = identifier(target["id"])
        matches = [s for p in projects if (p["id"], p["name"]) == (target["project_id"], target["project"])
                   for e in p["environments"] if (e["id"], e["name"]) == (target["environment_id"], target["environment"])
                   for s in e["services"] if (s["kind"], s["id"], s["name"]) == (kind, sid, target["name"])]
        require(len(matches) == 1, "changed")
        query = {key: sid}
        history = []
        for job in unique(self.api(endpoint, query), "deploymentId"):
            require(job.get(key) == sid, "changed")
            title = job.get("title") or ""
            require(isinstance(title, str))
            history.append({
                "id": job["deploymentId"], "status": text(job.get("status") or "unknown", 32),
                "title": " ".join(title.split())[:160],
                "created": text(job["createdAt"], 64),
                "started": text(job["startedAt"], 64) if job.get("startedAt") else None,
                "finished": text(job["finishedAt"], 64) if job.get("finishedAt") else None,
            })
        history.sort(key=lambda x: x["created"], reverse=True)
        # .one은 환경 변수와 인증 정보도 반환하므로 허용한 필드만 추린다.
        info = self.api(kind + ".one", query)
        require(info[key] == sid and info["name"] == target["name"], "changed")
        if target["environment_id"]:
            require(info.get("environmentId") == target["environment_id"], "changed")
            env = info.get("environment") or {}
            if "projectId" in env:
                require(env["projectId"] == target["project_id"], "changed")
        else:
            require(info.get("projectId") == target["project_id"], "changed")
        require(matches[0]["status"] == info.get(status), "changed")
        local = "serverId" in info and info["serverId"] is None and info.get("buildServerId") is None
        revision = {
            "app_name": text(info["appName"]), "created": text(info["createdAt"], 64),
            "status": matches[0]["status"], "local": local,
            "latest": history[0]["id"] if history else None,
            "in_progress": any(d["status"] in ("running", "queued", "pending") for d in history),
        }
        return {"revision": revision, "history": history[:20], "total": len(history)}

    def run(self, request):
        projects = self.projects()
        if request["op"] == "list":
            return {"result": "catalog", "projects": projects}
        target = request["target"]
        detail = self.detail(target, projects)
        if request["op"] == "read":
            return {"result": "detail", "projects": projects, "detail": detail}
        require(request["op"] == "change")
        revision = detail["revision"]
        require(revision == request["revision"], "changed")
        require(revision["local"] and not revision["in_progress"], "blocked")
        action = request["action"]
        states = {"start": ("idle",), "stop": ("done", "error"),
                  "redeploy": ("idle", "done", "error")}
        require(action in states and revision["status"] in states[action], "blocked")
        kind = target["kind"]
        key = TYPES[kind][1]
        # 긴 조회 도중 Mac의 대상이 바뀌거나 창이 닫히면 여기서 중단한다.
        print("CONFIRM", flush=True)
        require(sys.stdin.buffer.readline(16) == b"OK\n", "changed")
        result = self.api(kind + "." + action, body={key: target["id"]})
        no_return = kind == "application" and action == "redeploy" and result is None
        require(no_return or result is True or (
            isinstance(result, dict) and result.get(key) == target["id"]),
                "unconfirmed")
        return {"result": "accepted"}


def main():
    print("HSM-DOKPLOY/1", flush=True)
    try:
        payload = json.loads(sys.stdin.buffer.readline(32768))
        api = Dokploy(payload["port"], payload["key"])
        result = json.dumps(api.run(payload["request"]), ensure_ascii=True)
        # 키를 이름이나 제목 등에 그대로 반사하는 응답도 화면에 전달하지 않는다.
        if len(payload["key"]) >= 8:
            require(json.dumps(payload["key"])[1:-1] not in result)
        require(len(result) <= LIMIT, "large")
        print(result)
    except Failure as error:
        print(json.dumps({"result": "error", "code": str(error)}))
    except Exception:
        # 예외와 HTTP 본문은 원격 서버 정보와 비밀 값을 포함할 수 있다.
        print('{"result":"error","code":"invalid"}')


if __name__ == "__main__":
    main()
