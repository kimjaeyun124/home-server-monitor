"""운영 Docker와 SSH 없이 G10 커넥터 작업 경계를 확인한다."""
import json
from pathlib import Path
from types import SimpleNamespace
import tempfile
import unittest
from unittest.mock import patch

import tunnel_g10 as helper

TID = "acde070d-8c4c-4f0d-9c18-90ce0f12ff11"
CID = "a" * 64
TOKEN = "not-a-real-token-123456"


def managed():
    return {
        "Id": CID, "Name": "/hsm-cloudflared-" + TID,
        "Config": {"Image": helper.IMAGE, "Labels": {helper.LABEL: TID}},
        "HostConfig": {"NetworkMode": "host"},
        "State": {"Running": True, "Status": "running", "StartedAt": "2025-01-01T12:00:01.000Z"},
    }


class Connector(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.home = Path(temp.name)
        for key, context in [
            ("docker", patch.object(helper, "docker")),
            ("home_patch", patch.object(Path, "home", return_value=self.home)),
            ("process", patch.object(helper.subprocess, "run")),
            ("lock", patch.object(helper.fcntl, "flock")),
        ]:
            setattr(self, key, context.start())
            self.addCleanup(context.stop)

    def test_install_never_uses_token_in_arguments(self):
        self.docker.side_effect = ["", CID, CID, json.dumps([managed()])]
        reply = helper.manage(dict(op="install", id=TID, token=TOKEN))
        self.assertEqual(reply, dict(state="running", id=CID))
        self.assertNotIn(TOKEN, repr(self.docker.call_args_list))
        secret = self.home / ".home-server-tunnels" / (TID + ".token")
        self.assertEqual(secret.read_text(), TOKEN)
        self.assertEqual(secret.stat().st_mode & 0o777, 0o600)
        self.assertIn("--token-file", self.docker.call_args_list[1].args)

    def test_foreign_name_or_replaced_id_cannot_be_stopped(self):
        obj = managed()
        foreign = managed()
        foreign["Config"]["Labels"] = {}
        for info in (obj, foreign):
            self.docker.side_effect = [CID, json.dumps([info])]
            with self.assertRaises(ValueError):
                helper.manage(dict(op="stop", id=TID, expected="b" * 64))
        self.assertTrue(all(c.args[0] == "container" for c in self.docker.call_args_list))

    def test_running_connector_cannot_be_removed(self):
        self.docker.side_effect = [CID, json.dumps([managed()])]
        with self.assertRaises(ValueError):
            helper.manage(dict(op="remove", id=TID, expected=CID))
        self.assertEqual(self.docker.call_count, 2)

    def test_validate_live_connector_and_container_loopback_mapping(self):
        app = {"Id": "b" * 64, "State": {"Running": True}, "NetworkSettings": {
            "Ports": {"80/tcp": [{"HostIp": "127.0.0.1", "HostPort": "8888"}]}}}
        self.process.return_value = SimpleNamespace(stdout=b"", stderr=("Generated Connector ID: " + TID).encode())
        req = dict(op="verify", connector=TID, id=TID, container=app["Id"], port=8888)
        self.docker.side_effect = [CID, json.dumps([managed()]), json.dumps([app])]
        self.assertEqual(helper.manage(req)["id"], CID)
        for change in (dict(connector="unexpected"), dict(port=8080), dict(container="bad id")):
            self.docker.side_effect = [CID, json.dumps([managed()]), json.dumps([app])]
            with self.assertRaises(ValueError):
                helper.manage({**req, **change})

    def test_failed_install_never_leaves_unowned_token(self):
        self.docker.side_effect = ["", RuntimeError(), ""]
        with self.assertRaises(RuntimeError):
            helper.manage(dict(op="install", id=TID, token=TOKEN))
        self.assertFalse(list(self.home.rglob("*.token")))


if __name__ == "__main__":
    unittest.main()
