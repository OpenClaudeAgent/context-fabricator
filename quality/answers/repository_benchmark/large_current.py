"""Replay current-code questions over full tagged repositories with local Qwen."""

from contextlib import closing
from pathlib import Path
from concurrent.futures import ThreadPoolExecutor
import argparse
import hashlib
import shutil
import subprocess
import tempfile
import importlib.util
import json
import sqlite3
import sys

root = Path(__file__).resolve().parents[3]
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--output", required=True, type=Path)
parser.add_argument(
    "--runtime", required=True, type=Path, help="Local llama-server executable"
)
parser.add_argument(
    "--binary", type=Path, default=root / "backend/target/debug/ctxfab-server"
)
args = parser.parse_args()
report = args.output.resolve()
report.mkdir(parents=True, exist_ok=False)
scratch = tempfile.TemporaryDirectory(prefix="ctxfab-large-")
workspace = Path(scratch.name)
shutil.copy2(args.binary, workspace / "server")
shutil.copyfile(Path(__file__).with_name("large-current.json"), report / "frozen.json")
kit_dir = root / ".artifacts/evidence/bench40-preview10"
sys.path.insert(0, str(kit_dir))


def module(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    value = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(value)
    return value


def digest(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


kit = module("benchkit", kit_dir / "run.py")
replay = module("replay", Path(__file__).with_name("replay.py"))
(report / "freeze.sha256").write_text(
    digest(report / "frozen.json") + "  frozen.json\n"
)
suite = json.loads((report / "frozen.json").read_text())
scopes = suite["scopes"]
rows = suite["cases"]
cache = workspace / "cache"
for directory in ("databases", "git", "attempts"):
    (cache / directory).mkdir(parents=True, exist_ok=True)
kit.worker.ENGINE = args.runtime.resolve(strict=True)
kit.worker.WEIGHT = (
    Path.home()
    / "Library/Application Support/ContextFabricator/inference/Qwen3-4B-Instruct-2507-Q4_K_M.gguf"
)
for key, scope in scopes.items():
    subprocess.run(
        [
            "git",
            "clone",
            "--quiet",
            "--depth=1",
            "--branch",
            scope["tag"],
            "https://github.com/" + scope["repo"],
            workspace / key,
        ],
        check=True,
    )
    head = subprocess.check_output(
        ["git", "-C", workspace / key, "rev-parse", "HEAD"], text=True
    ).strip()
    if head != scope["head"]:
        raise ValueError(f"Tag moved for {scope['repo']}: {head}")
    kit.POSITIONS[key] = scope["repo"], scope["id"], scope["branch"], scope["head"]
    kit.LOCAL_GIT[key] = workspace / key
    (cache / "git" / (key + ".git")).symlink_to(workspace / key)

kit.REPORT = report / "prepare"
(workspace / "prepare/replay").mkdir(parents=True)


def prepare(key):
    ctx = kit.prepare(
        workspace / "prepare",
        workspace / "server",
        key,
        [q for q in rows if q["scope"] == key],
        {"snapshots": []},
        None,
        None,
    )
    assert ctx["state"]["status"] == "loaded", ctx["state"]
    ctx["exit"].close()
    with (
        closing(sqlite3.connect(ctx["data"] / "context.sqlite3")) as src,
        closing(sqlite3.connect(cache / "databases" / (key + ".sqlite3"))) as dst,
    ):
        src.backup(dst)
    return ctx["state"]


with ThreadPoolExecutor(max_workers=2) as pool:
    states = dict(zip(scopes, pool.map(prepare, scopes)))
kit.save(
    report / "identity.json",
    dict(
        model=digest(kit.worker.WEIGHT),
        runtime=digest(kit.worker.ENGINE),
        backend=digest(workspace / "server"),
        freeze=digest(report / "frozen.json"),
    ),
)
assert (
    digest(kit.worker.WEIGHT)
    == "3605803b982cb64aead44f6c1b2ae36e3acdb41d8e46c8a94c6533bc4c67e597"
)
out = report / "full"
(out / "traces").mkdir(parents=True)
work = workspace / "run"
(work / "replay").mkdir(parents=True)
kit.REPORT = out
with kit.worker.real_worker(work, out) as (_, port, token):
    for key in scopes:
        ctx = kit.restore(
            work, workspace / "server", key, cache, states[key], port, token
        )
        with ctx["exit"]:
            for case in rows:
                if case["scope"] == key:
                    replay.run_case(kit, case, ctx, out, False)

scratch.cleanup()
