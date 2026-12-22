"""Side-file test for commonshell_bridge.py, on tests/fake_editor.py.

Run: python3 apps/unreal-mcp/plugin/CommonshellUnreal/Content/Python/commonshell_bridge.test.py
"""
import json
import os
import pathlib
import stat
import sys
import tempfile
import threading
import unittest
import urllib.error
import urllib.request

sys.dont_write_bytecode = True
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[4] / "tests"))
import fake_editor as fake

import commonshell_bridge as bridge


class Bridge(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        fake.reset(self.dir.name)

    def tearDown(self):
        bridge.stop()
        self.dir.cleanup()

    def ok(self, op, **args):
        r = bridge.run(op, args)
        self.assertTrue(r["ok"], r)
        json.dumps(r)
        return r["result"]

    def refused(self, op, **args):
        r = bridge.run(op, args)
        self.assertFalse(r["ok"], r)
        return r["error"]

    def cube(self, label="Box", **more):
        return self.ok("spawn", what="/Engine/BasicShapes/Cube", label=label, **more)

    def test_u3_lists_and_reads(self):
        self.cube(location={"x": 100})
        self.ok("spawn", what="PointLight", label="Lamp")
        self.assertEqual([a["label"] for a in self.ok("actors", query="lamp")["actors"]], ["Lamp"])
        box = self.ok("actor", label="Box", properties=["hidden", "static_mesh_component.static_mesh"])
        self.assertEqual(box["location"], {"x": 100, "y": 0, "z": 0})
        self.assertEqual(box["properties"], {"hidden": False, "static_mesh_component.static_mesh": "/Engine/BasicShapes/Cube.Cube"})
        self.assertEqual(self.ok("assets", folder="/Engine", query="cube")["total"], 1)

    def test_u4_changes_are_one_undo_step_each(self):
        self.cube()
        self.ok("set_actor", label="Box", location={"z": 50}, properties={"hidden": True})
        self.assertEqual(self.ok("actor", label="Box", properties=["hidden"])["properties"]["hidden"], True)
        self.ok("delete_actor", label="Box")
        self.assertEqual(fake.S.undo, ["Commonshell: add Box", "Commonshell: change Box", "Commonshell: delete Box"])

    def test_u4_moving_one_axis_keeps_the_others(self):
        self.cube(location={"x": 1, "y": 2})
        self.assertEqual(self.ok("set_actor", label="Box", location={"z": 3})["location"], {"x": 1, "y": 2, "z": 3})

    def test_u4_a_spawn_that_fails_leaves_nothing_behind(self):
        self.refused("spawn", what="/Engine/BasicShapes/Cube", label="Box", material="/Game/None")
        self.refused("spawn", what="Dragon", label="D")
        self.assertEqual(fake.S.actors, [])

    def test_u4_labels_stay_unique(self):
        self.cube()
        self.assertIn("already labelled", self.refused("spawn", what="PointLight", label="Box"))
        self.assertIn("0 actors", self.refused("delete_actor", label="Nope"))

    def test_u5_material(self):
        self.ok("create_material", path="/Game/M_Glow", color={"r": 1, "g": 0.5, "b": 0}, glow=10)
        pins = {pin: props["default_value"] for pin, props in fake.pins}
        self.assertEqual(sorted(pins), ["color", "glow", "metallic", "roughness"])
        self.assertEqual((pins["glow"].r, pins["glow"].g), (10, 5))
        self.cube(material="/Game/M_Glow")
        self.assertEqual(self.ok("actor", label="Box", properties=["static_mesh_component.material"])["properties"], {"static_mesh_component.material": "/Game/M_Glow"})

    def test_u5_blueprint_with_defaults(self):
        self.ok("create_blueprint", path="/Game/BP_Lamp", parent="PointLight", defaults={"hidden": True})
        self.assertTrue(fake.defaults[fake.PointLight].props["hidden"])

    def test_u5_never_overwrites_an_asset(self):
        self.ok("create_material", path="/Game/M")
        self.assertIn("already exists", self.refused("create_material", path="/Game/M"))
        self.assertIn("/Game/", self.refused("create_blueprint", path="/Engine/BP"))

    def test_u6_play_reads_the_game_and_blocks_edits(self):
        self.cube()
        self.ok("play", action="start")
        fake.tick()
        self.assertTrue(self.ok("status")["playing"])
        self.assertEqual(self.ok("actors")["world"], "game")
        self.assertIn("playing", self.refused("delete_actor", label="Box"))
        self.ok("play", action="stop")
        fake.tick()
        self.assertFalse(self.ok("status")["playing"])

    def test_unsaved_level_is_kept_unless_told(self):
        self.cube()
        self.assertIn("unsaved", self.refused("level", action="open", path="/Game/Maps/B"))
        self.ok("level", action="save")
        self.assertEqual(self.ok("level", action="open", path="/Game/Maps/B")["level"], "/Game/Maps/B")
        self.cube()
        self.ok("level", action="open", path="/Game/Maps/C", discard=True)

    def test_python_gives_output_and_result_and_survives_errors(self):
        self.assertEqual(self.ok("python", code="print('hi')\nresult = [1, unreal.Vector(x=2)]"), {"output": "hi\n", "result": [1, {"x": 2, "y": 0, "z": 0}]})
        self.assertIn("ZeroDivisionError", self.refused("python", code="1/0"))
        self.assertIn("unknown op", self.refused("nope"))

    def post(self, port, token, body=b'{"op":"status"}'):
        out = []

        def go():
            req = urllib.request.Request(f"http://127.0.0.1:{port}/", body, {"X-Commonshell-Token": token})
            try:
                out.append((200, json.load(urllib.request.urlopen(req, timeout=5))))
            except urllib.error.HTTPError as e:
                out.append((e.code, json.load(e)))

        t = threading.Thread(target=go)
        t.start()
        while t.is_alive():
            fake.tick()
            t.join(0.01)
        return out[0]

    def test_only_this_computer_with_the_token(self):
        bridge.start()
        file = pathlib.Path(bridge.bridge_file())
        first = json.loads(file.read_text())
        if os.name == "posix":
            self.assertEqual(stat.S_IMODE(file.stat().st_mode), 0o600)
        self.assertEqual(bridge._server.server_address[0], "127.0.0.1")
        self.assertEqual(self.post(first["port"], "wrong")[0], 403)
        self.assertEqual(self.post(first["port"], "")[0], 403)
        self.assertEqual(self.post(first["port"], first["token"], b"[]")[0], 400)
        self.assertEqual(self.post(first["port"], first["token"])[1]["result"]["project"], "Demo")
        bridge.start()
        self.assertNotEqual(json.loads(file.read_text())["token"], first["token"], "a new token each start")


if __name__ == "__main__":
    unittest.main()
