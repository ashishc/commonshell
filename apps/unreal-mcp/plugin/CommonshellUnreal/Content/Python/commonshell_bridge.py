"""The editor's end of commonshell-unreal-mcp.

A small HTTP server on 127.0.0.1, polled from the editor's Slate tick, so every
request runs on the game thread, where the Unreal API must be called. The port
and a new token are written to Saved/Commonshell/bridge.json (0600) at each
start; a request without the token is refused.

POST / {"op": "actors", "args": {...}} -> {"ok": true, "result": ...}
                                       or {"ok": false, "error": "..."}
"""
import contextlib
import hmac
import io
import json
import os
import secrets
import socketserver
import traceback
from http.server import BaseHTTPRequestHandler

import unreal

VERSION = "0.1.0"
MAX_BODY = 4 * 1024 * 1024
_server = None
_tick = None
_token = ""


class Refused(Exception):
    """A request that can't be done; the message is for the agent."""


# ---------------------------------------------------------------- values


def plain(value):
    """An Unreal value as JSON."""
    if value is None or isinstance(value, (bool, int, float, str)):
        return value
    if isinstance(value, unreal.Vector):
        return {"x": value.x, "y": value.y, "z": value.z}
    if isinstance(value, unreal.Rotator):
        return {"roll": value.roll, "pitch": value.pitch, "yaw": value.yaw}
    if isinstance(value, unreal.LinearColor):
        return {"r": value.r, "g": value.g, "b": value.b, "a": value.a}
    if isinstance(value, unreal.Object):
        return value.get_path_name()
    if isinstance(value, dict):
        return {str(k): plain(v) for k, v in value.items()}
    if isinstance(value, (list, tuple, unreal.Array)):
        return [plain(v) for v in value]
    return str(value)


def vector(v):
    return unreal.Vector(x=v.get("x", 0), y=v.get("y", 0), z=v.get("z", 0))


def rotator(v):
    return unreal.Rotator(roll=v.get("roll", 0), pitch=v.get("pitch", 0), yaw=v.get("yaw", 0))


def owner_of(obj, name):
    """`component.property` -> (the component, "property")."""
    *parents, last = name.split(".")
    for part in parents:
        obj = obj.get_editor_property(part)
        if obj is None:
            raise Refused(f"{name}: {part} is empty")
    return obj, last


def get_property(obj, name):
    owner, last = owner_of(obj, name)
    return plain(owner.get_editor_property(last))


def set_properties(obj, properties):
    for name, value in (properties or {}).items():
        owner, last = owner_of(obj, name)
        now = owner.get_editor_property(last)
        if isinstance(value, dict) and isinstance(now, (unreal.Vector, unreal.Rotator, unreal.LinearColor)):
            value = type(now)(**{**plain(now), **value})
        elif isinstance(value, str) and value.startswith("/") and not isinstance(now, str):
            value = asset(value)
        owner.set_editor_property(last, value)


# ---------------------------------------------------------------- lookups


def actors_api():
    return unreal.get_editor_subsystem(unreal.EditorActorSubsystem)


def levels_api():
    return unreal.get_editor_subsystem(unreal.LevelEditorSubsystem)


def playing():
    return bool(levels_api().is_in_play_in_editor())


def world():
    api = unreal.get_editor_subsystem(unreal.UnrealEditorSubsystem)
    return (api.get_game_world() if playing() else None) or api.get_editor_world()


def all_actors():
    return list(unreal.GameplayStatics.get_all_actors_of_class(world(), unreal.Actor))


def find_actor(label):
    found = [a for a in all_actors() if a.get_actor_label() == label]
    if len(found) != 1:
        raise Refused(f"{len(found)} actors are labelled {label!r}; expected 1")
    return found[0]


def asset(path):
    if not unreal.EditorAssetLibrary.does_asset_exist(path):
        raise Refused(f"no asset at {path}")
    return unreal.load_asset(path)


def find_class(name):
    """PointLight, /Script/Module.Class, or a Blueprint's /Game path."""
    if name.startswith("/Script/"):
        cls = unreal.load_class(None, name)
    elif name.startswith("/"):
        asset(name)
        cls = unreal.EditorAssetLibrary.load_blueprint_class(name)
    else:
        kind = getattr(unreal, name, None)
        cls = kind.static_class() if hasattr(kind, "static_class") else None
    if cls is None:
        raise Refused(f"no class called {name}")
    return cls


def editing():
    if playing():
        raise Refused("the game is playing; stop it first, changes made now would be lost")


def new_asset(path, asset_class, factory):
    editing()
    if not path.startswith("/Game/") or path.endswith("/"):
        raise Refused(f"{path}: an asset path starts with /Game/ and ends with its name")
    if unreal.EditorAssetLibrary.does_asset_exist(path):
        raise Refused(f"{path} already exists; pick another name")
    folder, name = path.rsplit("/", 1)
    made = unreal.AssetToolsHelpers.get_asset_tools().create_asset(name, folder, asset_class, factory)
    if made is None:
        raise Refused(f"Unreal could not create {path}; see the log")
    return made


def describe(actor):
    return {
        "label": actor.get_actor_label(),
        "class": actor.get_class().get_name(),
        "path": actor.get_path_name(),
        "location": plain(actor.get_actor_location()),
    }


# -------------------------------------------------------------------- ops


def op_status():
    full = unreal.Paths.convert_relative_path_to_full
    return {
        "bridge": VERSION,
        "engine": unreal.SystemLibrary.get_engine_version(),
        "project": unreal.SystemLibrary.get_game_name(),
        "projectDir": full(unreal.SystemLibrary.get_project_directory()),
        "logDir": full(unreal.Paths.project_log_dir()),
        "savedDir": full(unreal.Paths.project_saved_dir()),
        "level": world().get_path_name(),
        "playing": playing(),
    }


def op_assets(folder="/Game", query="", limit=100):
    found = unreal.AssetRegistryHelpers.get_asset_registry().get_assets_by_path(folder, recursive=True) or []
    rows = [{"path": str(a.package_name), "class": str(a.asset_class_path.asset_name)} for a in found]
    rows = [r for r in rows if query.lower() in f"{r['path']} {r['class']}".lower()]
    return {"total": len(rows), "assets": rows[:limit]}


def op_actors(query="", limit=100):
    rows = [describe(a) for a in all_actors()]
    rows = [r for r in rows if query.lower() in f"{r['label']} {r['class']}".lower()]
    return {"world": "game" if playing() else "editor", "total": len(rows), "actors": rows[:limit]}


def op_actor(label, properties=()):
    actor = find_actor(label)
    return {
        **describe(actor),
        "world": "game" if playing() else "editor",
        "rotation": plain(actor.get_actor_rotation()),
        "scale": plain(actor.get_actor_scale3d()),
        "components": [
            {"name": c.get_name(), "class": c.get_class().get_name()}
            for c in actor.get_components_by_class(unreal.ActorComponent)
        ],
        "properties": {name: get_property(actor, name) for name in properties},
    }


def change(actor, location=None, rotation=None, scale=None, material=None, properties=None):
    if location is not None:
        actor.set_actor_location(vector({**plain(actor.get_actor_location()), **location}), False, True)
    if rotation is not None:
        actor.set_actor_rotation(rotator({**plain(actor.get_actor_rotation()), **rotation}), True)
    if scale is not None:
        actor.set_actor_scale3d(vector({**plain(actor.get_actor_scale3d()), **scale}))
    if material is not None:
        meshes = actor.get_components_by_class(unreal.MeshComponent)
        if not meshes:
            raise Refused(f"{actor.get_actor_label()} has no mesh to put a material on")
        for mesh in meshes:
            mesh.set_material(0, asset(material))
    set_properties(actor, properties)


def op_spawn(what, label, location=None, rotation=None, **rest):
    editing()
    if any(a.get_actor_label() == label for a in all_actors()):
        raise Refused(f"an actor is already labelled {label!r}")
    at, turn = vector(location or {}), rotator(rotation or {})
    source = asset(what) if what.startswith("/") and not what.startswith("/Script/") else find_class(what)
    with unreal.ScopedEditorTransaction(f"Commonshell: add {label}"):
        if isinstance(source, unreal.Class):
            actor = actors_api().spawn_actor_from_class(source, at, turn)
        else:
            actor = actors_api().spawn_actor_from_object(source, at, turn)
        if actor is None:
            raise Refused(f"Unreal could not spawn {what}; see the log")
        try:
            actor.set_actor_label(label)
            change(actor, **rest)
        except Exception:
            actors_api().destroy_actor(actor)
            raise
    return describe(actor)


def op_set_actor(label, **changes):
    editing()
    actor = find_actor(label)
    with unreal.ScopedEditorTransaction(f"Commonshell: change {label}"):
        change(actor, **changes)
    return op_actor(label, list(changes.get("properties") or {}))


def op_delete_actor(label):
    editing()
    actor = find_actor(label)
    with unreal.ScopedEditorTransaction(f"Commonshell: delete {label}"):
        if not actors_api().destroy_actor(actor):
            raise Refused(f"Unreal would not delete {label}")
    return {"deleted": label}


def op_create_material(path, color=None, metallic=0.0, roughness=0.5, glow=0.0):
    color = {"r": 0.8, "g": 0.8, "b": 0.8, **(color or {})}
    material = new_asset(path, unreal.Material.static_class(), unreal.MaterialFactoryNew())
    edit, prop = unreal.MaterialEditingLibrary, unreal.MaterialProperty

    def node(kind, name, value, pin, y):
        made = edit.create_material_expression(material, kind.static_class(), -400, y)
        made.set_editor_property("parameter_name", name)
        made.set_editor_property("default_value", value)
        edit.connect_material_property(made, "", pin)

    def rgb(by=1.0):
        return unreal.LinearColor(r=color["r"] * by, g=color["g"] * by, b=color["b"] * by, a=1.0)

    vec, num = unreal.MaterialExpressionVectorParameter, unreal.MaterialExpressionScalarParameter
    node(vec, "Color", rgb(), prop.MP_BASE_COLOR, 0)
    node(num, "Metallic", metallic, prop.MP_METALLIC, 200)
    node(num, "Roughness", roughness, prop.MP_ROUGHNESS, 300)
    if glow:
        node(vec, "Glow", rgb(glow), prop.MP_EMISSIVE_COLOR, 400)
    edit.recompile_material(material)
    unreal.EditorAssetLibrary.save_loaded_asset(material)
    return {"path": path, "class": "Material"}


def op_create_blueprint(path, parent="Actor", defaults=None):
    factory = unreal.BlueprintFactory()
    factory.set_editor_property("parent_class", find_class(parent))
    blueprint = new_asset(path, unreal.Blueprint.static_class(), factory)
    unreal.BlueprintEditorLibrary.compile_blueprint(blueprint)
    if defaults:
        cls = unreal.EditorAssetLibrary.load_blueprint_class(path)
        set_properties(unreal.get_default_object(cls), defaults)
        unreal.BlueprintEditorLibrary.compile_blueprint(blueprint)
    unreal.EditorAssetLibrary.save_loaded_asset(blueprint)
    return {"path": path, "class": "Blueprint", "parent": parent}


def op_level(action, path=None, discard=False):
    editing()
    if action == "save":
        if not levels_api().save_current_level():
            raise Refused("the level was not saved; a new level needs a name first (Save As in the editor)")
    else:
        dirty = unreal.EditorLoadingAndSavingUtils.get_dirty_map_packages()
        if dirty and not discard:
            raise Refused("the open level has unsaved changes; save it, or pass discard: true to lose them")
        if action == "new" and unreal.EditorAssetLibrary.does_asset_exist(path):
            raise Refused(f"{path} already exists; pick another name")
        done = levels_api().new_level(path) if action == "new" else levels_api().load_level(path)
        if not done:
            raise Refused(f"could not {action} {path}")
    return {"level": world().get_path_name()}


def op_play(action):
    # The editor starts and stops the game on a later tick: the caller asks
    # `status` until it has happened.
    if action == "start" and not playing():
        levels_api().editor_request_begin_play()
    elif action == "stop" and playing():
        levels_api().editor_request_end_play()
    return {"requested": action}


def op_console(command):
    unreal.SystemLibrary.execute_console_command(world(), command)
    return {"ran": command}


def op_screenshot(file, width=1280, height=720):
    unreal.AutomationLibrary.take_high_res_screenshot(width, height, file)
    return {"file": file}


def op_python(code):
    out, scope = io.StringIO(), {"unreal": unreal, "result": None}
    with contextlib.redirect_stdout(out), unreal.ScopedEditorTransaction("Commonshell: Python"):
        exec(compile(code, "<agent>", "exec"), scope)  # the point of this tool; see README, Security
    return {"output": out.getvalue(), "result": plain(scope["result"])}


OPS = {name[3:]: fn for name, fn in list(globals().items()) if name.startswith("op_")}


def run(op, args):
    try:
        if op not in OPS:
            raise Refused(f"unknown op {op}")
        return {"ok": True, "result": OPS[op](**args)}
    except Refused as e:
        return {"ok": False, "error": str(e)}
    except Exception:  # an agent's mistake must never break the editor's tick
        return {"ok": False, "error": traceback.format_exc(limit=-3)}


# ----------------------------------------------------------------- server


class Handler(BaseHTTPRequestHandler):
    timeout = 2  # a caller that stalls may hold the editor's tick this long, no longer

    def do_POST(self):
        if not hmac.compare_digest(self.headers.get("X-Commonshell-Token", "").encode(), _token.encode()):
            return self.answer(403, {"ok": False, "error": "wrong token"})
        try:
            size = int(self.headers.get("Content-Length", 0))
            if not 0 < size <= MAX_BODY:
                raise ValueError("size")
            body = json.loads(self.rfile.read(size))
            op, args = body["op"], body.get("args") or {}
        except (ValueError, KeyError, TypeError):
            return self.answer(400, {"ok": False, "error": "bad request"})
        self.answer(200, run(op, args))

    def answer(self, code, body):
        data = json.dumps(body).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def log_message(self, *_):
        pass


class Server(socketserver.TCPServer):
    timeout = 0  # handle_request returns at once when nobody is calling

    def handle_error(self, request, client_address):
        pass  # the caller went away


def bridge_file():
    saved = unreal.Paths.convert_relative_path_to_full(unreal.Paths.project_saved_dir())
    return os.path.join(saved, "Commonshell", "bridge.json")


def start():
    global _server, _tick, _token
    stop()
    _token = secrets.token_hex(32)
    _server = Server(("127.0.0.1", 0), Handler)
    file = bridge_file()
    os.makedirs(os.path.dirname(file), exist_ok=True)
    with contextlib.suppress(FileNotFoundError):
        os.remove(file)
    with os.fdopen(os.open(file, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "w") as f:
        json.dump({"port": _server.server_address[1], "token": _token, "pid": os.getpid()}, f)
    _tick = unreal.register_slate_post_tick_callback(lambda _seconds: _server.handle_request())
    unreal.log(f"Commonshell bridge {VERSION} on 127.0.0.1:{_server.server_address[1]}")


def stop():
    global _server, _tick
    if _server is not None:
        unreal.unregister_slate_post_tick_callback(_tick)
        _server.server_close()
        _server = _tick = None
