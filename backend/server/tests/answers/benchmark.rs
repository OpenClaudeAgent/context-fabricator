use super::{EMBEDDING_FILE, Service, TestError, stage_worker_fixture, wait};
use serde_json::{Value, json};
use std::{fs, os::unix::fs::DirBuilderExt, path::Path, process::Command};

const CORPUS: &str = "/v1/benchmarks/corpus";
const START: &str = "/v1/benchmarks/corpus/preparations";
const EMBED: &str = "/v1/benchmarks/corpus/embeddings";

struct Origin(std::process::Child);
impl Drop for Origin {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn prepare(service: &Service, reference: &Value) -> Result<Value, TestError> {
    let (status, job) = service.request(START, Some(reference.clone()))?;
    assert_eq!(status, 202, "{job}");
    assert_eq!(job["state"], "preparing");
    let path = format!("{START}/{}", job["id"].as_str().ok_or("job id")?);
    wait(|| {
        service
            .request(&path, None)
            .is_ok_and(|(code, body)| code == 200 && body["state"] != "preparing")
    })?;
    let terminal = service.request(&path, None)?;
    assert_eq!(terminal.0, 200);
    assert_eq!(terminal.1["id"], job["id"]);
    assert_eq!(service.call("DELETE", &path, None)?, terminal);
    Ok(terminal.1)
}

fn deactivate(service: &Service, reference: &Value) -> Result<(), TestError> {
    let response = service
        .http
        .delete(format!("{}{CORPUS}", service.address))
        .force_send_body()
        .header("Authorization", &service.token)
        .header("Content-Type", "application/json")
        .send(reference.to_string())?;
    assert_eq!(response.status().as_u16(), 204);
    Ok(())
}

#[test]
fn pinned_revisions_reopen_offline_and_prepare_the_selected_index() -> Result<(), TestError> {
    let fixture = tempfile::tempdir()?;
    let origin = fixture.path().join("origin");
    fs::create_dir(&origin)?;
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quality/github/github_fixture.py");
    let provider = Origin(
        Command::new("python3")
            .arg(script)
            .arg(&origin)
            .arg("--public-benchmark")
            .spawn()?,
    );
    wait(|| origin.join("port").is_file())?;
    let port = fs::read_to_string(origin.join("port"))?;
    let pin = |file: &str| -> Result<Value, TestError> {
        let revision = fs::read_to_string(origin.join(file))?;
        Ok(json!({"repository":"fixture/alpha","revision":revision.trim()}))
    };
    let current = pin("revision")?;
    let previous = pin("previous-revision")?;
    let directory = fixture.path().join("data");
    fs::DirBuilder::new().mode(0o700).create(&directory)?;
    let worker = stage_worker_fixture(&directory)?;
    fs::write(worker.join(EMBEDDING_FILE), b"formulation fixture")?;
    let launch = || {
        Service::start_fixture(
            Path::new(env!("CARGO_BIN_EXE_ctxfab-server")),
            &directory,
            Some(("--github-fixture", port.trim())),
        )
    };
    let mut service = launch()?;
    assert_eq!(service.request(CORPUS, None)?, (200, json!([])));
    check_errors(&service, &current)?;
    for pin in [&previous, &current] {
        let loaded = service.request(CORPUS, Some(pin.clone()))?;
        assert_eq!(loaded.0, 200, "{loaded:?}");
        assert_eq!(loaded.1["files"], 1);
        assert_eq!(loaded.1["revision"], pin["revision"]);
        assert_eq!(service.request(CORPUS, Some(pin.clone()))?, loaded);
    }
    assert_eq!(
        service
            .call("PUT", "/v1/retrieval/index", Some(json!({"enabled":false})))?
            .0,
        200
    );
    let missing = prepare(&service, &current)?;
    assert_eq!(missing["state"], "failed", "{missing}");
    assert!(missing["problem"]["code"].is_string());
    deactivate(&service, &current)?;
    service.stop()?;
    drop(provider);
    let mut restarted = launch()?;
    let list = restarted.request(CORPUS, None)?.1;
    let entries = list.as_array().ok_or("corpora")?;
    assert_eq!(entries.len(), 2);
    for item in entries {
        assert_eq!(item["active"], item["revision"] == previous["revision"]);
    }
    assert_eq!(restarted.request(START, Some(current.clone()))?.0, 409);
    assert_eq!(restarted.request(CORPUS, Some(current.clone()))?.0, 200);
    assert_eq!(
        restarted
            .call("PUT", "/v1/retrieval/index", Some(json!({"enabled":true})))?
            .0,
        200
    );
    wait(|| {
        restarted
            .request("/v1/retrieval", None)
            .is_ok_and(|(status, body)| status == 200 && body["state"] != "notConfigured")
    })?;
    let ready = prepare(&restarted, &current)?;
    assert_eq!(ready["state"], "ready", "{ready}");
    assert_eq!(ready["progress"]["indexed"], 1);
    assert_eq!(ready["progress"]["total"], 1);
    let (status, batch) = restarted.request(EMBED, Some(current.clone()))?;
    assert_eq!(status, 200, "{batch}");
    assert_eq!(batch["indexed"], 1);
    let (status, result) = restarted.request(
        "/v1/benchmarks/answers",
        Some(json!({
            "query":"Driftmarker","reference":current,"retrieval":"hybrid"
        })),
    )?;
    assert_eq!(status, 200, "{result}");
    assert_eq!(result["mode"], "hybrid");
    assert!(result.to_string().contains("108 ms"));
    assert!(!result.to_string().contains("205 ms"));
    restarted.stop()
}

fn check_errors(service: &Service, reference: &Value) -> Result<(), TestError> {
    for path in [START, EMBED, CORPUS] {
        for input in [
            json!({}),
            json!({"repository":"fixture/alpha","revision":"main"}),
        ] {
            let (status, problem) = service.request(path, Some(input))?;
            assert_eq!(status, 400);
            assert_eq!(problem["code"], "invalid_benchmark_reference");
        }
    }
    for path in [START, EMBED] {
        assert_eq!(service.request(path, Some(reference.clone()))?.0, 409);
    }
    for id in ["unknown", "00000000-0000-0000-0000-000000000000"] {
        for method in ["GET", "DELETE"] {
            let (status, problem) = service.call(method, &format!("{START}/{id}"), None)?;
            assert_eq!(status, 404);
            assert_eq!(problem["code"], "benchmark_preparation_not_found");
        }
    }
    Ok(())
}

#[test]
fn supplied_attempts_cannot_resolve_as_downloads_or_switch_repositories() -> Result<(), TestError> {
    let fixture = tempfile::tempdir()?;
    let directory = fixture.path().join("data");
    fs::DirBuilder::new().mode(0o700).create(&directory)?;
    stage_worker_fixture(&directory)?;
    let mut service = Service::start(Path::new(env!("CARGO_BIN_EXE_ctxfab-server")), &directory)?;
    let downloads = "/v1/benchmarks/actions/downloads";
    let ask = "/v1/benchmarks/answers";
    let (status, catalog) = service.request("/v1/benchmarks/actions", None)?;
    assert_eq!(status, 200);
    let source = &catalog[0];
    let run = &source["runs"][0];
    let action =
        json!({"repository":source["repository"],"runId":run["id"],"attempt":run["attempt"]});
    assert!(action["runId"].is_i64());
    assert_eq!(service.request(downloads, None)?, (200, json!([])));
    for invalid in [json!({}), json!({"repository":"bad","revision":"latest"})] {
        assert_eq!(service.request(downloads, Some(invalid))?.0, 400);
    }
    let request =
        json!({"query":"Which branch triggered the selected workflow run?", "action":action});
    let (status, answer) = service.request(ask, Some(request.clone()))?;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["mode"], "selected");
    for (key, value) in [
        ("downloaded", json!(true)),
        ("repository", json!("other/repo")),
        ("attempt", json!(999)),
    ] {
        let mut invalid = request.clone();
        invalid["action"][key] = value;
        let (status, problem) = service.request(ask, Some(invalid))?;
        assert_eq!(status, 400);
        assert_eq!(problem["code"], "benchmark_action_not_found");
    }
    let mut invalid = request;
    invalid["retrieval"] = json!("hybrid");
    assert_eq!(service.request(ask, Some(invalid))?.0, 400);
    service.stop()
}
