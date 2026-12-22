"""A stand-in for the Unreal editor: a fake `unreal` module with the calls the
bridge makes, and an editor loop. Signatures follow Epic's Python API (UE 5.6).
It proves our side of the contract, not Unreal's behaviour.

Run: python3 fake_editor.py <project dir>   (server.test.mjs does)
"""
import os
import pathlib
import sys
import time
import types

PY = pathlib.Path(__file__).resolve().parent.parent / "plugin/CommonshellUnreal/Content/Python"
u = types.ModuleType("unreal")
S = types.SimpleNamespace(root="", dirty=False, playing=False, wanted=False, ticks={}, undo=[], assets={}, actors=[], level="/Game/Maps/Demo", shots=[])


def log(text):
    path = pathlib.Path(S.root, "Saved/Logs/Demo.log")
    path.parent.mkdir(parents=True, exist_ok=True)
    with open(path, "a") as f:
        f.write(f"{text}\n")


def struct(name, *fields):
    def init(self, **kw):
        assert set(kw) <= set(fields), kw
        for f in fields:
            setattr(self, f, float(kw.get(f, 0)))
    return type(name, (), {"__init__": init})


u.Vector, u.Rotator = struct("Vector", "x", "y", "z"), struct("Rotator", "roll", "pitch", "yaw")
u.LinearColor = struct("LinearColor", "r", "g", "b", "a")
u.Array = type("Array", (list,), {})


class Object:
    def __init__(self, **props):
        self.props, self.path = props, props.pop("path", "")

    @classmethod
    def static_class(cls):
        return Class(cls)

    def get_class(self):
        return Class(type(self))

    def get_name(self):
        return self.path.rsplit(".", 1)[-1]

    def get_path_name(self):
        return self.path

    def get_editor_property(self, name):
        if name not in self.props:
            raise Exception(f"{type(self).__name__}: Failed to find property '{name}'")
        return self.props[name]

    def set_editor_property(self, name, value):
        self.get_editor_property(name)
        self.props[name] = value


class Class(Object):
    def __init__(self, kind):
        super().__init__(path=kind.__name__)
        self.kind = kind


class ActorComponent(Object): pass
class MeshComponent(ActorComponent):
    def set_material(self, element_index, material): self.props["material"] = material


class Actor(Object):
    def __init__(self, label="", mesh=None):
        super().__init__(path=f"{S.level}:PersistentLevel.{label or 'Actor'}", hidden=False)
        self.label, self.at, self.turn, self.size = label, u.Vector(), u.Rotator(), u.Vector(x=1, y=1, z=1)
        self.parts = [MeshComponent(path="Mesh0", material=None, static_mesh=mesh)] if mesh else []
        if mesh: self.props["static_mesh_component"] = self.parts[0]
    def get_actor_label(self, create_if_none=True): return self.label
    def set_actor_label(self, new_actor_label, mark_dirty=True): self.label = new_actor_label
    def get_actor_location(self): return self.at
    def get_actor_rotation(self): return self.turn
    def get_actor_scale3d(self): return self.size
    def set_actor_location(self, new_location, sweep, teleport): self.at = new_location
    def set_actor_rotation(self, new_rotation, teleport_physics): self.turn = new_rotation
    def set_actor_scale3d(self, new_scale3d): self.size = new_scale3d
    def get_components_by_class(self, component_class=None): return [c for c in self.parts if isinstance(c, component_class)]


class PointLight(Actor): pass
class StaticMeshActor(Actor): pass
class StaticMesh(Object): pass
class Material(Object): pass
class Blueprint(Object): pass
class MaterialFactoryNew(Object): pass
class BlueprintFactory(Object):
    def __init__(self): super().__init__(parent_class=None)
class MaterialExpressionVectorParameter(Object):
    def __init__(self): super().__init__(parameter_name="", default_value=None)
class MaterialExpressionScalarParameter(MaterialExpressionVectorParameter): pass


class EditorActorSubsystem:
    def _add(self, actor, location, rotation):
        actor.at, actor.turn, S.dirty = location, rotation, True
        S.actors.append(actor)
        return actor
    def spawn_actor_from_class(self, actor_class, location, rotation=None, transient=False): return self._add(actor_class.kind(), location, rotation)
    def spawn_actor_from_object(self, object_to_use, location, rotation=None, transient=False): return self._add(StaticMeshActor(mesh=object_to_use), location, rotation)
    def destroy_actor(self, actor_to_destroy):
        S.actors.remove(actor_to_destroy)
        return True


class LevelEditorSubsystem:
    def is_in_play_in_editor(self): return S.playing
    def editor_request_begin_play(self): S.wanted = True
    def editor_request_end_play(self): S.wanted = False
    def save_current_level(self): S.dirty = False; return True
    def load_level(self, asset_path): S.level = asset_path; S.actors.clear(); S.dirty = False; return True
    def new_level(self, asset_path, is_partitioned_world=False): return self.load_level(asset_path)


class UnrealEditorSubsystem:
    def get_editor_world(self): return Object(path=S.level)
    def get_game_world(self): return Object(path=f"{S.level}(game)") if S.playing else None


class ScopedEditorTransaction:
    def __init__(self, desc): self.desc = desc
    def __enter__(self): S.undo.append(self.desc)
    def __exit__(self, *_): return False


class AssetTools:
    def create_asset(self, asset_name, package_path, asset_class, factory, calling_context="None"):
        path = f"{package_path}/{asset_name}"
        S.assets[path] = asset_class.kind(path=path)
        if isinstance(factory, BlueprintFactory):
            S.assets[path].default = factory.props["parent_class"].kind()
        return S.assets[path]


def console(world_context_object, command, specific_player=None):
    log(f"Cmd: {command}")
    if command.startswith("Automation RunTest "):
        log("LogAutomationController: Display: Test Completed. Result={Success} Name={Opens} Path={Demo.Door.Opens}")
        log("LogAutomationController: Error: Test Completed. Result={Fail} Name={Locks} Path={Demo.Door.Locks}")
        log("LogAutomationCommandLine: Display: ...Automation Test Queue Empty 2 tests performed.")


def picture(res_x, res_y, filename, camera=None):
    S.shots.append(filename)
    pathlib.Path(filename).write_bytes(b"\x89PNG\r\n\x1a\nfake")


def libs(**named):
    for name, fns in named.items():
        setattr(u, name, types.SimpleNamespace(**fns))


libs(
    SystemLibrary=dict(get_engine_version=lambda: "5.9.0-fake", get_game_name=lambda: "Demo", get_project_directory=lambda: S.root, execute_console_command=console),
    Paths=dict(project_log_dir=lambda: os.path.join(S.root, "Saved/Logs"), project_saved_dir=lambda: os.path.join(S.root, "Saved"), convert_relative_path_to_full=lambda p, base_path="": os.path.abspath(p)),
    GameplayStatics=dict(get_all_actors_of_class=lambda world, cls: list(S.actors)),
    EditorAssetLibrary=dict(does_asset_exist=lambda p: p in S.assets, load_blueprint_class=lambda p: Class(type(S.assets[p].default)), save_loaded_asset=lambda a: True),
    EditorLoadingAndSavingUtils=dict(get_dirty_map_packages=lambda: [S.level] if S.dirty else []),
    AssetToolsHelpers=dict(get_asset_tools=AssetTools),
    AssetRegistryHelpers=dict(get_asset_registry=lambda: types.SimpleNamespace(get_assets_by_path=lambda package_path, recursive=False: [
        types.SimpleNamespace(package_name=p, asset_class_path=types.SimpleNamespace(asset_name=type(a).__name__)) for p, a in S.assets.items() if p.startswith(package_path)])),
    MaterialEditingLibrary=dict(create_material_expression=lambda m, c, x=0, y=0: c.kind(), connect_material_property=lambda e, out, pin: S.assets and pins.append((pin, e.props)) is None, recompile_material=lambda m: None),
    MaterialProperty=dict(MP_BASE_COLOR="color", MP_METALLIC="metallic", MP_ROUGHNESS="roughness", MP_EMISSIVE_COLOR="glow"),
    BlueprintEditorLibrary=dict(compile_blueprint=lambda b: None),
    AutomationLibrary=dict(take_high_res_screenshot=picture),
)
pins = []
defaults = {}
for kind in (Object, Class, ActorComponent, MeshComponent, Actor, PointLight, StaticMeshActor, StaticMesh, Material, Blueprint, MaterialFactoryNew,
             BlueprintFactory, MaterialExpressionVectorParameter, MaterialExpressionScalarParameter,
             EditorActorSubsystem, LevelEditorSubsystem, UnrealEditorSubsystem, ScopedEditorTransaction):
    setattr(u, kind.__name__, kind)
_subsystems = {}
u.get_editor_subsystem = lambda kind: _subsystems.setdefault(kind, kind())
u.get_default_object = lambda cls: defaults.setdefault(cls.kind, cls.kind())
u.load_asset = lambda path: S.assets[path]
u.load_class = lambda outer, name: None
u.log = log


def register(fn):
    S.ticks[id(fn)] = fn
    return id(fn)


u.register_slate_post_tick_callback = register
u.unregister_slate_post_tick_callback = S.ticks.pop


def tick():
    S.playing = S.wanted
    for fn in list(S.ticks.values()):
        fn(0.01)


def reset(root):
    S.root, S.dirty, S.playing, S.wanted, S.level = str(root), False, False, False, "/Game/Maps/Demo"
    S.actors.clear(); S.undo.clear(); S.assets.clear(); pins.clear(); defaults.clear()
    S.assets["/Engine/BasicShapes/Cube"] = StaticMesh(path="/Engine/BasicShapes/Cube.Cube")


sys.modules["unreal"] = u
sys.path.insert(0, str(PY))
sys.dont_write_bytecode = True

if __name__ == "__main__":
    reset(sys.argv[1])
    import init_unreal  # noqa: F401  what the editor runs
    print("ready", flush=True)
    while True:
        tick()
        time.sleep(0.005)
