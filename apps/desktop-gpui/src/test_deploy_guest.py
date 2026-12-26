"""실제 SSH·Docker·systemd에 접근하지 않고 게스트 배포 흐름을 검사한다."""
import fcntl
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch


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

    def run_cmd(self, args, title, log=None, *extra, **kw):
        if log is not None:
            log.append(title)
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
                return "some-id" if self.rows else ""
            return "\n".join(json.dumps(["hsp-web", *row]) for row in self.rows)
        elif args[1] in ("network", "volume"):
            if args[1] == "volume" and self.foreign_volume:
                return "hsp-web_store" if args[2] == "ls" else "not-owned"
        elif args[1] == "image":
            if "{{.Id}}" in args:
                return self.image
            return json.dumps(dict(id=self.image, refs=["test@" + self.image]))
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

    def test_listing_and_branch_query_create_no_project(self):
        self.assertEqual(self.call(dict(op="list")), {"projects": []})
        self.assertEqual(self.call(dict(op="branches", source=spec("git")["source"])), {"branches": ["main"]})
        self.assertFalse(self.g["ROOT"].exists())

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


if __name__ == "__main__":
    unittest.main()
