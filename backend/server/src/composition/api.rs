use std::sync::Arc;

use axum::Router;

use crate::{
    adapters::{
        inbound::http::{Services, build_router},
        outbound::sqlite::benchmark_storage,
    },
    application::{
        answers::{
            active::ActiveAnswers,
            benchmark::{preparation::Preparations, storage::BenchmarkStorage},
        },
        ports::Repository,
    },
};

pub fn router(repository: Arc<dyn Repository>, token: &str) -> Router {
    router_with_services(repository, token, Services::default())
}

pub fn router_with_services(
    repository: Arc<dyn Repository>,
    token: &str,
    services: Services,
) -> Router {
    let storage = benchmark_storage(services.benchmark_directory.clone());
    router_with_benchmark_storage(repository, token, services, storage)
}

/// Builds the API using the supplied benchmark storage and fresh session operations.
pub fn router_with_benchmark_storage(
    repository: Arc<dyn Repository>,
    token: &str,
    services: Services,
    benchmark_storage: BenchmarkStorage,
) -> Router {
    build_router(
        repository,
        token,
        services,
        benchmark_storage,
        ActiveAnswers::default(),
        Preparations::default(),
    )
}
