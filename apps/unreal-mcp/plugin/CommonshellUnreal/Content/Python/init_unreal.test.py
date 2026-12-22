"""Side-file test for init_unreal.py: starting the editor starts the bridge.

Run: python3 apps/unreal-mcp/plugin/CommonshellUnreal/Content/Python/init_unreal.test.py
"""
import pathlib
import sys
import tempfile

sys.dont_write_bytecode = True
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[4] / "tests"))
import fake_editor as fake

with tempfile.TemporaryDirectory() as root:
    fake.reset(root)
    import commonshell_bridge
    import init_unreal  # noqa: F401

    assert pathlib.Path(root, "Saved/Commonshell/bridge.json").exists()
    assert len(fake.S.ticks) == 1
    commonshell_bridge.stop()
    assert not fake.S.ticks
print("ok")
