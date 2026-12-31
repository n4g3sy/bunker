//! The accept loop. Written by hand so that going offline can cut connections the way a dead
//! server or network does, instead of answering with an error.

use std::convert::Infallible;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use axum::Router;
use hyper::service::{Service as _, service_fn};
use hyper_util::rt::TokioIo;
use hyper_util::service::TowerToHyperService;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, oneshot};

use crate::Error;
use crate::api;
use crate::state::App;

/// A server thread; dropping it closes the listener and every connection.
pub(crate) struct Server {
    stop: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            // The thread may already be gone.
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            // A panic there has already been reported on stderr.
            let _ = thread.join();
        }
    }
}

pub(crate) fn start(app: Arc<App>, port: u16) -> Result<(Server, SocketAddr), Error> {
    let bind = |source| Error::Bind { port, source };
    // Bound here so that a busy port is an error of `start`, not of the thread.
    let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port)).map_err(bind)?;
    listener.set_nonblocking(true).map_err(bind)?;
    let address = listener.local_addr().map_err(bind)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(4)
        .build()
        .map_err(Error::Thread)?;
    let (stop, stopped) = oneshot::channel();
    let thread = std::thread::Builder::new()
        .name("mock-silo".to_owned())
        .spawn(move || runtime.block_on(accept(app, listener, stopped)))
        .map_err(Error::Thread)?;
    Ok((Server { stop: Some(stop), thread: Some(thread) }, address))
}

async fn accept(app: Arc<App>, listener: std::net::TcpListener, mut stopped: oneshot::Receiver<()>) {
    let Ok(listener) = TcpListener::from_std(listener) else {
        return;
    };
    let router = api::router(Arc::clone(&app));
    tokio::spawn(api::watch_requests(Arc::clone(&app)));
    tokio::spawn(api::watch_rooms(Arc::clone(&app)));
    loop {
        tokio::select! {
            _ = &mut stopped => return,
            accepted = listener.accept() => {
                if let Ok((stream, _)) = accepted {
                    tokio::spawn(connection(Arc::clone(&app), router.clone(), stream));
                }
            }
        }
    }
}

async fn connection(app: Arc<App>, router: Router, stream: TcpStream) {
    // Whether the last request was one of `/mock/*`, which stay reachable while offline.
    let control = Arc::new(AtomicBool::new(false));
    let cut = Arc::new(Notify::new());
    let mut offline = app.offline.subscribe();
    let service = {
        let (app, control, cut) = (app, Arc::clone(&control), Arc::clone(&cut));
        let inner = TowerToHyperService::new(router);
        service_fn(move |request: hyper::Request<hyper::body::Incoming>| {
            let is_control = request.uri().path().starts_with("/mock/");
            control.store(is_control, Ordering::Relaxed);
            let answer = if !is_control && app.is_offline() {
                app.store().record(request.method().as_str(), request.uri().path(), 0);
                cut.notify_one();
                None
            } else {
                Some(inner.call(request))
            };
            async move {
                match answer {
                    Some(answer) => answer.await,
                    None => std::future::pending::<Result<_, Infallible>>().await,
                }
            }
        })
    };
    let served =
        hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(stream), service).with_upgrades();
    let went_offline = async {
        while offline.changed().await.is_ok() {
            if *offline.borrow_and_update() && !control.load(Ordering::Relaxed) {
                return;
            }
        }
        std::future::pending::<()>().await;
    };
    tokio::select! {
        // A client that hangs up is not a problem to report.
        _ = served => {}
        () = cut.notified() => {}
        () = went_offline => {}
    }
}
