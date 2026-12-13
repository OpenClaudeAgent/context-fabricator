"""Verify desktop setup enables a locally installed model and uses it after restart."""

import argparse
from contextlib import contextmanager
import ctypes
import json
import os
from pathlib import Path
import plistlib
import shutil
import subprocess
import sys
import tempfile
import time
from urllib.parse import urlencode
from urllib.request import ProxyHandler, Request, build_opener


ROOT = Path(__file__).resolve().parents[2]
OPENER = build_opener(ProxyHandler({}))
DOWNLOADS = "/v1/model-downloads"
MODEL = "qwen3-4b-instruct-2507-q4-k-m-3605803b-v1"
QUESTION = "Where is paced_source_fixture defined?"


def wait_for_file(path, process):
    deadline = time.monotonic() + 12
    while time.monotonic() < deadline and process.poll() is None:
        if path.is_file() and path.stat().st_size:
            return path.read_text()
        time.sleep(0.05)
    raise RuntimeError(f"{path.name} was not published")


def write_bundle_info(contents, identifier, executable):
    with (contents / "Info.plist").open("wb") as file:
        plistlib.dump({
            "CFBundleIdentifier": identifier,
            "CFBundleExecutable": executable,
            "CFBundleVersion": "1",
            "CFBundlePackageType": "APPL",
        }, file)


def make_fixture_bundle(scratch, backend, runtime_bundle, log):
    desktop = scratch / "Setup Restart Fixture.app"
    contents = desktop / "Contents"
    helper = contents / "MacOS/ctxfab-server"
    helper.parent.mkdir(parents=True)
    shutil.copy2(backend, helper)
    shutil.copytree(runtime_bundle, contents / "Helpers/Context Fabricator Runtime.app", symlinks=True)
    write_bundle_info(contents, "org.contextfabricator.desktop", "ctxfab-server")
    subprocess.run(["codesign", "--force", "--sign", "-", desktop], stdout=log,
                   stderr=subprocess.STDOUT, check=True)
    return helper


def clone_weights(source, destination):
    # APFS clones share blocks with the cached weights. Refuse a full copy on other volumes.
    clonefile = ctypes.CDLL(None, use_errno=True).clonefile
    clonefile.argtypes = (ctypes.c_char_p, ctypes.c_char_p, ctypes.c_int)
    clonefile.restype = ctypes.c_int
    if clonefile(os.fsencode(source), os.fsencode(destination), 0):
        error = ctypes.get_errno()
        raise OSError(error, os.strerror(error), destination)


@contextmanager
def running_backend(helper, profile, environment, log):
    command = [helper, profile, "--app-session", "--github-scheduled-fixture",
               environment["CTXFAB_SETUP_GITHUB_PORT"]]
    with subprocess.Popen(command, stdin=subprocess.PIPE,
                          env=environment, stdout=log, stderr=subprocess.STDOUT) as process:
        endpoint = profile / "endpoint.json"
        try:
            session = json.loads(wait_for_file(endpoint, process))
            if session["processId"] != process.pid:
                raise RuntimeError("Endpoint does not belong to the new backend")
            yield session
        finally:
            process.stdin.close()
            try:
                process.wait(timeout=12)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
                raise
        if process.returncode or endpoint.exists():
            raise RuntimeError("Backend did not stop cleanly")


def api(session, route, body=None, method=None):
    request = Request(
        session["url"] + route, data=None if body is None else json.dumps(body).encode(), method=method,
        headers={"Authorization": "Bearer " + session["token"], "Content-Type": "application/json"},
    )
    with OPENER.open(request, timeout=10) as response:
        return json.load(response)


def wait_for_state(read, accepts, description, timeout=20):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        value = read()
        if accepts(value):
            return value
        time.sleep(0.1)
    raise RuntimeError(f"{description}: {value}")


def prepare_profile(session, log):
    if api(session, "/v1/runtime")["state"] != "ready":
        raise RuntimeError("The signed local runtime was not recognized")
    # The normal model install endpoint verifies the existing file and records its receipt.
    api(session, DOWNLOADS, {"profile": MODEL})
    print("Verifying the cached model file in the temporary profile.", file=log, flush=True)
    installation = wait_for_state(
        lambda: next(item for item in api(session, DOWNLOADS) if item["profile"] == MODEL),
        lambda item: item["state"] in ("installed", "failed"), "Model adoption did not complete",
        timeout=120,
    )
    if installation["state"] != "installed":
        raise RuntimeError(f"Local model verification failed: {installation}")
    authorized = api(session, "/v1/github/credential", {
        "revision": 0, "token": "github_pat_fixture_primary",
    }, method="PUT")
    api(session, "/v1/github/repositories", {
        "revision": authorized["revision"], "repository": "fixture/alpha", "expectedId": 41,
        "branch": "main", "intervalMinutes": 60,
        "features": {"currentCode": True, "history": False, "actions": False, "codeGraph": False},
    }, method="PUT")
    wait_for_state(
        lambda: api(session, "/v1/search?" + urlencode({"query": "paced_source_fixture"})),
        lambda hits: any("src/old.rs" in hit["source"] for hit in hits),
        "The test repository was not indexed",
    )
    print("Local Q4 weights verified and adopted. Test repository indexed.", file=log, flush=True)


def run(frontend, backend, driver, evidence, runtime_bundle, weights):
    evidence.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="ctxfab-setup-restart-") as directory, (
        evidence / f"{frontend}.log"
    ).open("w") as log:
        scratch = Path(directory).resolve()
        profile = scratch / "profile"
        profile.mkdir(mode=0o700)
        inference = profile / "inference"
        inference.mkdir(mode=0o700)
        model_path = inference / "Qwen3-4B-Instruct-2507-Q4_K_M.gguf"
        clone_weights(weights, model_path)
        identity = model_path.stat()
        github_fixture = scratch / "github"
        github_fixture.mkdir()
        registry = scratch / "registry"
        registry.mkdir()
        captures = scratch / "captures"
        captures.mkdir()
        environment = {
            key: value for key, value in os.environ.items()
            if not key.startswith(("CTXFAB_", "QT_", "QML", "LLVM_PROFILE_"))
        }
        environment.update(
            CTXFAB_TEST_SETUP_RESTART="1", CTXFAB_WINDOW_EVIDENCE=str(captures),
            CTXFAB_WINDOW_READY=str(scratch / "ready"),
            XDG_CONFIG_HOME=str(scratch), XDG_DATA_HOME=str(scratch), XDG_RUNTIME_DIR=str(scratch),
            LLVM_PROFILE_FILE=str(scratch / "%m-%p.profraw"), QT_QPA_PLATFORM="offscreen",
            QT_QUICK_BACKEND="software", QT_FATAL_WARNINGS="1",
            QT_LOGGING_RULES="qt.qpa.fonts.warning=false",
        )
        helper = make_fixture_bundle(scratch, backend, runtime_bundle, log)
        with (
            subprocess.Popen([sys.executable, "-B", ROOT / "quality/models/hugging_face_fixture.py", registry],
                             env=environment, stdout=log, stderr=subprocess.STDOUT) as hub,
            subprocess.Popen([sys.executable, "-B", ROOT / "quality/github/github_fixture.py", github_fixture],
                             env=environment, stdout=log, stderr=subprocess.STDOUT) as github,
        ):
            try:
                environment["CTXFAB_TEST_HUGGING_FACE_PORT"] = wait_for_file(registry / "port", hub)
                environment["CTXFAB_SETUP_GITHUB_PORT"] = wait_for_file(github_fixture / "port", github)
                with running_backend(helper, profile, environment, log) as before:
                    prepare_profile(before, log)
                environment.update(
                    CTXFAB_SETUP_INSTALLED_PROFILE=MODEL,
                    CTXFAB_SETUP_PREVIOUS_PID=str(before["processId"]),
                    CTXFAB_SETUP_QUESTION=QUESTION,
                )
                if frontend == "qt":
                    with running_backend(helper, profile, environment, log) as after:
                        if after["processId"] == before["processId"]:
                            raise RuntimeError("Expected a different backend process after restart")
                        print(f"Backend restarted: {before['processId']} -> {after['processId']}", file=log, flush=True)
                        subprocess.run([driver, "--endpoint-file", profile / "endpoint.json"],
                                       env=environment, stdout=log, stderr=subprocess.STDOUT,
                                       check=True, timeout=85)
                else:
                    subprocess.run([driver, profile, helper], env=environment, stdout=log,
                                   stderr=subprocess.STDOUT, check=True, timeout=85)
                deadline = time.monotonic() + 6
                while (profile / "endpoint.json").exists() and time.monotonic() < deadline:
                    time.sleep(0.05)
                if (profile / "endpoint.json").exists():
                    raise RuntimeError("The restarted backend did not release the profile")
                hits = registry / "hits.log"
                if hits.exists() and hits.stat().st_size:
                    raise RuntimeError("The test contacted the model registry")
                final = model_path.stat()
                if (final.st_ino, final.st_size, final.st_mtime_ns) != (identity.st_ino, identity.st_size, identity.st_mtime_ns):
                    raise RuntimeError("The model file was replaced or changed")
                print("Model registry requests: 0. The original model file was reused.", file=log, flush=True)
                for name in ("selection", "review", "enabled", "answer"):
                    shot = captures / f"{frontend}-{name}.png"
                    if not shot.is_file() or shot.read_bytes()[:8] != b"\x89PNG\r\n\x1a\n":
                        raise RuntimeError(f"Missing screenshot: {shot.name}")
                    shutil.copyfile(shot, evidence / shot.name)
            finally:
                hub.terminate()
                github.terminate()
    print(f"{frontend}: local model enabled after restart and produced a cited answer without a download")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("frontend", choices=("macos", "qt"))
    for name in ("backend", "driver", "evidence"):
        parser.add_argument(name, type=lambda value: Path(value).resolve())
    parser.add_argument("--runtime-bundle", required=True, type=lambda value: Path(value).resolve())
    parser.add_argument("--weights", required=True, type=lambda value: Path(value).resolve())
    run(**vars(parser.parse_args()))
