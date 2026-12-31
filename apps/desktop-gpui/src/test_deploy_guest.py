"""실제 SSH·Docker·systemd에 접근하지 않고 게스트 배포 흐름을 검사한다."""
import fcntl
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import MagicMock, patch


def source():
    return ('GUEST_HOST = "fixture"\n' + Path(__file__).with_name("deploy_guest.py").read_text()
            + "\n" + Path(__file__).with_name("deploy_g10.py").read_text())


def spec(kind="image"):
    return dict(kind=kind, source={"image": "example/web:edge", "yaml": ""}.get(
        kind, "https://github.com/example/web.git"), file="Dockerfile" if kind == "git" else "compose.yaml",
        branch="main", port=0, internal=8080, env={"TOKEN": "example-sensitive"},
        domain="", https=False, auto=False, yaml=None)


class GuestDeploy(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.home = Path(tmp.name)
        home = patch.dict(os.environ, HOME=tmp.name)
        home.start()
        self.addCleanup(home.stop)
        self.g = {"__name__": "isolated"}
        mask = os.umask(0o077)
        try:
            exec(source(), self.g)
        finally:
            os.umask(mask)
        self.real_run = self.g["run"]
        self.g["run"] = self.run_cmd
        self.call = self.g["handle"]
        self.failure = self.g["Failure"]
        self.base = self.g["PROJECTS"] / "web"
        self.actions = []
        self.rows = []
        self.sha = "b" * 40
        self.fail_up = False
        self.image = "sha256:" + "a" * 64
        self.foreign_volume = False
        self.docker_calls = []
        self.container_id = "c" * 64
        self.network_id = "d" * 64
        self.network_names = []
        self.network_owner = None
        self.network_attached = {}
        self.volume_names = []
        self.volume_owner = None
        self.delete_container_owner = None
        self.delete_container_release = None
        self.delete_image_tags = None
        self.volume_created = "2026-01-01T00:00:00Z"
        self.volume_key = "store"
        self.volume_users = []
        self.image_users = []
        self.source_image_tag = "example/web:edge"
        self.source_image_identity = self.image
        self.source_image_removed = False

    def run_cmd(self, args, title, log=None, *extra, **kw):
        if log is not None:
            log.append(title)
        if args and args[0] == "docker":
            self.docker_calls.append(tuple(args))
        if args[:2] == ["git", "ls-remote"]:
            return self.sha + "\trefs/heads/main"
        if args[:2] == ["git", "clone"]:
            folder = Path(args[-1])
            folder.mkdir()
            if (self.home / "outside").exists():
                (folder / "Dockerfile").symlink_to(self.home / "outside")
            else:
                (folder / "Dockerfile").touch()
            (folder / "compose.yaml").write_text('{"services":{"app":{"image":"example/web:edge"}}}')
        elif args[0] == "git" and "rev-parse" in args:
            return self.sha
        elif args[:2] == ["docker", "ps"]:
            if "-aq" in args:
                if any(item.startswith("volume=") for item in args):
                    return "\n".join(self.volume_users)
                if any(item.startswith("ancestor=") for item in args):
                    return "\n".join(self.image_users)
                return "some-id" if self.rows else ""
            if "--no-trunc" in args:
                lines = []
                for index, (owner, release, _) in enumerate(self.rows):
                    container_id = self.container_id if index == 0 else format(index + 1, "064x")
                    lines.append(json.dumps([
                        container_id, "hsp-web",
                        self.delete_container_owner or owner,
                        self.delete_container_release or release,
                    ]))
                return "\n".join(lines)
            return "\n".join(json.dumps(["hsp-web", *row]) for row in self.rows)
        elif args[1] == "network":
            if args[2] == "ls":
                return "\n".join(self.network_names)
            if args[2] == "inspect":
                fmt = args[args.index("--format") + 1]
                if "{{json .Id}}" in fmt:
                    return json.dumps([
                        self.network_id, "hsp-web", self.network_owner, self.network_attached,
                    ])
                if "io.hsp.owner" in fmt:
                    return self.network_owner or ""
            if args[2] == "rm":
                self.network_names.clear()
                self.network_attached = {}
                return ""
        elif args[1] == "volume":
            if args[2] == "ls":
                if self.foreign_volume:
                    return "hsp-web_store"
                return "\n".join(self.volume_names)
            if args[2] == "inspect":
                if self.foreign_volume:
                    return "not-owned"
                fmt = args[args.index("--format") + 1]
                if "io.hsp.owner" in fmt and "{{json" not in fmt:
                    return self.volume_owner or ""
                return json.dumps([
                    "local", self.volume_created, "hsp-web", self.volume_key,
                    self.volume_owner, None,
                ])
            if args[2] == "rm":
                self.volume_names = [name for name in self.volume_names if name not in args[3:]]
                return ""
        elif args[1] == "image":
            if args[2] == "ls" and "--no-trunc" in args:
                return self.delete_image_tags or ""
            if args[2] == "rm":
                removed_tag = args[-1]
                if removed_tag == self.source_image_tag:
                    self.source_image_removed = True
                self.delete_image_tags = "\n".join(
                    line for line in (self.delete_image_tags or "").splitlines()
                    if line.split(maxsplit=1)[0] != removed_tag
                )
                return ""
            if "{{.Id}}" in args:
                if args[3] == self.source_image_tag:
                    return self.source_image_identity
                tags = dict(row.split() for row in (self.delete_image_tags or "").splitlines())
                return tags.get(args[3], self.image)
            return json.dumps(dict(id=self.image, refs=["test@" + self.image]))
        elif args[1] in ("stop", "rm"):
            if args[1] == "rm":
                self.rows.clear()
                self.network_attached = {}
                self.volume_users.clear()
            return ""
        elif args[1] == "buildx":
            return "Digest: " + self.image
        elif args[1] == "compose":
            if "version" in args:
                return "v2"
            if "config" in args:
                return Path(args[args.index("-f") + 1]).read_text()
            folder = Path(args[args.index("-f") + 1]).parent
            model = self.g["read"](folder / "frozen.json")
            op = args[args.index("-f") + 2]
            self.actions.append((op, folder.name, "--force-recreate" in args))
            if op == "up":
                self.rows = [(v["labels"]["io.hsp.owner"], v["labels"]["io.hsp.release"], "running")
                             for v in model["services"].values()]
                if self.fail_up:
                    self.fail_up = False
                    raise self.failure("기동 확인 실패")
            elif op in ("stop", "start"):
                self.rows = [(o, v, "exited" if op == "stop" else "running") for o, v, _ in self.rows]
            elif op == "down":
                self.rows.clear()
            elif op != "build":
                raise AssertionError(args)
        elif args[0] == "systemctl":
            self.actions.append(tuple(args))
        elif args[1] not in ("pull", "tag"):
            raise AssertionError(args)
        return ""

    def current(self):
        return self.g["active"](self.base)

    def change(self, op, **fields):
        current = self.current()
        report = self.call(dict(op=op, name="web", generation=current["generation"] if current else "",
                                engine=source(), **fields))
        self.assertNotIn("example-sensitive", json.dumps(report))
        return report["projects"][0]

    def delete_project(self, project, **fields):
        current = self.current()
        req = dict(op="delete", name="web", generation=current["generation"] if current else "",
                   last_event=project["history"][0]["id"])
        req.update(fields)
        return self.call(req)

    def configure_delete_resources(self):
        owner = self.rows[0][0] if self.rows else self.g["read"](self.base / "owner.json")
        self.network_names = ["hsp-web_default"]
        self.network_owner = owner
        self.volume_names = ["hsp-web_store"]
        self.volume_owner = owner
        self.volume_users = [self.container_id]
        self.network_attached = {self.container_id: {"name": "hsp-web-app"}}
        for frozen_path in self.base.glob("*/frozen.json"):
            frozen = self.g["read"](frozen_path)
            frozen["volumes"] = {
                self.volume_key: {"labels": {"io.hsp.owner": owner}}
            }
            self.g["write"](frozen_path, frozen)
        current = self.current()
        if current:
            self.delete_image_tags = (f"hsp-web-s0:{current['release']} {self.image}\n"
                                      f"{self.source_image_tag} {self.source_image_identity}")

    def destructive_docker_calls(self):
        return [call for call in self.docker_calls if call[1] in ("stop", "rm") or
                call[1:3] in (("network", "rm"), ("image", "rm"), ("volume", "rm"))]

    def publish_with_proxy(self):
        router = self.g["ROUTER"]
        caddyfile = self.g["EDGE"] / "Caddyfile"
        proxy = dict(id="e" * 64, state=None, loaded=None, calls=[])
        name_filter = f"name=^/{router}$"

        def run(args, *rest, **kwargs):
            if args[:2] == ["docker", "ps"] and name_filter in args:
                self.assertEqual(args, ["docker", "ps", "-a", "--no-trunc", "--filter", name_filter,
                                        "--format", '{{.ID}}|{{.Label "io.hsp.router"}}|{{.State}}'])
                return f"{proxy['id']}|managed-v1|{proxy['state']}" if proxy["state"] else ""
            if router not in args and proxy["id"] not in args:
                return self.run_cmd(args, *rest, **kwargs)
            if proxy["id"] in args:
                self.assertEqual(kwargs.get("cleanup"), ("proxy", proxy["id"]))
            else:
                self.assertEqual(args[1:4], ["run", "--name", router])
            proxy["calls"].append(tuple(args))
            if args[1] == "rm":
                proxy.update(state=None, loaded=None)
            elif args[1] in ("run", "start"):
                proxy["state"] = "running"
                if args[1] == "run":
                    return proxy["id"]
            elif args[3:5] == ["caddy", "reload"]:
                self.assertEqual(proxy["state"], "running")
                proxy["loaded"] = caddyfile.read_bytes()
            else:
                self.assertEqual(args, self.g["caddy_ready"](proxy["id"]))
            return ""

        mocked_proxy = patch.dict(self.g, run=run, socket=MagicMock(), certificate=lambda _: "인증서 확인 대기")
        mocked_proxy.start()
        self.addCleanup(mocked_proxy.stop)
        project = self.change("publish", spec=spec() | {"domain": "web.example.invalid", "port": 8778})
        self.assertEqual(project["history"][0]["status"], "성공")
        return project, caddyfile, proxy

    def add_proxy_site(self, name, port):
        site = self.g["PROJECTS"] / name
        current = self.current()
        release = current["release"]
        self.g["write"](site / release / "spec.json", dict(current, domain=f"{name}.example.invalid", port=port))
        self.g["write"](site / "current.json", {"release": release})
        return self.g["active"](site)

    def test_listing_and_branch_query_create_no_project(self):
        self.assertEqual(self.call(dict(op="list")), {"projects": []})
        self.assertEqual(self.call(dict(op="branches", source=spec("git")["source"])), {"branches": ["main"]})
        self.assertFalse(self.g["ROOT"].exists())

    def test_vm_only_retries_default_socket_denial_during_discovery(self):
        access = self.g["vm_docker_access"]
        denied = b"permission denied while trying to connect to the docker API at unix:///var/run/docker.sock"
        ok = subprocess.CompletedProcess([], 0)
        for reason in (denied, b"dial unix /var/run/docker.sock: connect: permission denied"):
            failure = subprocess.CompletedProcess([], 1, stderr=reason)
            with patch("subprocess.run", side_effect=[failure, ok]) as run:
                self.assertTrue(access(True))
                self.assertEqual(run.call_args_list[0].args[0], ["docker", "--context", "default", "ps", "-q", "-n", "1"])
                self.assertEqual(run.call_args.args[0], self.g["SUDO_DOCKER"] + ["ps", "-q", "-n", "1"])
            with patch.dict(self.g, VM_SUDO=False), patch("subprocess.run", return_value=failure) as run:
                with self.assertRaisesRegex(self.failure, "새로고침"):
                    access(False)
                run.assert_called_once()
            refusal = subprocess.CompletedProcess([], 1, stderr=b"sudo: a password is required")
            with patch("subprocess.run", side_effect=[failure, refusal]):
                with self.assertRaisesRegex(self.failure, "비밀번호 없는 sudo"):
                    access(True)
        for error in (b"connection refused", b"permission denied", denied + b".other"):
            with patch("subprocess.run", return_value=subprocess.CompletedProcess([], 1, stderr=error)) as run:
                with self.assertRaisesRegex(self.failure, "엔진"):
                    access(True)
                run.assert_called_once()
        with patch.dict(self.g, VM_SUDO=True), patch("subprocess.run", return_value=ok) as run:
            self.assertFalse(access(True))
            run.assert_called_once()

    def vm_request(self, request, sudo=False, confirm=True):
        data = json.dumps(request).encode() + b"\n" + (b"OK\n" if confirm else b"")
        stdin = io.TextIOWrapper(io.BytesIO(data))
        stdout = io.StringIO()
        with patch.dict(self.g, VM_SUDO=sudo, run=self.real_run), patch("socket.gethostname", return_value="fixture"), \
                patch.multiple(sys, stdin=stdin, stdout=stdout, argv=["-c"]):
            self.g["guest_start"]()
        lines = stdout.getvalue().splitlines()
        self.assertEqual(lines[:-1], ["HSM-DEPLOY/1"] + ([] if request["op"] == "list" else ["CONFIRM"]))
        self.assertNotIn("example-sensitive", lines[-1])
        return json.loads(lines[-1])

    def test_vm_needs_confirmation_and_working_compose_before_writing(self):
        req = dict(op="publish", name="web", generation="", spec=spec())
        with patch("subprocess.run") as run:
            with self.assertRaisesRegex(self.failure, "대상 게스트"):
                self.vm_request(req, sudo=True, confirm=False)
            run.assert_not_called()
        with patch("subprocess.run", side_effect=[subprocess.CompletedProcess([], 0),
                                                 subprocess.CompletedProcess([], 1)]) as run:
            with self.assertRaisesRegex(self.failure, "Compose"):
                self.vm_request(req, sudo=True)
            self.assertEqual(run.call_args.args[0], self.g["SUDO_DOCKER"] + ["compose", "ls", "-q"])
        self.assertFalse(self.g["ROOT"].exists())
        with self.assertRaises(self.failure):
            self.g["guest_docker_command"](["docker", "exec", "dokploy", "sh"], None)
        with self.assertRaises(self.failure):
            self.g["guest_docker_command"](self.g["compose"]("web", self.home) + ["up"], None)

    def vm_command(self, args, **kw):
        prefix = self.g["SUDO_DOCKER"]
        if args[:3] == ["docker", "--context", "default"]:
            return subprocess.CompletedProcess(args, 1, stderr=b"dial unix /var/run/docker.sock: connect: permission denied")
        if args[:len(prefix)] == prefix:
            args = ["docker"] + args[len(prefix):]
            self.assertNotIn("config", args)
            if args[1:3] == ["compose", "ls"] or args[1:3] == ["ps", "-q"]:
                return subprocess.CompletedProcess(args, 0)
            if args[1:3] == ["compose", "-p"]:
                folder = Path(args[5]).parent
                self.assertEqual(args[3], "hsp-web")
                self.assertEqual(args[6:10], ["--env-file", "/dev/null", "-f", "-"])
                self.assertEqual(kw["input"], (folder / "frozen.json").read_bytes())
                args = self.g["compose"]("web", folder) + args[10:]
        else:
            self.assertTrue(args[0] in ("git", "systemctl") or
                            (args[:2] == ["docker", "compose"] and "config" in args), args)
        try:
            kw["stdout"].write(self.run_cmd(args, "").encode())
        except self.failure:
            return subprocess.CompletedProcess(args, 1)
        return subprocess.CompletedProcess(args, 0)

    def test_vm_confirmed_sudo_uses_frozen_model_for_deploy_controls_and_recovery(self):
        with patch("subprocess.run", side_effect=self.vm_command):
            listing = self.vm_request(dict(op="list"))
            self.assertEqual(listing, {"projects": [], "docker_sudo": True})

            def change(op, **fields):
                current = self.current()
                req = dict(op=op, name="web", generation=current["generation"] if current else "", **fields)
                result = self.vm_request(req, sudo=listing["docker_sudo"])
                self.assertTrue(result["docker_sudo"])
                return result["projects"][0]

            first = change("publish", spec=spec())["config"]["release"]
            self.assertEqual(change("stop")["runtime"], "stopped")
            self.fail_up = True
            self.assertEqual(change("update")["runtime"], "stopped")
            self.assertEqual([a[0] for a in self.actions], ["up", "stop", "up", "up", "stop"])
            self.assertEqual(self.actions[-2][1], first)
            self.assertEqual(change("start")["runtime"], "running")
            self.assertEqual(change("publish", spec=spec("compose"))["runtime"], "running")
            self.assertEqual(change("rollback", target=first)["config"]["release"], first)
            engine = "VM_SUDO = True\n" + source()
            self.assertEqual(change("publish", spec=spec("git") | {"auto": True}, engine=engine)["runtime"], "running")
            self.assertEqual((self.base / "watch.py").read_text(), engine)
            self.sha = "c" * 40
            with patch.dict(self.g, VM_SUDO=True, run=self.real_run):
                self.call(dict(op="tick", name="web"))
            self.assertEqual(self.current()["commit"], self.sha)

    def test_repository_link_to_another_folder_is_rejected_before_build(self):
        (self.home / "outside").touch()
        result = self.change("publish", spec=spec("git"))
        self.assertEqual(result["history"][0]["status"], "실패")
        self.assertEqual(self.actions, [])

    def test_history_orders_actions_by_write_time_even_in_the_same_second(self):
        for idx, suffix in enumerate(["ffffffff", "aaaaaaaa"]):
            path = self.base / ("20260101000000-" + suffix) / "event.json"
            self.g["write"](path, {"action": ["중지", "시작"][idx]})
            os.utime(path, (1700000000, 1700000000 + idx * 0.5))
        history = self.call(dict(op="list"))["projects"][0]["history"]
        self.assertEqual([item["action"] for item in history], ["시작", "중지"])

    def test_log_returns_only_the_selected_event_id_and_final_status(self):
        first = "20260101000000-aaaaaaaa"
        outcomes = [(first, "성공"), ("20260101000000-aaaaaaab", "실패")]
        for target, status in outcomes:
            self.g["write"](self.base / target / "log.json", "[보호된 로그]")
            self.g["write"](self.base / target / "event.json",
                            dict(id=target, status=status, release=first, version="example-sensitive"))
        for target, status in outcomes:
            self.assertEqual(self.call(dict(op="log", name="web", target=target)),
                             dict(log="[보호된 로그]", log_event=dict(id=target, status=status)))

    def test_log_preserves_protected_output_without_a_matching_final_event(self):
        target = "20260101000000-aaaaaaaa"
        request = dict(op="log", name="web", target=target)
        folder = self.base / target
        with self.assertRaisesRegex(self.failure, "배포가 완료되면"):
            self.call(request)
        log = "[보호된 로그]\n빌드 출력 · 완료 · 실패"
        self.g["write"](folder / "log.json", log)
        self.assertEqual(self.call(request), dict(log=log))
        for event in (dict(id=target, status="진행 중"), dict(id=target, status="완료"),
                      dict(id="20260101000000-aaaaaaab", status="실패", release=target),
                      dict(id=target), dict(status="성공"), [], b'{"id":', b'\xff'):
            with self.subTest(event=event):
                self.g["write"](folder / "event.json", event)
                self.assertEqual(self.call(request), dict(log=log))

    def test_project_lifecycle_keeps_images_and_secrets_on_guest(self):
        project = self.change("publish", spec=spec())
        first = project["config"]["release"]
        self.assertEqual(project["runtime"], "running")
        self.assertEqual(project["config"]["env"], {"TOKEN": None})
        self.assertNotIn("owner", project["config"])
        self.assertIn("현재 버전", self.call(dict(op="check", name="web"))["message"])
        self.assertEqual(self.change("stop")["runtime"], "stopped")
        self.assertEqual(self.change("start")["runtime"], "running")
        self.change("redeploy")
        self.assertEqual(self.actions[-1], ("up", first, True))
        self.change("publish", spec=spec() | {"env": {"TOKEN": None}})
        self.assertEqual(self.current()["env"], spec()["env"])
        second = self.change("update")["config"]["release"]
        self.assertNotEqual(second, first)
        rolled = self.change("rollback", target=first)
        self.assertEqual(rolled["config"]["release"], first)
        self.assertFalse(rolled["config"]["auto"])
        self.assertEqual(len(rolled["history"]), 7)
        self.assertIn("완료", self.call(dict(op="log", name="web", target=first))["log"])

    def test_first_launch_failure_leaves_history_but_no_active_release(self):
        self.fail_up = True
        failed = self.change("publish", spec=spec())
        self.assertIsNone(failed["config"])
        self.assertEqual(failed["runtime"], "missing")
        event, = failed["history"]
        self.assertEqual(event["status"], "실패")
        self.assertEqual(self.actions, [("up", event["id"], False), ("down", event["id"], False)])
        owner = self.g["read"](self.base / "owner.json")

        retry = self.change("publish", spec=spec())
        self.assertEqual(retry["runtime"], "running")
        self.assertNotEqual(retry["config"]["release"], event["id"])
        self.assertEqual(self.current()["owner"], owner)
        self.assertIn(event, retry["history"])
        log = self.call(dict(op="log", name="web", target=event["id"]))["log"]
        self.assertIn("기동 확인 실패", log)

    def test_watcher_recovers_on_next_commit_and_rollback_disarms_it(self):
        first = self.change("publish", spec=spec("git") | {"auto": True})["config"]
        self.sha = "c" * 40
        tick = dict(op="tick", name="web")
        self.fail_up = True
        failed = self.call(tick)["projects"][0]
        self.assertEqual(failed["config"], first)
        self.assertEqual(failed["runtime"], "running")
        attempt, = [e for e in failed["history"] if e["action"] == "자동 배포"]
        self.assertEqual(attempt["status"], "실패")
        self.assertIn(self.sha[:12], attempt["version"])
        self.assertEqual(self.actions[-1], ("up", first["release"], False))
        before = self.actions.copy()
        self.assertEqual(self.call(tick), {})
        self.assertEqual(self.actions, before)

        self.sha = "d" * 40
        fixed = self.call(tick)["projects"][0]
        self.assertEqual(fixed["config"]["commit"], self.sha)
        self.assertTrue(fixed["config"]["auto"])
        self.assertIn(attempt, fixed["history"])
        restored = self.change("rollback", target=first["release"])
        self.assertEqual(restored["config"]["commit"], first["commit"])
        self.assertFalse(restored["config"]["auto"])
        self.assertIn("disable", self.actions[-1])
        self.sha = "e" * 40
        self.assertEqual(self.call(tick), {})
        self.assertEqual(self.current()["release"], first["release"])

    def test_failed_rollback_keeps_source_release_and_original_event_reusable(self):
        first = self.change("publish", spec=spec())
        event, = first["history"]
        release = first["config"]["release"]
        original_log = self.call(dict(op="log", name="web", target=release))
        current = self.change("update")["config"]
        self.fail_up = True
        result = self.change("rollback", target=release)
        self.assertEqual(result["runtime"], "running")
        self.assertEqual(result["config"], current)
        self.assertEqual(self.actions[-2:], [("up", release, False), ("up", current["release"], False)])
        failure, = [e for e in result["history"] if e["action"] == "롤백"]
        self.assertEqual(failure["status"], "실패")
        self.assertNotEqual(failure["id"], release)
        self.assertIn(event, result["history"])
        self.assertEqual(self.call(dict(op="log", name="web", target=release)), original_log)
        self.assertEqual(self.change("rollback", target=release)["config"]["release"], release)

    def test_timer_activation_failure_reverts_replacement_and_cancels_schedule(self):
        first = self.change("publish", spec=spec())["config"]

        def reject_enable(args, *rest, **kw):
            if args[:3] == ["systemctl", "--user", "enable"]:
                raise self.failure("타이머 시작 실패")
            return self.run_cmd(args, *rest, **kw)

        with patch.dict(self.g, run=reject_enable):
            failed = self.change("publish", spec=spec("git") | {"auto": True})
        self.assertEqual(failed["runtime"], "running")
        self.assertEqual(failed["config"], first)
        event, = [e for e in failed["history"] if e["status"] == "실패"]
        self.assertIn(("up", event["id"], False), self.actions)
        self.assertEqual(self.actions[-2], ("up", first["release"], False))
        self.assertEqual(self.actions[-1],
                         ("systemctl", "--user", "disable", "--now", "hsp-guest-deploy-web.timer"))
        self.assertEqual(self.call(dict(op="tick", name="web")), {})

    def test_missing_timer_blocks_before_service_replacement(self):
        self.change("publish", spec=spec())
        before = self.current()["generation"]

        def no_timer(args, *rest, **kw):
            if args[0] == "systemctl":
                raise self.failure("missing bus")
            return self.run_cmd(args, *rest, **kw)

        with patch.dict(self.g, run=no_timer):
            with self.assertRaisesRegex(self.failure, "systemd"):
                self.change("publish", spec=spec("git") | {"auto": True})
        self.assertEqual(self.current()["generation"], before)
        self.assertEqual(len(self.actions), 1)

    def test_timer_reuses_host_guard_and_pauses_before_stop(self):
        self.change("publish", spec=spec("git") | {"auto": True})
        self.assertEqual((self.base / "watch.py").read_text(), source())
        service = self.home / ".config/systemd/user/hsp-guest-deploy-web.service"
        self.assertIn("/guest-deploy/projects/web/watch.py --tick web", service.read_text())
        self.assertEqual(self.call(dict(op="tick", name="web")), {})
        self.sha = "c" * 40
        self.call(dict(op="tick", name="web"))
        self.assertEqual(self.current()["commit"], self.sha)
        self.sha = "d" * 40
        self.fail_up = True
        self.call(dict(op="tick", name="web"))
        self.assertNotEqual(self.current()["commit"], self.sha)
        self.assertEqual(self.call(dict(op="tick", name="web")), {})
        with self.assertRaises(self.failure):
            self.change("stop")
        self.change("pause")
        self.assertFalse(self.current()["auto"])
        self.assertEqual(self.change("stop")["runtime"], "stopped")

    def test_compose_from_repo_and_inline_yaml_block_unsafe_replacements(self):
        first = self.change("publish", spec=spec("compose"))["config"]["release"]
        for invalid in ({"privileged": True}, {"volumes": [{"type": "bind"}]},
                        {"labels": {"traefik.enable": "true"}}, {"ports": [{"published": "8080"}]}):
            model = {"services": {"web": {"image": "example/web"} | invalid}}
            self.change("publish", spec=spec("yaml") | {"yaml": json.dumps(model)})
            self.assertEqual(self.current()["release"], first)
        model = {"services": {"web": {"image": "example/web"}, "db": {"image": "example/db"}}}
        project = self.change("publish", spec=spec("yaml") | {"yaml": json.dumps(model)})
        self.assertEqual(len(self.rows), 2)
        self.assertNotIn("yaml", project["config"])

    def test_different_owner_or_generation_and_busy_lock_block_changes(self):
        self.foreign_volume = True
        with self.assertRaises(self.failure):
            self.change("publish", spec=spec())
        self.foreign_volume = False
        self.change("publish", spec=spec())
        with self.assertRaises(self.failure):
            self.call(dict(op="stop", name="web", generation="stale"))
        with (self.g["ROOT"] / "deploy.lock").open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            with self.assertRaises(self.failure):
                self.change("stop")
        self.rows.append(("", "", "running"))
        self.assertEqual(self.call(dict(op="list"))["projects"][0]["runtime"], "conflict")
        for op in ("start", "stop", "redeploy", "update"):
            with self.assertRaises(self.failure):
                self.change(op)
        self.assertEqual(len(self.actions), 1)

    def test_compose_config_escapes_once_while_raw_environment_requires_escaping(self):
        # compose config 출력에는 이미 리터럴 달러가 두 개씩 들어 있다.
        model = {"services": {"web": {"image": "example/web", "environment": {"A": "x$$y"}}}}
        self.change("publish", spec=spec("yaml") | {"yaml": json.dumps(model)})
        frozen = self.g["read"](self.base / self.current()["release"] / "frozen.json")
        self.assertEqual(frozen["services"]["web"]["environment"]["A"], "x$$y")
        self.change("publish", spec=spec() | {"env": {"A": "x$y"}})
        frozen = self.g["read"](self.base / self.current()["release"] / "frozen.json")
        self.assertEqual(frozen["services"]["app"]["environment"]["A"], "x$$y")

    def test_failed_upgrade_restores_stopped_release_and_clears_failed_inputs(self):
        first = self.change("publish", spec=spec())["config"]["release"]
        self.change("stop")
        self.fail_up = True
        result = self.change("update")
        self.assertEqual(result["runtime"], "stopped")
        self.assertEqual(result["config"]["release"], first)
        failed = next(e for e in result["history"] if e["status"] == "실패")
        for name in ("vars.env", "src", "spec.json", "frozen.json"):
            self.assertFalse((self.base / failed["id"] / name).exists())
        with self.assertRaises(self.failure):
            self.change("rollback", target=failed["id"])

    def publish_for_preview(self):
        project = self.change("publish", spec=spec())
        current = project["config"]
        if current:
            self.configure_delete_resources()
        self.actions.clear()
        self.docker_calls.clear()
        return dict(op="deletepreview", name="web", generation=current["generation"] if current else "",
                    last_event=project["history"][0]["id"])

    def test_guest_delete_preview_is_read_only_and_uses_vm_access_without_confirmation(self):
        req = self.publish_for_preview()

        def files():
            return {path: (path.stat().st_mtime_ns, path.read_bytes() if path.is_file() else None)
                    for path in self.home.rglob("*")}

        before = files()
        stdin = io.TextIOWrapper(io.BytesIO(json.dumps(req).encode() + b"\n"))
        stdout = io.StringIO()
        with patch.dict(self.g, VM_SUDO=True, run=self.real_run), patch("socket.gethostname", return_value="fixture"), \
                patch.multiple(sys, stdin=stdin, stdout=stdout, argv=["-c"]), \
                patch("subprocess.run", side_effect=self.vm_command) as run:
            self.g["guest_start"]()
        header, result = stdout.getvalue().splitlines()
        self.assertEqual(header, "HSM-DEPLOY/1")
        self.assertEqual(json.loads(result), dict(delete_preview=dict(
            name="web", generation=req["generation"], last_event=req["last_event"],
            containers=1, networks=1, tags=1, volumes=dict(total=1, names=["hsp-web_store"]),
            images=dict(total=1, names=["example/web:edge"]))))
        self.assertEqual(run.call_args_list[1].args[0], self.g["SUDO_DOCKER"] + ["compose", "ls", "-q"])
        self.assertTrue(all(cmd[1] == "ps" or cmd[2] in ("ls", "inspect") for cmd in self.docker_calls))
        self.assertEqual(self.actions, [])
        self.assertEqual(files(), before)

    def test_guest_delete_preview_reveals_only_proxy_effect_and_never_writes(self):
        project, caddyfile, proxy = self.publish_with_proxy()
        self.configure_delete_resources()
        req = dict(op="deletepreview", name="web", generation=self.current()["generation"],
                   last_event=project["history"][0]["id"])
        proxy["calls"].clear()

        def check(effect):
            before = caddyfile.read_bytes()
            with patch.dict(self.g, write=MagicMock(side_effect=AssertionError("preview wrote a file"))):
                preview = self.call(req)["delete_preview"]
            self.assertEqual(preview["proxy"], effect)
            for secret in (proxy["id"], "example.invalid", "Caddyfile", "127.0.0.1"):
                self.assertNotIn(secret, json.dumps(preview))
            self.assertEqual(caddyfile.read_bytes(), before)
            self.assertEqual(proxy["calls"], [])
            self.assertEqual(self.destructive_docker_calls(), [])

        check("remove")
        proxy["state"] = None
        check("absent")
        self.add_proxy_site("worker", 8779)
        proxy["state"] = "running"
        caddyfile.write_bytes(self.g["routes"]("web", self.current()))
        check("detach")
        caddyfile.write_bytes(self.g["routes"]("web", None))
        check("reapply")
        manual = caddyfile.read_bytes().replace(b":8779", b":8780")
        caddyfile.write_bytes(manual)
        with self.assertRaisesRegex(self.failure, self.g["PROXY_CONFLICT"]):
            self.call(req)
        self.assertEqual(caddyfile.read_bytes(), manual)
        self.assertEqual(proxy["calls"], [])
        self.assertEqual(self.destructive_docker_calls(), [])

    def test_guest_delete_preview_without_release_or_lock_reports_empty_resources(self):
        self.fail_up = True
        req = self.publish_for_preview()
        lock = self.g["ROOT"] / "deploy.lock"
        lock.unlink()
        self.assertEqual(self.call(req)["delete_preview"], dict(
            name="web", generation="", last_event=req["last_event"], containers=0, networks=0, tags=0,
            volumes=dict(total=0, names=[]), images=dict(total=0, names=[])))
        self.assertFalse(lock.exists())

        def start_deploy(base, owner):
            lock.touch()
            return {}

        with patch.dict(self.g, guest_source_images=start_deploy), self.assertRaises(self.failure):
            self.call(req)

    def fail_second_compose_pull(self, build_first=False):
        def run(args, *rest, **kw):
            result = self.run_cmd(args, *rest, **kw)
            if args[:2] == ["docker", "compose"] and "config" in args:
                services = {}
                if build_first:
                    context = Path(args[args.index("-f") + 1]).parent
                    services["worker"] = dict(build=dict(context=str(context)))
                services.update(app=dict(image=self.source_image_tag), db=dict(image="example/db:edge"))
                return json.dumps(dict(services=services))
            if args == ["docker", "pull", "example/db:edge"]:
                raise self.failure("두 번째 이미지 가져오기 실패")
            return result

        with patch.dict(self.g, run=run):
            project = self.change("publish", spec=spec("compose"))
        self.assertIsNone(project["config"])
        event, = project["history"]
        self.assertEqual(event["status"], "실패")
        tagged = f"hsp-web-s{1 if build_first else 0}:{event['id']}"
        folder = self.base / event["id"]
        for secret in ("vars.env", "frozen.json", "spec.json", "src"):
            self.assertFalse((folder / secret).exists())
        self.assertNotIn("example-sensitive", (folder / "ids.json").read_text())
        self.assertEqual([c for c in self.docker_calls if c[1] in ("pull", "tag")], [
            ("docker", "pull", self.source_image_tag),
            ("docker", "tag", self.image, tagged),
            ("docker", "pull", "example/db:edge"),
        ])
        req = dict(op="deletepreview", name="web", generation="", last_event=event["id"])
        return project, req, tagged

    def test_guest_delete_after_failed_pull_removes_only_the_prepared_tag(self):
        project, req, tagged = self.fail_second_compose_pull()
        keep = f"{self.source_image_tag} {self.image}\nother/web:stable {self.image}"
        self.delete_image_tags = f"{tagged} {self.image}\n{keep}"

        preview = self.call(req)["delete_preview"]
        self.assertEqual(preview["tags"], 1)
        self.assertEqual(preview["images"], dict(total=0, names=[]))
        self.assertEqual(self.destructive_docker_calls(), [])

        self.assertEqual(self.delete_project(project)["projects"], [])
        self.assertEqual(self.destructive_docker_calls(), [("docker", "image", "rm", "--no-prune", tagged)])
        self.assertEqual(self.delete_image_tags, keep)

    def test_guest_delete_after_failed_pull_preserves_the_unbuilt_service_slot(self):
        project, req, tagged = self.fail_second_compose_pull(build_first=True)
        unbuilt = f"hsp-web-s0:{req['last_event']} {self.image}"
        self.delete_image_tags = f"{unbuilt}\n{tagged} {self.image}"

        self.assertEqual(self.call(req)["delete_preview"]["tags"], 1)
        self.delete_project(project)
        self.assertEqual(self.delete_image_tags, unbuilt)

    def test_guest_delete_after_failed_pull_rejects_a_reassigned_tag(self):
        project, req, tagged = self.fail_second_compose_pull()
        self.delete_image_tags = f"{tagged} sha256:" + "f" * 64

        with self.assertRaisesRegex(self.failure, "태그가 변경"):
            self.call(req)
        with self.assertRaisesRegex(self.failure, "태그가 변경"):
            self.delete_project(project)
        self.assertEqual(self.destructive_docker_calls(), [])
        self.assertTrue(self.base.exists())

    def test_guest_delete_never_uses_an_unverified_record_as_an_image_id(self):
        project, req, tagged = self.fail_second_compose_pull()
        folder = self.base / req["last_event"]
        self.g["write"](folder / "ids.json", {"s0": "short"})
        self.delete_image_tags = f"{tagged} short"
        with self.assertRaises(self.failure):
            self.call(req)
        with self.assertRaises(self.failure):
            self.delete_project(project)
        self.assertEqual(self.destructive_docker_calls(), [])
        self.assertTrue(self.base.exists())

    def test_guest_delete_preview_returns_all_sorted_unique_names_across_pages(self):
        req = self.publish_for_preview()
        folder = self.base / self.current()["release"]
        volumes = [f"hsp-web_data{i:02}" for i in range(15)]
        tags = [f"app{i:02}:latest" for i in range(15)]
        origins = list(reversed(tags)) + ["docker.io/library/app00", "app01@" + self.image]
        config = self.g["read"](folder / "spec.json")
        config["images"] = {str(i): dict(image=ref) for i, ref in enumerate(origins)}
        self.g["write"](folder / "spec.json", config)
        self.g["write"](folder / "ids.json", dict.fromkeys(config["images"], self.image))
        with patch.dict(self.g, guest_delete_volumes=lambda *_: dict.fromkeys(reversed(volumes))):
            preview = self.call(req)["delete_preview"]
        self.assertEqual(preview["volumes"], dict(total=15, names=volumes))
        self.assertEqual(preview["images"], dict(total=15, names=tags))

    def test_guest_preview_largest_groups_fit_one_response_and_overflow_is_not_truncated(self):
        req = self.publish_for_preview()
        volumes = {f"hsp-web_{i:04}-" + "x" * 242: "created" for i in range(4096)}
        tags = {"example/" + "x" * 242 + f":{i:04}": {self.image} for i in range(4096)}
        self.assertTrue(all(len(n) == 255 for n in [*volumes, *tags]))
        with patch.dict(self.g, guest_delete_volumes=lambda *_: volumes,
                        guest_source_images=lambda *_: tags):
            result = self.call(req)
            preview = result["delete_preview"]
            self.assertLess(len(json.dumps(result).encode()) + 1, 4 * 1024 * 1024)
            self.assertEqual(preview["volumes"]["names"], sorted(volumes))
            self.assertEqual(preview["images"]["names"], sorted(tags))
            volumes["hsp-web_more"] = "created"
            preview = self.call(req)["delete_preview"]
            self.assertIsNone(preview["volumes"])
            self.assertEqual(preview["images"]["total"], 4096)
            del volumes["hsp-web_more"]
            tags["example/more:edge"] = {self.image}
            preview = self.call(req)["delete_preview"]
            self.assertIsNone(preview["images"])
            self.assertEqual(preview["volumes"]["total"], 4096)
        self.assertEqual(self.destructive_docker_calls(), [])

    def test_guest_delete_preview_keeps_shared_or_invalid_options_separate(self):
        req = self.publish_for_preview()
        self.volume_users.append("e" * 64)
        preview = self.call(req)["delete_preview"]
        self.assertIsNone(preview["volumes"])
        self.assertEqual(preview["images"]["names"], [self.source_image_tag])
        self.volume_users.pop()
        folder = self.base / self.current()["release"]
        config = self.g["read"](folder / "spec.json")
        self.g["write"](folder / "ids.json", {"app": self.image, "other": self.image})
        for invalid in ("secret\nline", "잘못된이름", "x" * 249 + ":latest"):
            with self.subTest(invalid=invalid):
                config["images"]["other"] = dict(image=invalid)
                self.g["write"](folder / "spec.json", config)
                preview = self.call(req)["delete_preview"]
                self.assertIsNone(preview["images"])
                self.assertEqual(preview["volumes"]["names"], self.volume_names)
        with patch.dict(self.g, guest_delete_volumes=lambda *_: {"hsp-other_data": self.volume_created}):
            self.assertIsNone(self.call(req)["delete_preview"]["volumes"])
        self.assertFalse(self.destructive_docker_calls())

    def test_guest_delete_preview_rejects_other_hosts_extra_fields_and_stale_requests(self):
        with self.assertRaises(self.failure):
            self.call(dict(op="deletepreview", name="web", generation="", last_event="missing"))
        self.assertFalse(self.g["ROOT"].exists())
        req = self.publish_for_preview()
        with patch.dict(self.g, GUEST_HOST=None), self.assertRaises(self.failure):
            self.call(req)
        with patch("socket.gethostname", return_value="other"), self.assertRaises(self.failure):
            self.g["guest_start"]()
        for fields in (dict(delete_volumes=False), dict(delete_images=True), dict(engine="ignored"),
                       dict(generation="stale"), dict(last_event="stale"), dict(name="../web")):
            with self.subTest(fields=fields), self.assertRaises(self.failure):
                self.call(req | fields)
        self.assertEqual(self.docker_calls, [])
        self.delete_container_owner = "foreign"
        with self.assertRaises(self.failure):
            self.call(req)
        self.assertFalse(self.destructive_docker_calls())

    def test_guest_delete_preview_shares_read_lock_and_rejects_writer_or_symlink(self):
        req = self.publish_for_preview()
        path = self.g["ROOT"] / "deploy.lock"
        with path.open("r+") as lock:
            fcntl.flock(lock, fcntl.LOCK_SH)
            self.assertEqual(self.call(req)["delete_preview"]["containers"], 1)
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            with self.assertRaisesRegex(self.failure, "다른 배포"):
                self.call(req)
        path.unlink()
        path.symlink_to(self.base / "owner.json")
        with self.assertRaises(self.failure):
            self.call(req)

    def test_guest_delete_preview_rechecks_generation_after_resource_queries(self):
        req = self.publish_for_preview()

        def change_generation(base, owner):
            path = base / "current.json"
            self.g["write"](path, self.g["read"](path) | {"generation": "changed"})
            return {}

        with patch.dict(self.g, guest_source_images=change_generation), self.assertRaisesRegex(self.failure, "배포 상태"):
            self.call(req)

    def test_guest_delete_removes_owned_resources_and_keeps_volume_and_source_image(self):
        project = self.change("publish", spec=spec())
        self.configure_delete_resources()
        current = self.current()
        managed_tag = f"hsp-web-s0:{current['release']}"

        result = self.delete_project(project)

        self.assertEqual(result["projects"], [])
        self.assertFalse(self.base.exists())
        destructive = [call for call in self.docker_calls if call[1] in ("stop", "rm") or
                       call[1:3] in (("network", "rm"), ("image", "rm"), ("volume", "rm"))]
        self.assertEqual(destructive, [
            ("docker", "stop", self.container_id),
            ("docker", "rm", self.container_id),
            ("docker", "network", "rm", self.network_id),
            ("docker", "image", "rm", "--no-prune", managed_tag),
        ])
        self.assertFalse(any(call[1:3] == ("volume", "rm") for call in self.docker_calls))
        self.assertNotIn("example/web:edge", json.dumps(destructive))
        self.assertIn("hsp-web_store", self.volume_names)

    def test_guest_delete_forwards_only_one_verified_cleanup_target_to_vm(self):
        command = self.g["guest_docker_command"]
        for kind, args in (("volume", ["volume", "rm", "hsp-web_data"]),
                           ("image", ["image", "rm", "--no-prune", "example/web:edge"])):
            with self.subTest(kind=kind):
                target = (kind, args[-1])
                self.assertEqual(command(["docker"] + args, None, target),
                                 (self.g["SUDO_DOCKER"] + args, None))
                for guard in (None, (kind, "other")):
                    with self.assertRaises(self.failure):
                        command(["docker"] + args, None, guard)
                with self.assertRaises(self.failure):
                    command(["docker"] + args + ["other"], None, target)

    def test_guest_delete_allows_only_fixed_proxy_cleanup_by_full_id_in_vm(self):
        command = self.g["guest_docker_command"]
        target = "e" * 64
        remove = ["rm", "-f", target]
        reload = ["exec", target, "caddy", "reload", "--config", "/etc/caddy/Caddyfile",
                  "--address", "unix//tmp/hsp-caddy.sock"]
        guard = ("proxy", target)
        for args in (remove, reload, self.g["caddy_ready"](target)[1:], ["start", target]):
            with self.subTest(args=args):
                self.assertEqual(command(["docker"] + args, None, guard),
                                 (self.g["SUDO_DOCKER"] + args, None))
                for invalid_guard in (None, ("proxy", "f" * 64)):
                    with self.assertRaises(self.failure):
                        command(["docker"] + args, None, invalid_guard)
                with self.assertRaises(self.failure):
                    command(["docker"] + args + ["other"], None, guard)
        for invalid_id in (target[:12], self.g["ROUTER"]):
            with self.subTest(target=invalid_id), self.assertRaises(self.failure):
                command(["docker", "rm", "-f", invalid_id], None, ("proxy", invalid_id))
        with self.assertRaises(self.failure):
            command(["docker", "exec", target, "caddy", "version"], None, guard)
        with self.assertRaises(self.failure):
            command(self.g["caddy_ready"](target)[:-1] + ["exit 0"], None, guard)
        router = self.g["ROUTER"]
        for args in (["docker", "rm", "-f", router], ["docker", "start", router],
                     self.g["caddy_ready"](router), self.g["caddy_reload"](router)):
            with self.assertRaises(self.failure):
                command(args, None)

    def test_guest_delete_only_accepts_local_tags_for_original_images(self):
        local = self.g["guest_local_tag"]
        self.assertEqual(local("docker.io/library/httpd"), "httpd:latest")
        self.assertEqual(local("registry.example:5000/app"), "registry.example:5000/app:latest")
        for ref in ("sha256:" + "1" * 64, "1" * 64, "httpd@sha256:" + "1" * 64,
                    "hsp-web-s0:20261229000000-12345678", "-f", "docker.io/"):
            with self.subTest(ref=ref):
                self.assertIsNone(local(ref))

    def preview_origins(self, refs):
        req = self.publish_for_preview()
        folder = self.base / self.current()["release"]
        config = self.g["read"](folder / "spec.json")
        config["images"] = {str(i): dict(image=ref) for i, ref in enumerate(refs)}
        self.g["write"](folder / "spec.json", config)
        self.g["write"](folder / "ids.json", dict.fromkeys(config["images"], self.image))
        return req, self.call(req)["delete_preview"]["images"]

    def test_digest_only_project_does_not_report_an_unverified_tag(self):
        digest = "example/web@" + self.image
        req, preview = self.preview_origins([digest, digest])
        self.assertEqual(preview, dict(total=0, names=[]))
        result = self.call(dict(req, op="delete", delete_images=True))
        self.assertIn("로컬 원본 이미지 0개 삭제", result["message"])
        self.assertIn("정리 대상이 아닌 원본 참조 1개", result["message"])
        self.assertNotIn("미확인", result["message"])
        self.assertFalse(self.source_image_removed)
        self.assertFalse(any(digest in call for call in self.destructive_docker_calls()))

    def test_source_counts_separate_removed_unverified_and_non_tag_references(self):
        req, preview = self.preview_origins([
            self.source_image_tag, "docker.io/" + self.source_image_tag, "example/old:gone",
            "example/web@" + self.image, self.image,
        ])
        self.assertEqual(preview, dict(total=2, names=["example/old:gone", self.source_image_tag]))
        result = self.call(dict(req, op="delete", delete_images=True))
        self.assertIn("로컬 원본 이미지 1개 삭제", result["message"])
        self.assertIn("미확인된 원본 1개 제외", result["message"])
        self.assertIn("정리 대상이 아닌 원본 참조 2개", result["message"])
        self.assertTrue(self.source_image_removed)

    def test_unselected_sources_are_not_scanned_or_counted_on_delete(self):
        project = self.change("publish", spec=spec())
        self.configure_delete_resources()
        with patch.dict(self.g, guest_source_images=lambda *_: self.fail("unexpected source lookup")):
            result = self.delete_project(project)
        self.assertIn("원본 이미지 유지", result["message"])
        self.assertNotIn("원본 참조", result["message"])
        self.assertFalse(self.source_image_removed)

    def test_guest_delete_data_options_are_independent(self):
        for delete_volumes, delete_images in ((False, False), (True, False), (False, True), (True, True)):
            with self.subTest(delete_volumes=delete_volumes, delete_images=delete_images):
                self.volume_names.clear()
                self.volume_owner = None
                self.volume_users.clear()
                project = self.change("publish", spec=spec())
                self.configure_delete_resources()
                self.docker_calls.clear()
                self.source_image_removed = False

                result = self.delete_project(
                    project, delete_volumes=delete_volumes, delete_images=delete_images)

                self.assertEqual(result["projects"], [])
                volume_removals = [call for call in self.docker_calls if call[1:3] == ("volume", "rm")]
                source_image_removals = [call for call in self.docker_calls
                                         if call[1:4] == ("image", "rm", "--no-prune")
                                         and call[-1] == self.source_image_tag]
                self.assertEqual(bool(volume_removals), delete_volumes)
                self.assertEqual(bool(source_image_removals), delete_images)
                self.assertEqual(self.source_image_removed, delete_images)
                self.assertEqual(bool(self.volume_names), not delete_volumes)

    def test_guest_delete_rejects_non_boolean_data_options_before_changes(self):
        project = self.change("publish", spec=spec())
        self.configure_delete_resources()
        before = self.destructive_docker_calls()

        for fields in ({"delete_volumes": "false"}, {"delete_volumes": 0},
                       {"delete_volumes": 1}, {"delete_images": "true"},
                       {"delete_images": 0}, {"delete_images": 1}):
            with self.subTest(fields=fields), self.assertRaises(self.failure):
                self.delete_project(project, **fields)

        self.assertTrue(self.base.exists())
        self.assertEqual(self.destructive_docker_calls(), before)

    def test_guest_delete_blocks_unowned_or_shared_volume_before_stopping(self):
        project = self.change("publish", spec=spec())
        self.configure_delete_resources()
        before = self.destructive_docker_calls()

        self.volume_owner = "foreign-owner"
        with self.assertRaises(self.failure):
            self.delete_project(project, delete_volumes=True)

        owner = self.g["read"](self.base / "owner.json")
        self.volume_owner = owner
        self.volume_users = [self.container_id, "e" * 64]
        with self.assertRaisesRegex(self.failure, "다른 컨테이너"):
            self.delete_project(project, delete_volumes=True)

        self.assertTrue(self.base.exists())
        self.assertEqual(self.destructive_docker_calls(), before)

    def test_guest_delete_preserves_source_image_in_use_or_retagged(self):
        project = self.change("publish", spec=spec())
        self.configure_delete_resources()
        self.image_users = ["e" * 64]
        self.docker_calls.clear()

        result = self.delete_project(project, delete_images=True)

        self.assertEqual(result["projects"], [])
        self.assertFalse(self.source_image_removed)
        self.assertFalse(any(call[-1] == self.source_image_tag and call[1:4] ==
                             ("image", "rm", "--no-prune") for call in self.docker_calls))
        self.assertTrue(any("제외" in item for item in result["message"].split(" · ")))

        self.volume_names.clear()
        self.volume_owner = None
        self.volume_users.clear()
        project = self.change("publish", spec=spec())
        self.configure_delete_resources()
        changed_identity = "sha256:" + "f" * 64
        self.delete_image_tags = "\n".join(
            f"{tag} {changed_identity if tag == self.source_image_tag else identity}"
            for tag, identity in (line.split() for line in self.delete_image_tags.splitlines()))
        self.source_image_identity = changed_identity
        self.image_users = []
        self.docker_calls.clear()

        result = self.delete_project(project, delete_images=True)

        self.assertEqual(result["projects"], [])
        self.assertFalse(self.source_image_removed)
        self.assertFalse(any(call[-1] == self.source_image_tag and call[1:4] ==
                             ("image", "rm", "--no-prune") for call in self.docker_calls))

    def test_guest_delete_uses_empty_generation_for_project_without_current_release(self):
        self.fail_up = True
        project = self.change("publish", spec=spec())
        self.assertIsNone(project["config"])

        result = self.delete_project(project)

        self.assertEqual(result["projects"], [])
        self.assertFalse(self.base.exists())

    def test_guest_delete_blocks_automatic_deployment(self):
        project = self.change("publish", spec=spec("git") | {"auto": True})
        self.configure_delete_resources()
        before = self.destructive_docker_calls()

        with self.assertRaises(self.failure):
            self.delete_project(project)

        self.assertTrue(self.base.exists())
        self.assertEqual(self.destructive_docker_calls(), before)

    def test_guest_delete_blocks_stale_generation_and_event(self):
        project = self.change("publish", spec=spec())
        self.configure_delete_resources()
        before = self.destructive_docker_calls()

        with self.assertRaises(self.failure):
            self.delete_project(project, generation="stale-generation")
        with self.assertRaises(self.failure):
            self.delete_project(project, last_event="stale-event")

        self.assertTrue(self.base.exists())
        self.assertEqual(self.destructive_docker_calls(), before)

    def test_guest_delete_blocks_foreign_container_or_network_ownership(self):
        project = self.change("publish", spec=spec())
        self.configure_delete_resources()
        before = self.destructive_docker_calls()

        self.delete_container_owner = "foreign-owner"
        with self.assertRaises(self.failure):
            self.delete_project(project)
        self.delete_container_owner = None
        self.network_owner = "foreign-owner"
        with self.assertRaises(self.failure):
            self.delete_project(project)

        self.assertTrue(self.base.exists())
        self.assertEqual(self.destructive_docker_calls(), before)

    def test_guest_delete_blocks_invalid_container_or_network_ids(self):
        project = self.change("publish", spec=spec())
        self.configure_delete_resources()
        before = self.destructive_docker_calls()

        self.container_id = "invalid-container-id"
        with self.assertRaises(self.failure):
            self.delete_project(project)
        self.container_id = "c" * 64
        self.network_id = "invalid-network-id"
        self.configure_delete_resources()
        with self.assertRaises(self.failure):
            self.delete_project(project)

        self.assertTrue(self.base.exists())
        self.assertEqual(self.destructive_docker_calls(), before)

    def test_guest_delete_rejects_shared_network_and_retagged_image_before_stop(self):
        project = self.change("publish", spec=spec())
        self.configure_delete_resources()
        self.network_attached["f" * 64] = {"name": "outside"}
        with self.assertRaisesRegex(self.failure, "다른 컨테이너"):
            self.delete_project(project)
        self.configure_delete_resources()
        self.delete_image_tags = self.delete_image_tags.replace(self.image, "sha256:" + "f" * 64)
        with self.assertRaisesRegex(self.failure, "태그가 변경"):
            self.delete_project(project)
        self.assertEqual(self.destructive_docker_calls(), [])
        self.assertTrue(self.base.exists())

    def test_guest_delete_keeps_reassigned_tag_after_network_removal(self):
        project = self.change("publish", spec=spec())
        self.configure_delete_resources()
        tag = "hsp-web-s0:" + self.current()["release"]
        replacement = tag + " sha256:" + "f" * 64

        def retag(args, *rest, **kw):
            result = self.run_cmd(args, *rest, **kw)
            if args[:3] == ["docker", "network", "rm"]:
                self.delete_image_tags = self.delete_image_tags.replace(f"{tag} {self.image}", replacement)
            return result

        with patch.dict(self.g, run=retag), self.assertRaisesRegex(self.failure, "태그가 변경"):
            self.delete_project(project, delete_images=True, delete_volumes=True)
        self.assertIn(replacement, self.delete_image_tags)
        self.assertTrue((self.base / "current.json").exists())
        self.assertFalse(self.source_image_removed)
        self.assertTrue(self.volume_names)
        self.assertFalse(any(c[1:3] == ("image", "rm") for c in self.docker_calls))

    def test_guest_delete_rechecks_each_tag_and_can_resume_after_an_inspect_failure(self):
        project = self.change("publish", spec=spec())
        self.configure_delete_resources()
        release = self.current()["release"]
        self.g["write"](self.base / release / "ids.json", {"app": self.image, "db": self.image})
        first, second = [f"hsp-web-s{i}:{release}" for i in (0, 1)]
        self.delete_image_tags += f"\n{second} {self.image}"

        def fail_second_tag(args, *rest, **kw):
            if args[:4] == ["docker", "image", "inspect", second]:
                raise self.failure("확인 실패")
            return self.run_cmd(args, *rest, **kw)

        with patch.dict(self.g, run=fail_second_tag), self.assertRaisesRegex(self.failure, "확인 실패"):
            self.delete_project(project)
        self.assertNotIn(first, self.delete_image_tags)
        self.assertIn(second, self.delete_image_tags)
        self.assertTrue(self.base.is_dir())
        refreshed = self.call(dict(op="list"))["projects"][0]
        self.assertEqual(self.delete_project(refreshed)["projects"], [])
        removed = [c[-1] for c in self.docker_calls if c[1:3] == ("image", "rm")]
        self.assertEqual(removed, [first, second])
        self.assertFalse(self.source_image_removed)

    def delete_with_network_failure(self, project):
        self.configure_delete_resources()
        run = self.g["run"]

        def fail_network(args, *rest, **kwargs):
            if args[:3] == ["docker", "network", "rm"]:
                raise self.failure("network busy")
            return run(args, *rest, **kwargs)

        with patch.dict(self.g, run=fail_network), self.assertRaisesRegex(self.failure, "network busy"):
            self.delete_project(project)

    def test_guest_delete_after_network_failure_preserves_state_for_explicit_retry(self):
        project = self.change("publish", spec=spec())
        self.delete_with_network_failure(project)
        self.assertTrue((self.base / "current.json").is_file())
        self.assertEqual(self.rows, [])
        refreshed = self.call(dict(op="list"))["projects"][0]
        self.assertEqual(self.delete_project(refreshed)["projects"], [])
        self.assertEqual(sum(cmd[1] == "stop" for cmd in self.docker_calls), 1)

    def test_guest_delete_protects_unexpected_proxy_configuration_before_mutation(self):
        project, caddyfile, proxy = self.publish_with_proxy()
        self.add_proxy_site("worker", 8779)
        self.configure_delete_resources()
        original = self.g["routes"]("web", self.current())
        extra_site = b"http://manual.example.invalid {\n\treverse_proxy 127.0.0.1:8780\n}\n"
        outside = self.home / "outside-caddyfile"
        proxy["calls"].clear()
        self.docker_calls.clear()

        cases = [
            ("extra site", original + extra_site, "running"),
            ("changed port", original.replace(b":8779", b":8780"), "running"),
            ("stopped shared proxy", original, "exited"),
            ("symlink", original, "running"),
        ]
        for case, data, state in cases:
            with self.subTest(case=case):
                if case == "symlink":
                    outside.write_bytes(data)
                    caddyfile.unlink()
                    caddyfile.symlink_to(outside)
                else:
                    caddyfile.write_bytes(data)
                proxy.update(state=state, loaded=data if state == "running" else None)
                write = MagicMock(wraps=self.g["write"])
                with patch.dict(self.g, write=write), self.assertRaisesRegex(self.failure, self.g["PROXY_CONFLICT"]):
                    self.delete_project(project)
                write.assert_not_called()
                self.assertEqual(caddyfile.read_bytes(), data)
                self.assertEqual(caddyfile.is_symlink(), case == "symlink")
                self.assertEqual(proxy["state"], state)
                self.assertEqual(proxy["calls"], [])
                self.assertEqual(self.destructive_docker_calls(), [])

    def test_guest_delete_rechecks_full_proxy_id_before_removing_the_last_site(self):
        project, caddyfile, proxy = self.publish_with_proxy()
        self.configure_delete_resources()
        proxy["calls"].clear()
        before = caddyfile.read_bytes()
        inspect = self.g["edge_container"]

        def replace_after_read():
            identity = inspect()
            proxy["id"] = proxy["id"][:-1] + "f"
            return identity

        with patch.dict(self.g, edge_container=replace_after_read), self.assertRaisesRegex(
                self.failure, self.g["PROXY_CONFLICT"]):
            self.delete_project(project)
        self.assertEqual(proxy["calls"], [])
        self.assertEqual(caddyfile.read_bytes(), before)
        self.assertEqual(self.destructive_docker_calls(), [])

    def test_guest_delete_retry_leaves_the_removed_last_proxy_stopped(self):
        project, caddyfile, proxy = self.publish_with_proxy()
        original = caddyfile.read_bytes()
        proxy["calls"].clear()

        self.delete_with_network_failure(project)
        self.assertIsNone(proxy["state"])
        self.assertEqual(proxy["calls"], [("docker", "rm", "-f", proxy["id"])])

        proxy["calls"].clear()
        refreshed = self.call(dict(op="list"))["projects"][0]
        self.assertEqual(self.delete_project(refreshed)["projects"], [])
        self.assertEqual(proxy["calls"], [])
        self.assertIsNone(proxy["state"])
        self.assertEqual(caddyfile.read_bytes(), original)

    def test_guest_delete_preserves_other_sites_order_and_reloads_existing_removal_on_retry(self):
        project, caddyfile, proxy = self.publish_with_proxy()
        self.add_proxy_site("api", 8780)
        worker = self.add_proxy_site("worker", 8779)
        original = self.g["routes"]("worker", worker)
        header, worker_site, api_site, web_site, end = original.split(b"\n}\n")
        self.assertIn(b"web.example.invalid", web_site)
        expected = b"\n}\n".join([header, worker_site, api_site, end])
        caddyfile.write_bytes(original)
        proxy.update(loaded=original, calls=[])
        reload = tuple(self.g["caddy_reload"](proxy["id"]))

        self.delete_with_network_failure(project)
        self.assertEqual(caddyfile.read_bytes(), expected)
        self.assertEqual(proxy["loaded"], expected)
        self.assertEqual(proxy["calls"], [reload])

        # 설정 파일만 새 값일 때도 실행 중인 프록시에 다시 반영한다.
        proxy.update(loaded=original, calls=[])
        refreshed = next(p for p in self.call(dict(op="list"))["projects"] if p["name"] == "web")
        write = MagicMock(wraps=self.g["write"])
        with patch.dict(self.g, write=write):
            self.assertEqual({p["name"] for p in self.delete_project(refreshed)["projects"]}, {"api", "worker"})
        write.assert_not_called()
        self.assertEqual(caddyfile.read_bytes(), expected)
        self.assertEqual(proxy["loaded"], expected)
        self.assertEqual(proxy["calls"], [reload])

    def test_guest_delete_restores_failed_proxy_update_only_if_file_and_container_still_match(self):
        project, caddyfile, proxy = self.publish_with_proxy()
        worker = self.add_proxy_site("worker", 8779)
        self.configure_delete_resources()
        original = self.g["routes"]("worker", worker)
        others = self.g["routes"]("web", None)
        manual = others.replace(b":8779", b":8780")
        target = proxy["id"]
        reload = self.g["caddy_reload"](target)
        run = self.g["run"]
        self.docker_calls.clear()

        for change, expected in (("none", original), ("file", manual), ("container", others)):
            with self.subTest(change=change):
                caddyfile.write_bytes(original)
                proxy.update(id=target, state="running", loaded=original)
                attempts = []

                def fail_first_reload(args, *rest, **kwargs):
                    if args[3:5] == ["caddy", "reload"]:
                        attempts.append(args)
                        self.assertEqual(kwargs.get("cleanup"), ("proxy", target))
                        if len(attempts) == 1:
                            self.assertEqual(caddyfile.read_bytes(), others)
                            if change == "file":
                                caddyfile.write_bytes(manual)
                            elif change == "container":
                                proxy["id"] = "f" * 64
                            raise self.failure("reload failed")
                    return run(args, *rest, **kwargs)

                error = "reload failed" if change == "none" else self.g["PROXY_CONFLICT"]
                with patch.dict(self.g, run=fail_first_reload), self.assertRaisesRegex(self.failure, error):
                    self.delete_project(project)
                self.assertEqual(attempts, [reload, reload] if change == "none" else [reload])
                self.assertEqual(caddyfile.read_bytes(), expected)
                self.assertEqual(proxy["loaded"], original)
                self.assertEqual(self.destructive_docker_calls(), [])

    def test_guest_publish_protects_neighbor_sites_and_allows_reordered_routes_and_rollback(self):
        _, path, proxy = self.publish_with_proxy()
        previous = self.current()
        worker = self.add_proxy_site("worker", 8779)
        data = self.g["routes"]("worker", worker)
        next_spec = spec() | dict(domain="next.example.invalid", port=8780, https=True)
        proxy["calls"].clear()
        self.actions.clear()
        for edited in (data.replace(b":8779", b":9090"), data.replace(b"admin ", b"# manual\n\tadmin "),
                       data + b"http://extra.example.invalid {\n\treverse_proxy 127.0.0.1:9091\n}\n"):
            path.write_bytes(edited)
            for request in (next_spec, spec()):
                with self.assertRaisesRegex(self.failure, self.g["PROXY_CONFLICT"]):
                    self.change("publish", spec=request.copy())
                self.assertEqual(self.current(), previous)
                self.assertEqual(path.read_bytes(), edited)
                self.assertEqual(proxy["calls"], [])
                self.assertEqual(self.actions, [])
        path.write_bytes(data)
        self.change("publish", spec=next_spec)
        changed = self.current()
        self.assertEqual(changed["port"], 8780)
        self.assertEqual(proxy["loaded"], self.g["routes"]("web", changed))
        path.write_bytes(data)
        with self.assertRaisesRegex(self.failure, self.g["PROXY_CONFLICT"]):
            self.change("rollback", target=previous["release"])
        self.assertEqual(self.current(), changed)
        path.write_bytes(proxy["loaded"])
        self.change("rollback", target=previous["release"])
        self.assertEqual(self.current()["release"], previous["release"])
        self.assertEqual(proxy["loaded"], self.g["routes"]("web", previous))

    def test_guest_publish_detects_edits_before_and_during_container_replacement(self):
        _, path, proxy = self.publish_with_proxy()
        current = self.current()
        target, data = proxy["id"], path.read_bytes()
        for stage in ("prepare", "activate"):
            for edit in ("file", "id"):
                path.write_bytes(data)
                proxy.update(id=target, calls=[])
                self.actions.clear()
                original = self.g[stage]

                def change_proxy(*args, **kwargs):
                    original(*args, **kwargs)
                    if edit == "file":
                        path.write_bytes(data + b"# manual\n")
                    else:
                        proxy["id"] = "f" * 64

                with patch.dict(self.g, {stage: change_proxy}):
                    result = self.change("publish", spec=spec())
                self.assertEqual(result["history"][0]["status"], "실패")
                self.assertEqual(self.current(), current)
                self.assertEqual(path.read_bytes(), data + (b"# manual\n" if edit == "file" else b""))
                self.assertEqual(proxy["calls"], [])
                starts = [a for a in self.actions if a[0] == "up"]
                self.assertEqual(len(starts), 0 if stage == "prepare" else 2)

    def test_guest_publish_restores_exact_original_only_while_its_own_change_is_current(self):
        _, path, proxy = self.publish_with_proxy()
        worker = self.add_proxy_site("worker", 8779)
        saved = self.current()
        original = self.g["routes"]("worker", worker)
        target, run = proxy["id"], self.g["run"]
        request = spec() | dict(domain="next.example.invalid", port=8192)
        updated = self.g["routes"]("web", request)
        for edit in ("none", "file", "id"):
            proxy.update(id=target, loaded=original)
            path.write_bytes(original)
            attempts = []

            def fail_reload(args, *rest, **kw):
                if args[3:5] == ["caddy", "reload"]:
                    attempts.append(args)
                    if len(attempts) == 1:
                        if edit == "file":
                            path.write_bytes(updated + b"# manual\n")
                        elif edit == "id":
                            proxy["id"] = "f" * 64
                        raise self.failure("reload failed")
                return run(args, *rest, **kw)

            with patch.dict(self.g, run=fail_reload):
                result = self.change("publish", spec=request.copy())
            self.assertEqual(result["history"][0]["status"], "실패")
            self.assertEqual(self.current(), saved)
            self.assertEqual(attempts, [self.g["caddy_reload"](target)] * (2 if edit == "none" else 1))
            expected = {"none": original, "file": updated + b"# manual\n", "id": updated}
            self.assertEqual(path.read_bytes(), expected[edit])

    def test_guest_publish_recovers_only_its_own_new_proxy_after_failed_boot(self):
        _, caddyfile, proxy = self.publish_with_proxy()
        site = spec() | {"domain": "web.example.invalid", "port": 8778}
        wanted, target = caddyfile.read_bytes(), proxy["id"]
        edited = wanted.replace(b":8778", b":8779")
        original = b"# unused original Caddyfile\n"
        self.change("publish", spec=spec())
        run = self.g["run"]
        root = self.g["ROOT"]
        cases = (("exited", None), ("restarting", None), ("exited", "container"), ("exited", "file"))

        for state, mutation in cases:
            with self.subTest(state=state, mutation=mutation):
                previous = original if state == "restarting" else None
                proxy.update(id=target, state=None, loaded=None, calls=[])
                caddyfile.unlink(missing_ok=True)
                if previous is not None:
                    caddyfile.write_bytes(previous)
                backups = set(root.glob("Caddyfile.previous-*"))

                def fail_ready(args, *rest, **kwargs):
                    if args == self.g["caddy_ready"](target):
                        self.assertEqual(kwargs.get("cleanup"), ("proxy", target))
                        proxy["state"] = state
                        if mutation == "container":
                            proxy["id"] = "f" * 64
                        elif mutation == "file":
                            caddyfile.write_bytes(edited)
                        raise self.failure("Caddy 기동 확인 실패")
                    return run(args, *rest, **kwargs)

                with patch.dict(self.g, run=fail_ready):
                    failed = self.change("publish", spec=site.copy())
                self.assertEqual(failed["history"][0]["status"], "실패")
                self.assertEqual(failed["config"]["domain"], "")
                created = set(root.glob("Caddyfile.previous-*")) - backups
                self.assertEqual([path.read_bytes() for path in created], [original] if previous else [])
                removals = [cmd for cmd in proxy["calls"] if cmd[:2] == ("docker", "rm")]
                self.assertEqual(removals, [] if mutation else [("docker", "rm", "-f", target)])
                self.assertEqual(proxy["state"], state if mutation else None)
                self.assertEqual(proxy["id"], "f" * 64 if mutation == "container" else target)
                expected = {"file": edited, "container": wanted}.get(mutation, previous)
                self.assertEqual(caddyfile.read_bytes() if caddyfile.exists() else None, expected)

                if mutation is None:
                    retried = self.change("publish", spec=site.copy())
                    self.assertEqual(retried["history"][0]["status"], "성공")
                    self.assertEqual(proxy["loaded"], wanted)
                    self.change("publish", spec=spec())

    def test_guest_redeploy_restores_last_proxy_site_after_partial_delete(self):
        project, caddyfile, proxy = self.publish_with_proxy()
        expected = caddyfile.read_bytes()
        self.delete_with_network_failure(project)
        self.assertIsNone(proxy["state"])
        self.assertIsNone(proxy["loaded"])
        self.assertEqual(self.call(dict(op="list"))["projects"][0]["runtime"], "missing")

        restored = self.change("redeploy")
        self.assertEqual(restored["history"][0]["status"], "성공")
        self.assertEqual(restored["runtime"], "running")
        self.assertEqual(proxy["state"], "running")
        self.assertEqual(proxy["loaded"], expected)

    def test_guest_redeploy_restores_only_missing_site_and_preserves_other_blocks(self):
        _, caddyfile, proxy = self.publish_with_proxy()
        neighbor = self.add_proxy_site("worker", 8779)
        active = self.current()
        other = self.g["routes"]("web", None)
        caddyfile.write_bytes(other)
        proxy["loaded"] = other

        self.assertEqual(self.change("redeploy")["history"][0]["status"], "성공")
        self.assertEqual(proxy["loaded"], self.g["routes"]("web", active))
        # 다른 사이트를 나중에 편집하면 블록 순서만 달라질 수 있다.
        reordered = self.g["routes"]("worker", neighbor)
        self.assertNotEqual(reordered, proxy["loaded"])
        caddyfile.write_bytes(reordered)
        self.assertEqual(self.change("redeploy")["history"][0]["status"], "성공")
        self.assertEqual(proxy["loaded"], reordered)

    def test_guest_redeploy_refuses_to_start_a_proxy_on_occupied_ports(self):
        _, caddyfile, proxy = self.publish_with_proxy()
        proxy.update(state=None, loaded=None)
        previous = caddyfile.read_bytes()
        before = self.actions.copy()
        probe = self.g["socket"].socket.return_value.__enter__.return_value
        probe.bind.side_effect = [None, OSError("busy")]
        self.assertEqual(self.change("redeploy")["history"][0]["status"], "실패")
        self.assertEqual(self.actions, before)
        self.assertIsNone(proxy["state"])
        self.assertEqual(caddyfile.read_bytes(), previous)

    def test_guest_redeploy_checks_saved_destination_before_accessing_proxy(self):
        current = dict(spec(), domain="web.example.invalid", port=8778)
        edge = MagicMock()
        with patch.dict(self.g, edge_container=edge):
            for damaged in ({"domain": "not a domain"}, {"https": "false"},
                            {"port": 0}, {"port": "8778"}, {"port": 65536}):
                with self.subTest(damaged=damaged), self.assertRaisesRegex(self.failure, "도메인과 포트"):
                    self.g["guest_redeploy_proxy"]("web", current | damaged)
        edge.assert_not_called()

    def test_guest_redeploy_records_proxy_reload_failure(self):
        _, _, proxy = self.publish_with_proxy()
        run = self.g["run"]
        router = proxy["id"]
        reason = "도메인 및 인증서 설정 반영 실패"

        def fail_reload(args, *rest, **kwargs):
            if args[1:5] == ["exec", router, "caddy", "reload"]:
                raise self.failure(reason)
            return run(args, *rest, **kwargs)

        with patch.dict(self.g, run=fail_reload):
            project = self.change("redeploy")
        event = project["history"][0]
        self.assertEqual(project["runtime"], "running")
        self.assertEqual(event["status"], "실패")
        self.assertIn(reason, self.call(dict(op="log", name="web", target=event["id"]))["log"])

    def test_guest_redeploy_rejects_replacement_even_if_file_and_state_match(self):
        _, path, proxy = self.publish_with_proxy()
        previous = path.read_bytes()
        proxy["calls"].clear()
        activate = self.g["activate"]

        def replace(*args, **kwargs):
            activate(*args, **kwargs)
            proxy["id"] = proxy["id"][:-1] + "f"

        with patch.dict(self.g, activate=replace):
            event = self.change("redeploy")["history"][0]
        self.assertEqual(event["status"], "실패")
        self.assertEqual(proxy["calls"], [])
        self.assertEqual(path.read_bytes(), previous)
        self.assertIn("재배포 중 프록시가 변경", self.call(dict(op="log", name="web", target=event["id"]))["log"])

    def test_guest_redeploy_starts_only_the_confirmed_single_router(self):
        _, path, proxy = self.publish_with_proxy()
        target, previous = proxy["id"], path.stat().st_ino
        proxy.update(state="exited", calls=[])
        self.assertEqual(self.change("redeploy")["history"][0]["status"], "성공")
        self.assertEqual(proxy["calls"], [("docker", "start", target), tuple(self.g["caddy_ready"](target)),
                                          tuple(self.g["caddy_reload"](target))])
        self.assertEqual(path.stat().st_ino, previous)
        for invalid, state in ((target[:12], "running"), (target, "paused"), (target, "restarting")):
            proxy.update(id=invalid, state=state, calls=[])
            before = self.actions.copy()
            self.assertEqual(self.change("redeploy")["history"][0]["status"], "실패")
            self.assertEqual(self.actions, before)
            self.assertEqual(proxy["calls"], [])

    def test_guest_redeploy_restores_neighbor_only_rules_after_failed_reload(self):
        _, path, proxy = self.publish_with_proxy()
        self.add_proxy_site("worker", 8779)
        before = self.g["routes"]("web", None)
        path.write_bytes(before)
        proxy.update(loaded=before, calls=[])
        run = self.g["run"]
        reload = self.g["caddy_reload"](proxy["id"])

        def first_fails(args, *rest, **kwargs):
            if args == reload and path.read_bytes() != before:
                raise self.failure("도메인 및 인증서 설정 반영 실패")
            return run(args, *rest, **kwargs)

        with patch.dict(self.g, run=first_fails):
            self.assertEqual(self.change("redeploy")["history"][0]["status"], "실패")
        self.assertEqual(path.read_bytes(), before)
        self.assertEqual(proxy["calls"], [tuple(reload)])
        self.assertEqual(proxy["loaded"], before)

    def test_guest_redeploy_preserves_manual_proxy_changes(self):
        _, caddyfile, proxy = self.publish_with_proxy()
        loaded = proxy["loaded"]
        manual = loaded.replace(b":8778", b":8779")
        caddyfile.write_bytes(manual)
        before = self.actions.copy()

        redeployed = self.change("redeploy")
        self.assertEqual(redeployed["history"][0]["status"], "실패")
        self.assertEqual(self.actions, before)
        self.assertEqual(caddyfile.read_bytes(), manual)
        self.assertEqual(proxy["loaded"], loaded)

    def test_guest_redeploy_preserves_proxy_changes_during_container_replacement(self):
        _, caddyfile, proxy = self.publish_with_proxy()
        loaded = proxy["loaded"]
        manual = loaded.replace(b":8778", b":8779")
        activate = self.g["activate"]

        def edit_after_activate(*args, **kwargs):
            activate(*args, **kwargs)
            caddyfile.write_bytes(manual)

        with patch.dict(self.g, activate=edit_after_activate):
            redeployed = self.change("redeploy")
        self.assertEqual(redeployed["history"][0]["status"], "실패")
        self.assertEqual(self.actions[-1], ("up", redeployed["config"]["release"], True))
        self.assertEqual(caddyfile.read_bytes(), manual)
        self.assertEqual(proxy["loaded"], loaded)

    def test_guest_start_and_stop_leave_proxy_untouched(self):
        _, caddyfile, proxy = self.publish_with_proxy()
        expected = proxy["loaded"]
        prepare_proxy = MagicMock()
        with patch.dict(self.g, guest_redeploy_proxy=prepare_proxy):
            self.assertEqual(self.change("stop")["runtime"], "stopped")
            self.assertEqual(self.change("start")["runtime"], "running")
        prepare_proxy.assert_not_called()
        self.assertEqual(proxy["state"], "running")
        self.assertEqual(proxy["loaded"], expected)
        self.assertEqual(caddyfile.read_bytes(), expected)

    def check_volume_change_during_delete(self, *, recreated):
        project = self.change("publish", spec=spec())
        self.configure_delete_resources()

        def change_after_detach(args, *rest, **kwargs):
            result = self.run_cmd(args, *rest, **kwargs)
            if args[:3] == ["docker", "network", "rm"]:
                if recreated:
                    self.volume_created = "2026-01-02T00:00:00Z"
                else:
                    self.volume_users = ["e" * 64]
            return result

        with patch.dict(self.g, run=change_after_detach), self.assertRaisesRegex(self.failure, "볼륨"):
            self.delete_project(project, delete_volumes=True, delete_images=True)

        self.assertEqual(self.rows, [])
        self.assertEqual(self.network_names, [])
        self.assertTrue((self.base / "current.json").is_file())
        self.assertEqual(self.volume_names, ["hsp-web_store"])
        self.assertFalse(self.source_image_removed)
        self.assertFalse(any(cmd[1:3] == ("volume", "rm") for cmd in self.docker_calls))

    def test_guest_delete_rechecks_creation_time_for_same_name_volume(self):
        self.check_volume_change_during_delete(recreated=True)

    def test_guest_delete_rechecks_volume_users_after_container_removal(self):
        self.check_volume_change_during_delete(recreated=False)

    def test_guest_delete_retry_does_not_reuse_image_option_after_volume_removal(self):
        project = self.change("publish", spec=spec())
        self.configure_delete_resources()

        def fail_source_removal(args, *rest, **kwargs):
            if args[:3] == ["docker", "image", "rm"] and args[-1] == self.source_image_tag:
                raise self.failure("image busy")
            return self.run_cmd(args, *rest, **kwargs)

        with patch.dict(self.g, run=fail_source_removal), self.assertRaisesRegex(self.failure, "image busy"):
            self.delete_project(project, delete_volumes=True, delete_images=True)

        self.assertEqual(self.volume_names, [])
        self.assertFalse(self.source_image_removed)
        self.assertTrue((self.base / "current.json").is_file())
        before_retry = self.destructive_docker_calls()
        refreshed = self.call(dict(op="list"))["projects"][0]
        result = self.delete_project(refreshed, delete_volumes=False, delete_images=False)

        self.assertEqual(result["projects"], [])
        self.assertFalse(self.base.exists())
        self.assertEqual(self.destructive_docker_calls(), before_retry)
        self.assertFalse(self.source_image_removed)
        self.assertIn(self.source_image_tag, self.delete_image_tags)

    def test_guest_delete_blocks_when_deploy_lock_is_held(self):
        project = self.change("publish", spec=spec())
        self.configure_delete_resources()
        before = self.destructive_docker_calls()
        with (self.g["ROOT"] / "deploy.lock").open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            with self.assertRaises(self.failure):
                self.delete_project(project)

        self.assertTrue(self.base.exists())
        self.assertEqual(self.destructive_docker_calls(), before)

    def test_guest_delete_rejects_path_traversal_without_deleting_outside_data(self):
        outside = self.home / "outside-project-data"
        outside.mkdir()
        g = {"__name__": "isolated"}
        exec(source(), g)

        with self.assertRaises(g["Failure"]):
            g["handle"](dict(op="delete", name="../outside-project-data",
                             generation="", last_event="fixture-event"))

        self.assertTrue(outside.is_dir())

    def test_guest_delete_is_rejected_by_non_guest_handler(self):
        g = {"__name__": "isolated"}
        exec(source().replace('GUEST_HOST = "fixture"', "GUEST_HOST = None", 1), g)
        before = g["ROOT"].exists()

        with self.assertRaises(g["Failure"]):
            g["handle"](dict(op="delete", name="web", generation="", last_event="fixture-event"))

        self.assertEqual(g["ROOT"].exists(), before)


if __name__ == "__main__":
    unittest.main()
