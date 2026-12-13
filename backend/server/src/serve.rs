use std::io;
use std::path::Path;
use std::sync::Arc;

use ctxfab_server::adapters::{
    inbound::http,
    outbound::{
        sqlite::SqliteStore,
        telemetry::{EmbeddedTelemetry, Limits},
    },
};
use ctxfab_server::application::{
    Settings,
    ports::Repository,
    telemetry::{Observer, Stage, Telemetry},
};
use ctxfab_server::runtime::entropy::random_uuid;
use ctxfab_server::runtime::{clock::Clock, outbound::OutboundPool, session::Session};
use tokio::signal::unix::{SignalKind, signal};

#[cfg(all(target_os = "macos", debug_assertions))]
use super::credential_fixture;
#[cfg(debug_assertions)]
use super::sync_fixture;
use super::{composition, launch, local_http};

#[tokio::main]
pub(super) async fn serve() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt().with_writer(io::stderr).init();
    let options = launch::parse(std::env::args_os().skip(1))?;
    let directory = options.directory;
    let parent_pipe = options.parent_pipe;
    let shutdown = signal(SignalKind::terminate())?;
    let interrupted = signal(SignalKind::interrupt())?;
    let mut session = Session::acquire(&directory)?;
    let store = Arc::new(SqliteStore::open(&directory.join("context.sqlite3"))?);
    #[cfg(all(target_os = "macos", debug_assertions))]
    if let Some(fixture) = &options.credential {
        run_keychain_fixture(fixture, &store)?;
    }
    let clock = Clock::system();
    store.recover_traffic(clock.now())?;
    let outbound = OutboundPool::new(store.clone(), clock);
    let github = composition::github::connect(
        &outbound,
        store.clone(),
        &directory,
        options.github_fixture,
        clock,
    )?;
    let telemetry = start_telemetry(&directory, &store.settings()?);
    let models = composition::models::configure(&directory, &outbound, &store)?;
    let job_trace = telemetry
        .as_ref()
        .map(|tel| tel.clone() as Arc<dyn Observer>);
    let scheduler =
        composition::github::scheduler(&github, clock, job_trace.clone(), options.github_scheduled);
    let import_fixture = None;
    #[cfg(debug_assertions)]
    let (scheduler, import_fixture) = if let Some(manual) = options.sync_fixture {
        let (scheduler, refresh) = sync_fixture::register(
            scheduler,
            store.clone(),
            &outbound,
            clock,
            job_trace,
            manual,
        )?;
        (scheduler, manual.then_some(refresh))
    } else {
        (scheduler, import_fixture)
    };
    store.record("backend_started", "Local backend is ready.")?;

    let (listener, address) = local_http::bind_loopback().await?;
    let token = format!("{}{}", random_uuid()?.simple(), random_uuid()?.simple());

    let (keep_alive, parent_closed) = local_http::app_session(parent_pipe)?;
    session.publish(address, &token)?;
    if let Some(setup) = &models.inference_setup {
        setup.resume_after_startup().await?;
    }
    tracing::info!(target: env!("CARGO_CRATE_NAME"), code = "backend_started", "Local backend is ready");
    if let Some(telemetry) = &telemetry {
        telemetry.start(Stage::Startup, None).finish(true);
    }

    let scheduler = scheduler.with_answer_history(store.clone(), clock);
    let scheduler = if let Some((workers, retrieval)) = models.inference.background_embedding() {
        scheduler.with_embedding_profiles(workers, retrieval)
    } else {
        scheduler
    };

    let api = http::router_with_services(
        store.clone(),
        &token,
        http::Services {
            telemetry: telemetry
                .as_ref()
                .map(|tel| tel.clone() as Arc<dyn Telemetry>),
            fixture: import_fixture,
            retrieval: models.inference.retrieval.clone(),
            answers: models.inference.answers.clone(),
            answer_history: Some(store.clone()),
            downloads: Some(models.downloads.clone()),
            runtime_setup: models.runtime_setup.clone(),
            artifact_storage: models.artifact_storage.clone(),
            inference_setup: models.inference_setup.clone(),
            github: Some(github),
            benchmark_directory: Some(directory.join("benchmark-corpora")),
        },
    );
    local_http::serve_http(
        listener,
        api,
        shutdown,
        interrupted,
        parent_closed,
        keep_alive,
        scheduler.stop_signal(),
    )
    .await?;

    models.stop().await;
    scheduler.stop().await;
    stop_telemetry(&store, telemetry.as_deref())?;
    Ok(())
}

#[cfg(all(target_os = "macos", debug_assertions))]
fn run_keychain_fixture(
    fixture: &credential_fixture::CredentialFixture,
    store: &SqliteStore,
) -> Result<(), ctxfab_server::application::Failure> {
    use ctxfab_server::{
        adapters::outbound::keychain::Keychain, application::credentials::CredentialStore,
    };
    let keychain = Keychain::noninteractive();
    let adapter = keychain
        .as_ref()
        .map(|adapter| adapter as &dyn CredentialStore)
        .map_err(|error| *error);
    fixture.run(adapter, store)
}

fn stop_telemetry(
    store: &SqliteStore,
    telemetry: Option<&EmbeddedTelemetry>,
) -> Result<(), ctxfab_server::application::Failure> {
    store.record("backend_stopped", "Local backend stopped.")?;
    if let Some(telemetry) = telemetry {
        telemetry.start(Stage::Shutdown, None).finish(true);
        telemetry.shutdown();
    }
    Ok(())
}

fn start_telemetry(directory: &Path, settings: &Settings) -> Option<Arc<EmbeddedTelemetry>> {
    if let Ok(telemetry) = EmbeddedTelemetry::open(
        &directory.join("telemetry.sqlite3"),
        settings.diagnostic_retention_hours,
        Limits {
            storage_limit_mb: settings.diagnostic_storage_limit_mb,
            ..Limits::default()
        },
    ) {
        Some(Arc::new(telemetry))
    } else {
        tracing::warn!(
            target: env!("CARGO_CRATE_NAME"),
            code = "telemetry_unavailable",
            "Local telemetry storage could not be opened"
        );
        None
    }
}
