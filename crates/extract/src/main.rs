//! `school-extract` (AI-written): the text of PDF and Office files, page by page, for the school hub's search.
//!
//! `POST /` with the file as the body answers `[{page, text}]`, `page` from 1 or null when the format has none, or 422
//! when the file can't be read. The type comes from the bytes, else from `Content-Type`: names and listed types can be
//! wrong. It reads one file at a time and needs no network or disk: run it on an internal network, read-only, with a
//! memory limit.

use std::{net::SocketAddr, sync::Arc, time::Duration};

use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode, header::CONTENT_TYPE},
    routing::post,
};
use clap::Parser;
use serde::Serialize;
use tokio::sync::Semaphore;
use tracing_subscriber::EnvFilter;
use xberg::{ExtractInput, ExtractionConfig, PageConfig, SecurityLimits};

#[derive(Parser)]
struct Args {
    #[arg(long, env = "LISTEN", default_value = "0.0.0.0:8001")]
    listen: SocketAddr,
    /// The largest file in MiB.
    #[arg(long, env = "RAG_FILE_LIMIT", default_value_t = 50)]
    file_limit: usize,
}

#[derive(Serialize)]
struct Part {
    page: Option<u32>,
    text: String,
}

/// Text past this many bytes is left out: an index needs no more, and a small file can unpack to far more.
const TEXT_LIMIT: usize = 8 << 20;

/// Types that tell only the container, not the format: the given type says more.
const GENERIC: [&str; 4] = ["application/zip", "application/x-ole-storage", "application/octet-stream", "text/plain"];

/// A file that takes longer stops the process, which the container restarts: the work can't be cancelled.
const TIMEOUT: Duration = Duration::from_secs(120);

/// More pages take minutes even when tiny.
const PAGE_LIMIT: usize = 2000;

// Few threads: the container allows 64 tasks, whatever the host's cores.
#[tokio::main(worker_threads = 2)]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")))
        .init();

    let args = Args::parse();
    let app = Router::new()
        .route("/", post(extract))
        .layer(DefaultBodyLimit::max(args.file_limit << 20))
        .with_state(Arc::new(Semaphore::new(1)));
    let listener = tokio::net::TcpListener::bind(args.listen).await?;
    tracing::info!("listening on {}", listener.local_addr()?);
    axum::serve(listener, app).with_graceful_shutdown(shutdown()).await?;
    Ok(())
}

async fn extract(
    State(turn): State<Arc<Semaphore>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Vec<Part>>, (StatusCode, String)> {
    let given = headers.get(CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or_default();
    let mime = match xberg::detect_mime_type_from_bytes(&body) {
        Ok(m) if !GENERIC.contains(&m.as_str()) => m,
        _ => given.to_owned(),
    };
    let turn = turn.acquire_owned().await.expect("never closed");
    let config = ExtractionConfig {
        use_cache: false,
        disable_ocr: true,
        pages: Some(PageConfig { extract_pages: true, ..Default::default() }),
        // A few MiB of zipped text can unpack to more than the memory limit holds.
        security_limits: Some(SecurityLimits {
            max_pages: Some(PAGE_LIMIT),
            max_content_size: 16 << 20,
            max_archive_size: 32 << 20,
            ..Default::default()
        }),
        ..Default::default()
    };
    let input = ExtractInput::from_bytes(body, mime, None);
    // On its own thread, so the timeout fires even while the extraction doesn't yield.
    let rt = tokio::runtime::Handle::current();
    let (done, finished) = tokio::sync::oneshot::channel::<()>();
    let work = tokio::task::spawn_blocking(move || {
        let (_turn, _done) = (turn, done);
        rt.block_on(xberg::extract(input, &config))
    });
    // Its own task, so it fires too when the client hangs up and the request is dropped; after the answer below.
    tokio::spawn(async {
        if tokio::time::timeout(TIMEOUT + Duration::from_secs(1), finished).await.is_err() {
            std::process::exit(1);
        }
    });

    let unreadable = |e: String| {
        tracing::info!("unreadable: {e}");
        (StatusCode::UNPROCESSABLE_ENTITY, e)
    };
    let out = match tokio::time::timeout(TIMEOUT, work).await {
        Ok(Ok(Ok(out))) => out,
        Ok(Ok(Err(e))) => return Err(unreadable(e.to_string())),
        Ok(Err(panic)) => return Err(unreadable(format!("the extraction panicked: {panic}"))),
        Err(_) => return Err(unreadable("took too long".into())),
    };

    let Some(doc) = out.results.into_iter().next() else {
        return Err(unreadable(out.errors.into_iter().next().map(|e| e.message).unwrap_or_default()));
    };
    let parts = match doc.pages.filter(|p| !p.is_empty()) {
        Some(pages) => pages.into_iter().map(|p| Part { page: Some(p.page_number), text: p.content }).collect(),
        None => vec![Part { page: None, text: doc.content }],
    };
    let mut left = TEXT_LIMIT;
    Ok(Json(
        parts
            .into_iter()
            .map_while(|mut p| {
                // Control characters tell nothing and grow sixfold in JSON.
                p.text.retain(|c| matches!(c, '\n' | '\t') || !c.is_control());
                if left == 0 {
                    return None;
                }
                let mut end = p.text.len().min(left);
                while !p.text.is_char_boundary(end) {
                    end -= 1;
                }
                p.text.truncate(end);
                left -= end;
                Some(p)
            })
            .filter(|p| !p.text.is_empty())
            .collect(),
    ))
}

async fn shutdown() {
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("SIGTERM handler");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
}
