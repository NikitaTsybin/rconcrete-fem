"""Run the ignored Rust editor test against an ephemeral loopback MCP relay."""
import json
import os
import subprocess
import sys
import time
from pathlib import Path

from test_relay import Exchange
import relay


def exercise(client, code, grant=None):
    sid = client.rpc(None, "initialize", protocolVersion="2025-06-18",
                     capabilities={}, clientInfo=dict(name="live-test", version="1"))
    try:
        def invoke(name, **args):
            answer = client.call(sid, "fem_" + name, **args)
            if answer["isError"]:
                raise RuntimeError((name, answer["content"]))
            return answer["structuredContent"]

        invoke("connect", code=code)
        initial = invoke("project")
        assert not any(initial["permissions"].values()) and not initial["objects"], initial
        case = invoke("model", kind="cases")["items"][0]["id"]
        combo = invoke("model", kind="combinations")["items"][0]["id"]
        points = [[0, 0], [2000, 0], [2000, 2000], [0, 2000]]
        slab = dict(kind="slab", points_mm=points, thickness_mm=200, name="Плита MCP")
        assert client.call(sid, "fem_create", revision=initial["revision"], objects=[slab])["isError"]
        if grant:
            grant()
        revision = initial["revision"]
        floor = invoke("add_floor", revision=revision, height_mm=3100)
        assert floor["revision"] != revision
        assert client.call(sid, "fem_create", revision=revision, objects=[slab])["isError"]
        created = invoke("create", revision=floor["revision"], objects=[
            slab, dict(kind="line_support", points_mm=points[:2], restraint_mask=63),
            dict(kind="area_load", points_mm=points, case_id=case, intensity=5)])
        rows = invoke("model", kind="objects")["items"]
        assert [r["object"]["id"] for r in rows] == created["created"]
        assert rows[0]["object"]["name"] == "Плита MCP"
        for action, key in [("intersect","intersections_ready"),("mesh","can_solve"),("solve","current_results")]:
            params = {"step_mm": 500} if action == "mesh" else {}
            invoke("start", action=action, revision=invoke("project")["revision"], **params)
            deadline = time.monotonic() + 45
            while time.monotonic() < deadline:
                state = invoke("status")
                if not state["busy"]:
                    break
                time.sleep(0.1)
            assert state[key] and not state["busy"], state
        nodes = invoke("mesh", kind="nodes")["items"]
        summary = invoke("results", kind="summary")["items"][0]
        assert abs(abs(summary["applied_kn"]) - 20.0) < 1e-6, summary
        assert abs(summary["balance_kn"]) < 1e-5, summary
        raw = invoke("results", kind="nodes", case_id=case)["items"]
        combined = invoke("results", kind="nodes", combination_id=combo, variant="Design")["items"]
        assert len(nodes) == len(raw) == len(combined) and len(nodes)>3
        assert max(abs(v["w_mm"]) for v in raw)>0
        assert all(abs(x["w_mm"]-y["w_mm"])<1e-9 for x,y in zip(raw,combined))
        sections = invoke("sections", kind="plate", object_id=created["created"][0])
        index = sections["sections"][0]["section_index"]
        forces = invoke("forces", section_index=index, combination_id=combo)
        assert forces["section"]["object_id"] == created["created"][0]
        design = invoke("design", section_index=index)
        areas = design["areas_cm2_m"]
        check = invoke("check", section_index=index, areas_cm2_m=areas)
        assert design["passed"] and check["passed"], check
        strip = invoke("ndm_strip", section_index=index, combination_id=combo, angle_deg=90, areas_cm2_m=areas)
        assert strip["width_mm"] == 1000 and strip["height_mm"] == 200
        assert all(abs(x-y)<1e-7 for x,y in zip(areas[2:],strip["areas_bottom_top_cm2"]))
        print(json.dumps({"nodes":len(nodes), "summary":summary,
                          "max_abs_w_mm":max(abs(v["w_mm"]) for v in raw),
                          "areas":areas, "ndm_y":strip["design"]}))
    finally:
        client.request("mcp", method="DELETE", **{"Mcp-Session-Id": sid})


def main(exe):
    client = Exchange()
    client.setUp()
    try:
        port = client.server.server_port
        with subprocess.Popen([exe, "--ignored", "live_editor_over_http", "--nocapture"],
                              env={**os.environ, "FEM_TEST_RELAY_PORT":str(port)}) as proc:
            try:
                deadline = time.monotonic() + 35
                while time.monotonic()<deadline and proc.poll() is None:
                    with relay.relay.cv:
                        if relay.relay.rooms:
                            code = next(iter(relay.relay.rooms.values())).code
                            break
                    time.sleep(.05)
                else:
                    raise TimeoutError("No live editor")
                exercise(client, code)
                if proc.wait(timeout=20):
                    raise RuntimeError("Editor test failed")
            finally:
                if proc.poll() is None:
                    proc.terminate()
    finally:
        client.doCleanups()


if __name__ == "__main__":
    main(str(Path(sys.argv[1]).resolve(strict=True)))
