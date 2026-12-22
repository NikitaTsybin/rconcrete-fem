"""HTTP exchange with a fake editor. No running FEM instance required."""
import http.client
import json
import threading
import unittest
from concurrent.futures import ThreadPoolExecutor

import relay


class Exchange(unittest.TestCase):
    def setUp(self):
        relay.relay = relay.Relay()
        self.server = relay.ThreadingHTTPServer(("127.0.0.1", 0), relay.Handler)
        self.addCleanup(self.server.server_close)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.addCleanup(self.server.shutdown)
        self.pool = ThreadPoolExecutor(2)
        self.addCleanup(self.pool.shutdown)

    def request(self, route, body=None, method="POST", **headers):
        # Allow the relay to report its own 25 s deadline on a cold WASM start.
        conn = http.client.HTTPConnection("127.0.0.1", self.server.server_port, timeout=30)
        try:
            conn.request(method, relay.PREFIX + "/" + route, json.dumps(body or {}),
                         {"Content-Type": "application/json", **headers})
            res = conn.getresponse()
            return res.status, json.loads(res.read() or b"{}"), res.getheader("Mcp-Session-Id")
        finally:
            conn.close()

    def rpc(self, sid, method, **params):
        status, data, new = self.request("mcp", dict(jsonrpc="2.0", id=1, method=method, params=params),
                                         **({"Mcp-Session-Id": sid} if sid else {}))
        self.assertEqual(status, 200)
        return new or data["result"]

    def call(self, sid, name, **args):
        return self.rpc(sid, "tools/call", name=name, arguments=args)

    def test_pairing_and_live_request(self):
        _, editor, _ = self.request("open")
        key = "Bearer " + editor["owner"]
        sid = self.rpc(None, "initialize", protocolVersion="2025-06-18")
        other = self.rpc(None, "initialize")
        names = {t["name"] for t in self.rpc(sid, "tools/list")["tools"]}
        self.assertTrue({"fem_create", "fem_results", "fem_ndm_strip"} <= names)
        self.assertTrue(self.call(sid, "fem_project")["isError"])
        self.assertFalse(self.call(sid, "fem_connect", code=editor["code"])["isError"])
        self.assertTrue(self.call(other, "fem_connect", code=editor["code"])["isError"])
        for revision in ("before", "after"):
            pending = self.pool.submit(self.call, sid, "fem_model", kind="objects")
            _, packet, _ = self.request("poll", Authorization=key)
            self.assertEqual(packet["code"], "")
            self.assertEqual(packet["call"]["arguments"], {"kind": "objects"})
            self.assertTrue(self.call(sid, "fem_status")["isError"])
            body = dict(ticket=packet["call"]["ticket"], result=relay.result({"revision": revision}))
            self.assertEqual(self.request("reply", body, Authorization="Bearer wrong")[0], 410)
            self.assertEqual(self.request("reply", body, Authorization=key)[0], 200)
            self.assertEqual(pending.result()["structuredContent"]["revision"], revision)
        self.assertEqual(self.request("close", Authorization=key)[0], 200)
        self.assertEqual(self.request("mcp", dict(jsonrpc="2.0", id=2, method="ping"), **{"Mcp-Session-Id": sid})[0], 404)

    def test_origin_and_disconnect(self):
        self.assertEqual(self.request("open", Origin="https://untrusted.invalid")[0], 403)
        self.assertEqual(self.request("open", Host="untrusted.invalid")[0], 403)
        _, editor, _ = self.request("open")
        key = "Bearer " + editor["owner"]
        sid = self.rpc(None, "initialize")
        self.call(sid, "fem_connect", code=editor["code"])
        pending = self.pool.submit(self.call, sid, "fem_status")
        self.assertEqual(self.request("poll", Authorization=key)[1]["call"]["name"], "fem_status")
        status, _, _ = self.request("mcp", method="DELETE", **{"Mcp-Session-Id": sid})
        self.assertEqual(status, 204)
        self.assertTrue(pending.result()["isError"])
        self.assertEqual(self.request("poll", Authorization=key)[0], 410)


if __name__ == "__main__":
    unittest.main()
