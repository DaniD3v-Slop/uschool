use axum::serve::ListenerExt;
use clap::Parser;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")))
        .init();

    let config = uschool::config::Config::parse();
    let listener = tokio::net::TcpListener::bind(config.listen).await?;
    let app = uschool::App::new(config).await?;
    tokio::spawn(uschool::search::nightly(app.clone()));
    tokio::spawn(uschool::search::retry(app.clone()));
    tokio::spawn(uschool::search::embed(app.clone()));
    tracing::info!("listening on {}", listener.local_addr()?);
    // Files go out as headers then body: with Nagle on, the body waits for the client's delayed ACK (40 ms).
    let listener = listener.tap_io(|tcp| {
        if let Err(e) = tcp.set_nodelay(true) {
            tracing::debug!("TCP_NODELAY: {e}");
        }
    });
    axum::serve(listener, uschool::router(app)).with_graceful_shutdown(shutdown()).await?;
    Ok(())
}

async fn shutdown() {
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("SIGTERM handler");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
}
