import json
from threading import Thread
import unittest
from urllib.error import HTTPError
from urllib.request import ProxyHandler, Request, build_opener

from server import PREFIX, make_server


class RelayTest(unittest.TestCase):
    def setUp(self):
        self.server = make_server("127.0.0.1", 0, max_bytes=256, max_sessions=1)
        self.thread = Thread(target=self.server.serve_forever, kwargs={"poll_interval": 0.01})
        self.thread.start()
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.thread.join)
        self.addCleanup(self.server.shutdown)
        self.opener = build_opener(ProxyHandler({}))
        self.url = f"http://127.0.0.1:{self.server.server_port}{PREFIX}"
        status, self.credentials = self.request("POST", "/sessions")
        self.assertEqual(status, 201)
        self.session = "/sessions/" + self.credentials["code"]

    def request(self, method, path, body=None, *, owner=False, headers=None):
        headers = dict(headers or {})
        if owner:
            headers["Authorization"] = "Bearer " + self.credentials["token"]
        data = None
        if body is not None:
            headers["Content-Type"] = "application/json"
            data = json.dumps(body).encode()
        req = Request(self.url + path, data=data, headers=headers, method=method)
        try:
            response = self.opener.open(req, timeout=3)
        except HTTPError as error:
            response = error
        with response:
            payload = response.read()
            return response.code, json.loads(payload) if payload else None

    def test_publish_and_acknowledge(self):
        path = self.session + "/model"
        changes = self.session + "/changes"
        first = {"revision": 0, "model": {"members": []}}
        self.assertEqual(self.request("GET", path)[0], 404)
        self.assertEqual(self.request("GET", changes, owner=True), (204, None))
        self.assertEqual(self.request("PUT", path, first)[0], 401)
        self.assertEqual(self.request("PUT", path, first, owner=True), (200, {"revision": 1}))
        self.assertEqual(self.request("PUT", path, first, owner=True), (200, {"revision": 1}))
        proposal = {"revision": 1, "model": {"members": [{"id": "id"}]}}
        status, accepted = self.request("POST", changes, proposal)
        self.assertEqual(status, 202)
        self.assertEqual(self.request("GET", changes, owner=True), (200, {**proposal, **accepted}))
        self.assertEqual(self.request("POST", changes, proposal)[0], 409)
        self.assertEqual(self.request("PUT", path, proposal, owner=True)[0], 409)
        self.assertEqual(self.request("GET", path), (200, {**first, "revision": 1}))
        self.assertEqual(
            self.request("PUT", path, {**proposal, **accepted}, owner=True),
            (200, {"revision": 2}),
        )
        self.assertEqual(self.request("GET", path), (200, {**proposal, "revision": 2}))
        self.assertEqual(self.request("PUT", path, {**proposal, **accepted}, owner=True), (200, {"revision": 2}))
        self.assertEqual(self.request("POST", changes, proposal)[0], 409)
        self.assertEqual(self.request("GET", changes, owner=True), (204, None))

    def test_live_snapshot_and_idempotent_retry_before_and_after_ack(self):
        path = self.session + "/model"
        changes = self.session + "/changes"
        model = {"project_id": "project", "document_id": "document", "walls": []}
        self.assertEqual(self.request("PUT", path, {"revision": 0, "model": model}, owner=True)[0], 200)
        status, snapshot = self.request("GET", self.session + "/live-model")
        self.assertEqual((status, snapshot["pending"]), (200, False))
        changed = {**model, "walls": [{"id": "wall", "x": 100}]}
        proposal = {"revision": 1, "model": changed, "operation_id": "same-network-operation"}
        accepted = self.request("POST", changes, proposal)
        self.assertEqual(accepted[0], 202)
        self.assertTrue(self.request("GET", self.session + "/live-model")[1]["pending"])
        self.assertEqual(self.request("POST", changes, proposal), accepted)
        self.assertEqual(self.request("PUT", path, {**proposal, **accepted[1]}, owner=True)[0], 200)
        self.assertEqual(self.request("POST", changes, proposal), accepted)
        self.assertFalse(self.request("GET", self.session + "/live-model")[1]["pending"])
        self.assertEqual(self.request("GET", path)[1]["revision"], 2)
        self.assertEqual(self.request("POST", changes, {**proposal, "model": model})[0], 409)
        for extra in ({"project_id": "other"}, {"document_id": "other"}):
            self.assertEqual(self.request("POST", changes, {"revision": 2, "model": {**model, **extra}})[0], 409)

    def test_discard_close_and_limits(self):
        path = self.session + "/model"
        changes = self.session + "/changes"
        self.assertEqual(self.request("POST", "/sessions")[0], 503)
        self.assertEqual(self.request("PUT", path, {"model": "x" * 256}, owner=True)[0], 413)
        self.assertEqual(
            self.request("POST", "/sessions", headers={"Origin": "https://foreign.test"})[0],
            403,
        )
        first = {"revision": 0, "model": {}}
        self.assertEqual(self.request("PUT", path, first, owner=True)[0], 200)
        status, accepted = self.request("POST", changes, {**first, "revision": 1})
        self.assertEqual(status, 202)
        discard = changes + "/" + accepted["change_id"]
        self.assertEqual(self.request("DELETE", discard)[0], 401)
        self.assertEqual(self.request("DELETE", discard, owner=True), (204, None))
        self.assertEqual(self.request("GET", changes, owner=True), (204, None))
        self.assertEqual(self.request("DELETE", self.session, owner=True), (204, None))
        self.assertEqual(self.request("GET", path)[0], 404)
        self.assertEqual(self.request("POST", "/sessions")[0], 201)


if __name__ == "__main__":
    unittest.main()
