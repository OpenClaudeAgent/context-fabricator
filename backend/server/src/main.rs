use std::ffi::OsStr;
use std::io;

use ctxfab_inference::supervisor::{GUARD_ARGUMENT, run_guard};
use ctxfab_server::runtime::session::SessionInUse;

#[cfg(all(target_os = "macos", debug_assertions))]
#[path = "qualification/credential_fixture.rs"]
mod credential_fixture;
#[cfg(debug_assertions)]
#[path = "qualification/sync_fixture.rs"]
mod sync_fixture;

mod composition;
mod launch;
mod local_http;
mod serve;

fn main() -> std::process::ExitCode {
    use std::process::ExitCode;
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Error: {error:?}");
            let in_use = error
                .downcast_ref::<io::Error>()
                .and_then(io::Error::get_ref)
                .is_some_and(<dyn std::error::Error + Send + Sync>::is::<SessionInUse>);
            if in_use {
                ExitCode::from(75)
            } else {
                ExitCode::FAILURE
            }
        }
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() == Some(OsStr::new(GUARD_ARGUMENT)) {
        return Ok(run_guard(args, composition::runtime_setup::verify_worker)?);
    }
    serve::serve()
}
