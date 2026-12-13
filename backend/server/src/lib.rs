//! Backend domain, application contracts, and platform adapters.

pub mod adapters;
#[path = "composition/api.rs"]
mod api_composition;
pub mod application;
pub mod domain;
mod entropy;
pub mod runtime;
