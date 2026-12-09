//! Process start-up and the HTTP server (Go main.go): flags, data folder, database, vault, the
//! listening socket on 127.0.0.1, the `LISTEN <port>` line, graceful shutdown on SIGINT/SIGTERM
//! (stop every live and wait for ffmpeg, give requests 3 s, then checkpoint the database).

use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use hyper::server::conn::http1;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::server::graceful::GracefulShutdown;
use phang_core::cli;
use tokio::net::TcpListener;

use crate::app::{self, App};

/// Everything `main` needs to run the engine.
pub struct Config {
    pub data_dir: String,
    pub web_dir: String,
    pub port: u16,
}

/// Parse the command line like Go's `flag` package (exits on bad flags, like `ExitOnError`).
pub fn config_from_args() -> Config {
    let mut args = std::env::args();
    let prog = args.next().unwrap_or_else(|| "phanglive-backend".into());
    let flags = match cli::parse_flags(args) {
        Ok(f) => f,
        Err(e) => {
            if e.exit_code() != 0 {
                eprintln!("{e}");
            }
            eprint!("{}", cli::usage(&prog));
            std::process::exit(e.exit_code());
        }
    };
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    let data = cli::resolve_data_dir(&flags.data, home.as_deref());
    let port = match u16::try_from(flags.port) {
        Ok(p) => p,
        Err(_) => fatal(&format!(
            "listen tcp: address {}: invalid port",
            cli::listen_addr(flags.port)
        )),
    };
    Config {
        data_dir: data.to_string_lossy().into_owned(),
        web_dir: flags.web,
        port,
    }
}

/// Go `log.Fatal`: a timestamped line on stderr, exit status 1.
fn fatal(msg: &str) -> ! {
    eprintln!("{} {msg}", chrono::Local::now().format("%Y/%m/%d %H:%M:%S"));
    std::process::exit(1);
}

/// Open everything and serve until SIGINT/SIGTERM.
pub async fn run(cfg: Config) {
    let (app, ln) = match open(&cfg).await {
        Ok(v) => v,
        Err(e) => fatal(&e),
    };
    let port = ln.local_addr().map(|a| a.port()).unwrap_or(cfg.port);
    {
        let mut out = std::io::stdout().lock();
        let _ = out.write_all(cli::listen_line(port).as_bytes());
        let _ = out.flush();
    }
    serve(ln, Arc::clone(&app), shutdown_signal()).await;
    checkpoint(&app).await;
}

/// Data folder, database, vault, the engine state and the listening socket (Go `main` up to
/// `srv.Serve`). Errors are the texts `run` prints with `log.Fatal`.
async fn open(cfg: &Config) -> Result<(Arc<App>, TcpListener), String> {
    let dir = Path::new(&cfg.data_dir);
    if let Err(e) = cli::ensure_data_dir(dir) {
        return Err(format!(
            "mkdir {}: {}",
            cfg.data_dir,
            crate::media::errno_text(&e)
        ));
    }
    let db = phang_core::Db::open(cli::db_path(dir)).map_err(|e| crate::model::sql_err(&e))?;
    let vault = phang_vault::Vault::load_or_create(dir).map_err(|e| e.to_string())?;
    let cookie = phang_vault::CookieClient::new().map_err(|e| e.to_string())?;
    for (from, to) in db.legacy_renamed() {
        eprintln!("db: old-layout table {from} renamed to {to}");
        let _ = db.audit("db.legacy_table", &format!("{from} -> {to}"));
    }
    let _ = db.close_stale_sessions();
    let app = App::new(
        db,
        cfg.data_dir.clone(),
        cfg.web_dir.clone(),
        vault,
        cookie,
        phang_media::Tunables::default(),
        tokio::runtime::Handle::current(),
    );
    // Rows a crash left in 'preparing' can be prepared again.
    app.media.recover_interrupted_prepares().await;
    app.start_promo_loop();

    let ln = TcpListener::bind(cli::listen_addr(i64::from(cfg.port)))
        .await
        .map_err(|e| {
            format!(
                "listen tcp {}: bind: {}",
                cli::listen_addr(i64::from(cfg.port)),
                crate::media::errno_text(&e)
            )
        })?;
    Ok((app, ln))
}

/// Go `db.Close()` after shutdown: fold the WAL back into the database file.
async fn checkpoint(app: &Arc<App>) {
    let a = Arc::clone(app);
    let _ = tokio::task::spawn_blocking(move || {
        let _ = a.db.checkpoint_truncate();
    })
    .await;
}

/// The engine running inside another program (the desktop app): same start-up as
/// [`run`] minus the `LISTEN` line and the signal handling. Port 0 picks a free port.
pub struct Engine {
    pub app: Arc<App>,
    /// The port actually bound on 127.0.0.1.
    pub port: u16,
    stop: std::sync::Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    served: tokio::sync::Mutex<Option<tokio::task::JoinHandle<()>>>,
}

/// Start the engine on the current tokio runtime.
pub async fn start(cfg: Config) -> Result<Engine, String> {
    let (app, ln) = open(&cfg).await?;
    let port = ln.local_addr().map(|a| a.port()).unwrap_or(cfg.port);
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let served = tokio::spawn(serve(ln, Arc::clone(&app), async move {
        let _ = rx.await;
    }));
    Ok(Engine {
        app,
        port,
        stop: std::sync::Mutex::new(Some(tx)),
        served: tokio::sync::Mutex::new(Some(served)),
    })
}

impl Engine {
    /// One request through the engine without a socket: the same path a loopback HTTP request
    /// takes (Host guard, mux, handler). `path` may carry a query. Returns status and body.
    pub async fn call(
        &self,
        method: &str,
        path: &str,
        body: Option<Vec<u8>>,
    ) -> (u16, bytes::Bytes) {
        let mut b = http::Request::builder()
            .method(method)
            .uri(path)
            .header(http::header::HOST, format!("127.0.0.1:{}", self.port));
        if body.is_some() {
            b = b.header(http::header::CONTENT_TYPE, "application/json");
        }
        let req = match b.body(Body::from(body.unwrap_or_default())) {
            Ok(r) => r,
            Err(_) => return (400, bytes::Bytes::new()),
        };
        let resp = app::handle(Arc::clone(&self.app), req).await;
        let status = resp.status().as_u16();
        let bytes = http_body_util::BodyExt::collect(resp.into_body())
            .await
            .map(|c| c.to_bytes())
            .unwrap_or_default();
        (status, bytes)
    }

    /// Like SIGTERM to the binary: stop accepting, stop every live and wait for ffmpeg, give
    /// open requests up to 3 s, then checkpoint the database. Safe to call more than once.
    pub async fn shutdown(&self) {
        let tx = crate::app::lock(&self.stop).take();
        let Some(tx) = tx else { return };
        let _ = tx.send(());
        if let Some(h) = self.served.lock().await.take() {
            let _ = h.await;
        }
        checkpoint(&self.app).await;
    }
}

#[cfg(unix)]
async fn shutdown_signal() {
    use tokio::signal::unix::{SignalKind, signal};
    let mut term = signal(SignalKind::terminate()).ok();
    let int = tokio::signal::ctrl_c();
    match term.as_mut() {
        Some(t) => {
            tokio::select! {
                _ = int => {}
                _ = t.recv() => {}
            }
        }
        None => {
            let _ = int.await;
        }
    }
}

#[cfg(not(unix))]
async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
}

/// Accept connections until `stop` resolves; then stop every live and give open requests up
/// to [`cli::SHUTDOWN_TIMEOUT_SECS`] seconds (Go `StopAll` + `srv.Shutdown`).
pub async fn serve(ln: TcpListener, app: Arc<App>, stop: impl std::future::Future<Output = ()>) {
    let graceful = GracefulShutdown::new();
    let mut builder = http1::Builder::new();
    builder
        .timer(TokioTimer::new())
        .header_read_timeout(Duration::from_secs(cli::READ_HEADER_TIMEOUT_SECS));
    tokio::pin!(stop);
    loop {
        tokio::select! {
            res = ln.accept() => {
                let Ok((stream, _)) = res else { continue };
                let _ = stream.set_nodelay(true);
                let app = Arc::clone(&app);
                let svc = hyper::service::service_fn(move |req: hyper::Request<hyper::body::Incoming>| {
                    let app = Arc::clone(&app);
                    async move {
                        let req = req.map(Body::new);
                        Ok::<_, std::convert::Infallible>(app::handle(app, req).await)
                    }
                });
                let conn = builder.serve_connection(TokioIo::new(stream), svc);
                let conn = graceful.watch(conn);
                tokio::spawn(async move {
                    let _ = conn.await;
                });
            }
            () = &mut stop => break,
        }
    }
    drop(ln);
    // Go `StopAll`, but waits until every ffmpeg (lives, silence watchers, preparations) is
    // gone and every session row is closed.
    app.media.stop_all().await;
    let _ = tokio::time::timeout(
        Duration::from_secs(cli::SHUTDOWN_TIMEOUT_SECS),
        graceful.shutdown(),
    )
    .await;
}
