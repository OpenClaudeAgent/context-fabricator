"""Run the focused first-answer scenario with a temporary loopback GitHub profile."""

import argparse
import json
from contextlib import ExitStack
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time
from urllib.request import ProxyHandler, Request, build_opener


ROOT = Path(__file__).resolve().parents[2]


def wait_for(path, process):
    deadline = time.monotonic() + 12
    while time.monotonic() < deadline and process.poll() is None:
        if path.is_file() and path.stat().st_size:
            return
        time.sleep(0.05)
    raise RuntimeError(f"The fixture did not publish {path.name}.")


def configure_scope_repositories(endpoint, fixture, *, repository_count=3):
    session = json.loads(endpoint.read_text())
    opener = build_opener(ProxyHandler({}))

    def put(route, body):
        request = Request(session["url"] + route, method="PUT",
                          data=json.dumps(body).encode(),
                          headers={"Authorization": "Bearer " + session["token"],
                                   "Content-Type": "application/json"})
        with opener.open(request, timeout=10) as response:
            return json.load(response)

    (fixture / "organization-access").touch()
    (fixture / "organization-sso-authorized").touch()
    state = put("/v1/github/credential", {"revision": 0, "token": "ghp_fixtureClassic"})
    repositories = [("fixture/alpha", 41, "main"), ("fixture/beta", 42, "trunk"),
                    ("fixture-org/private", 43, "main")]
    for name, identifier, branch in repositories[:repository_count]:
        state = put("/v1/github/repositories", {
            "revision": state["revision"],
            "repository": name,
            "expectedId": identifier,
            "branch": branch,
            "intervalMinutes": 60,
            "features": {"currentCode": True, "history": False, "actions": False, "codeGraph": False},
        })


def run(frontend, backend, driver, evidence, overview=False, scope=False, library_switch=False,
        source_freshness=False, history_resume=False):
    evidence.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="ctxfab-first-answer-") as directory, ExitStack() as stack:
        scratch = Path(directory)
        captures = scratch / "captures" if overview or scope or library_switch or source_freshness or history_resume else evidence
        captures.mkdir(exist_ok=True)
        profile = scratch / "profile"
        profile.mkdir(mode=0o700)
        assets = profile / "inference"
        assets.mkdir(mode=0o700)
        worker = assets / "llama-server"
        shutil.copyfile(Path(__file__).with_name("mock_worker.py"), worker)
        worker.chmod(0o700)

        fixture = scratch / "github"
        fixture.mkdir()
        if library_switch:
            primary = assets / "Qwen3-4B-Instruct-2507-Q4_K_M.gguf"
            alternate = assets / "Qwen3-4B-Instruct-2507-Q5_K_M.gguf"
            # Preview catalog uses logical length. These sparse fixtures allocate no model data.
            for path, size in [(primary, 2_497_281_120), (alternate, 2_889_514_080)]:
                with path.open("wb") as weights:
                    weights.truncate(size)
        elif scope or source_freshness or history_resume:
            (assets / "Qwen3-4B-Instruct-2507-Q5_K_M.gguf").touch()
        else:
            (fixture / "advance-code").touch()
            (fixture / "hold-code-tree").touch()

        environment = {
            key: value for key, value in os.environ.items()
            if not key.startswith(("CTXFAB_", "QT_", "QML", "LLVM_PROFILE_"))
        }
        environment.update(
            CTXFAB_TEST_PREVIEW_RUNTIME="1",
            CTXFAB_FIRST_ANSWER_FIXTURE=str(fixture),
            CTXFAB_WINDOW_READY=str(scratch / "ready"),
            CTXFAB_WINDOW_EVIDENCE=str(captures),
            XDG_CONFIG_HOME=directory,
            XDG_DATA_HOME=directory,
            XDG_RUNTIME_DIR=directory,
            LLVM_PROFILE_FILE=str(scratch / "%m-%p.profraw"),
            QT_QPA_PLATFORM="offscreen",
            QT_QUICK_BACKEND="software",
            QT_FATAL_WARNINGS="1",
            OMP_THREAD_LIMIT="1",
        )
        if overview:
            environment["CTXFAB_OVERVIEW_SCENARIO"] = "1"
        if scope:
            environment["CTXFAB_ANSWER_SCOPE_SCENARIO"] = "1"
        if library_switch:
            environment["CTXFAB_MODEL_LIBRARY_PRIMARY_WEIGHTS"] = str(primary)
        if source_freshness:
            (fixture / "hold-initial-code-tree").touch()
            environment["CTXFAB_SOURCE_FRESHNESS_SCENARIO"] = "1"
        if history_resume:
            environment["CTXFAB_HISTORY_RESUME_SCENARIO"] = "1"
        if sys.platform == "darwin":
            environment["QT_LOGGING_RULES"] = "qt.qpa.fonts.warning=false"
        log = stack.enter_context((evidence / f"{frontend}.log").open("w", encoding="utf-8"))
        origin = stack.enter_context(subprocess.Popen(
            [sys.executable, "-B", ROOT / "quality/github/github_fixture.py", fixture],
            env=environment, stdout=log, stderr=subprocess.STDOUT,
        ))
        stack.callback(origin.terminate)
        port = fixture / "port"
        wait_for(port, origin)
        if not (scope or library_switch or source_freshness or history_resume):
            registry = scratch / "registry"
            registry.mkdir()
            hub = stack.enter_context(subprocess.Popen(
                [sys.executable, "-B", ROOT / "quality/models/hugging_face_fixture.py", registry,
                 "--download-retry"], env=environment, stdout=log, stderr=subprocess.STDOUT,
            ))
            stack.callback(hub.terminate)
            wait_for(registry / "port", hub)
            environment["CTXFAB_TEST_HUGGING_FACE_PORT"] = (registry / "port").read_text().strip()
        args = ["--github-scheduled-fixture", port.read_text().strip()]
        if frontend == "qt":
            server = stack.enter_context(subprocess.Popen(
                [backend, profile, "--app-session", *args], stdin=subprocess.PIPE,
                env=environment, stdout=log, stderr=subprocess.STDOUT,
            ))
            stack.callback(server.stdin.close)
            endpoint = profile / "endpoint.json"
            wait_for(endpoint, server)
            if source_freshness or history_resume:
                environment["CTXFAB_SOURCE_TEST_ENDPOINT"] = str(endpoint)
            if scope or library_switch or source_freshness or history_resume:
                count = 1 if library_switch else 3 if scope else 2
                configure_scope_repositories(endpoint, fixture, repository_count=count)
            command = [driver, "--endpoint-file", endpoint]
        else:
            command = [driver, profile, backend, args[1]]
        subprocess.run(command, env=environment, stdout=log, stderr=subprocess.STDOUT,
                       check=True, timeout=65)
        endpoint = profile / "endpoint.json"
        if frontend == "qt":
            server.stdin.close()
            if server.wait(timeout=10) != 0:
                raise RuntimeError("The Qt test backend exited unsuccessfully.")
        deadline = time.monotonic() + 6
        while endpoint.exists() and time.monotonic() < deadline:
            time.sleep(0.05)
        if endpoint.exists():
            raise RuntimeError("The test session left its endpoint published.")
        names = []
        if overview:
            names = [
                f"{frontend}-overview-{state}-{size}.png"
                for state in ("01-connect", "02-syncing", "03-model", "04-ready")
                for size in ("wide", "compact")
            ]
        elif scope:
            names = [
                f"{frontend}-scope-{state}.png"
                for state in ("01-filter-alpha", "02-alpha", "03-filter-beta", "04-beta")
            ]
            names.extend(f"{frontend}-{state}.png" for state in (
                "answer-generating", "answer-cancelled", "github-sso",
            ))
        elif library_switch:
            names = [f"{frontend}-model-{state}.png" for state in (
                "01-before", "02-switched", "03-activation-failed", "04-answer-after-failure",
            )]
        elif source_freshness:
            names = [f"{frontend}-source-{state}.png" for state in (
                "01-first-sync", "02-refreshing", "03-failed", "04-new-commit", "05-all-sources",
            )]
        elif history_resume:
            names = [f"{frontend}-history-{state}.png" for state in (
                "01-session", "02-keep-draft", "03-saved", "04-source-removed", "05-restored",
            )]
            if frontend == "qt":
                names.append("qt-history-06-compact.png")
        for name in names:
            shot = captures / name
            if not shot.is_file() or shot.read_bytes()[:8] != b"\x89PNG\r\n\x1a\n":
                raise RuntimeError(f"Missing screenshot: {name}")
            shutil.copyfile(shot, evidence / name)
    coverage = "all four Overview states and their Answers handoffs" if overview else "fresh-profile recovery and branch citations"
    if scope:
        coverage = "scope filtering, draft preservation, and distinct repository citations"
    if library_switch:
        coverage = "a model switch and a cited answer on the retained model after failed activation"
    if source_freshness:
        coverage = "retained citations during a refresh, recovery after failure, and the new commit"
    if history_resume:
        coverage = "session and saved citations, draft protection, and explicit replacement of a removed source"
    print(f"{frontend}: verified {coverage}. Evidence: {evidence}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    scenario = parser.add_mutually_exclusive_group()
    scenario.add_argument("--overview", action="store_true", help="Capture and check the four Overview states")
    scenario.add_argument("--scope", action="store_true", help="Capture and check filtered repository selection")
    scenario.add_argument("--library-switch", action="store_true", help="Verify model switching and activation failure")
    scenario.add_argument("--source-freshness", action="store_true", help="Verify source status, citations, and retry")
    scenario.add_argument("--history-resume", action="store_true", help="Verify history detail and safe question resumption")
    parser.add_argument("frontend", choices=("qt", "macos"))
    parser.add_argument("backend", type=lambda value: Path(value).resolve())
    parser.add_argument("driver", type=lambda value: Path(value).resolve())
    parser.add_argument("evidence", type=lambda value: Path(value).resolve())
    run(**vars(parser.parse_args()))
