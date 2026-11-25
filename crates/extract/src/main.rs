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
use xberg::{ExtractInput, ExtractionConfig, PageConfig};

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

/// A file that takes longer stops the process, which the container restarts: the work can't be cancelled.
const TIMEOUT: Duration = Duration::from_secs(120);

#[tokio::main]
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
    let mime = xberg::detect_mime_type_from_bytes(&body)
        .unwrap_or_else(|_| headers.get(CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or_default().to_owned());
    let turn = turn.acquire_owned().await.expect("never closed");
    let config = ExtractionConfig {
        use_cache: false,
        disable_ocr: true,
        pages: Some(PageConfig { extract_pages: true, ..Default::default() }),
        ..Default::default()
    };
    let input = ExtractInput::from_bytes(body, mime, None);
    // On its own thread, so the timeout fires even while the extraction doesn't yield.
    let rt = tokio::runtime::Handle::current();
    let work = tokio::task::spawn_blocking(move || {
        let _turn = turn;
        rt.block_on(xberg::extract(input, &config))
    });

    let unreadable = |e: String| {
        tracing::info!("unreadable: {e}");
        (StatusCode::UNPROCESSABLE_ENTITY, e)
    };
    let out = match tokio::time::timeout(TIMEOUT, work).await {
        Ok(Ok(Ok(out))) => out,
        Ok(Ok(Err(e))) => return Err(unreadable(e.to_string())),
        Ok(Err(panic)) => return Err(unreadable(format!("the extraction panicked: {panic}"))),
        Err(_) => {
            tokio::spawn(async {
                tokio::time::sleep(Duration::from_secs(1)).await;
                std::process::exit(1);
            });
            return Err(unreadable("took too long".into()));
        }
    };

    let Some(doc) = out.results.into_iter().next() else {
        return Err(unreadable(out.errors.into_iter().next().map(|e| e.message).unwrap_or_default()));
    };
    Ok(Json(match doc.pages.filter(|p| !p.is_empty()) {
        Some(pages) => pages.into_iter().map(|p| Part { page: Some(p.page_number), text: p.content }).collect(),
        None => vec![Part { page: None, text: doc.content }],
    }))
}

async fn shutdown() {
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("SIGTERM handler");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
}
