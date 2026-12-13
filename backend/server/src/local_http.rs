use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::time::Duration;

use tokio::net::TcpListener;
use tokio::signal::unix::Signal;
use tokio::sync::{oneshot, watch};

pub(super) async fn serve_http(
    listener: TcpListener,
    api: axum::Router,
    mut shutdown: Signal,
    mut interrupted: Signal,
    parent_closed: oneshot::Receiver<()>,
    keep_alive: Option<oneshot::Sender<()>>,
    stop_jobs: watch::Sender<bool>,
) -> io::Result<()> {
    let (stopping, stop_requested) = oneshot::channel();
    let serve = async {
        axum::serve(listener, api)
            .with_graceful_shutdown(async move {
                let _keep_alive = keep_alive;
                tokio::select! {
                    _ = shutdown.recv() => {}
                    _ = interrupted.recv() => {}
                    _ = parent_closed => {}
                }
                stop_jobs.send_replace(true);
                let _ = stopping.send(());
            })
            .await
    };
    let deadline = async {
        let _ = stop_requested.await;
        tokio::time::sleep(Duration::from_secs(3)).await;
    };
    tokio::select! {
        result = serve => result,
        () = deadline => {
            tracing::warn!(
                target: env!("CARGO_CRATE_NAME"),
                code = "shutdown_timeout",
                "Closing remaining local connections"
            );
            Ok(())
        },
    }
}

pub(super) async fn bind_loopback() -> io::Result<(TcpListener, SocketAddrV4)> {
    let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).await?;
    let SocketAddr::V4(address) = listener.local_addr()? else {
        return Err(io::Error::other("unexpected address family"));
    };
    Ok((listener, address))
}

pub(super) fn app_session(
    parent_pipe: bool,
) -> io::Result<(Option<oneshot::Sender<()>>, oneshot::Receiver<()>)> {
    let (closed, parent_closed) = oneshot::channel();
    if !parent_pipe {
        return Ok((Some(closed), parent_closed));
    }
    std::thread::Builder::new()
        .name("app-session".to_owned())
        .spawn(move || {
            let _ = io::copy(&mut io::stdin().lock(), &mut io::sink());
            let _ = closed.send(());
        })?;
    Ok((None, parent_closed))
}
