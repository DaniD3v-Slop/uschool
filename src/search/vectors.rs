//! The vector side of the search (AI-written): texts embedded by a text-embeddings-inference service and kept in
//! Postgres with pgvector by the SHA-256 of the text, so equal text is embedded once for everyone.

use std::{
    collections::{HashMap, HashSet},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use deadpool_postgres::{
    Manager, Pool,
    tokio_postgres::{Config, NoTls},
};
use pgvector::Vector;
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio::sync::Notify;
use url::Url;

use crate::{
    db::Db,
    error::{Error, Result},
    microsoft::join,
};

/// The dimension of every candidate model.
const DIMS: usize = 1024;

/// Texts per embedding request.
const BATCH: usize = 32;

/// The nearest texts of all users a query reads; the user's own come out of them.
const NEAREST: i64 = 400;

const SCHEMA: &str = "
    CREATE EXTENSION IF NOT EXISTS vector;
    CREATE TABLE IF NOT EXISTS embeddings (
        model text NOT NULL,
        hash bytea NOT NULL,
        v vector(1024) NOT NULL,
        PRIMARY KEY (model, hash)
    );
    CREATE INDEX IF NOT EXISTS embeddings_v ON embeddings USING hnsw (v vector_cosine_ops);";

pub struct Vectors {
    http: reqwest::Client,
    embedder: Url,
    pool: Pool,
    /// Whether a pass has dropped the vectors of other models; until then a query has none.
    ready: AtomicBool,
    wake: Notify,
}

#[derive(Deserialize)]
struct Info {
    model_id: String,
}

impl Vectors {
    pub fn new(embedder: Url, store: &str) -> std::result::Result<Self, Box<dyn std::error::Error>> {
        let config: Config = store.parse()?;
        let pool = Pool::builder(Manager::new(config, NoTls)).max_size(4).build()?;
        // A batch of long texts takes a minute on a small CPU.
        let http = reqwest::Client::builder().connect_timeout(Duration::from_secs(5)).timeout(Duration::from_secs(600));
        Ok(Self { http: http.build()?, embedder, pool, ready: AtomicBool::new(false), wake: Notify::new() })
    }

    /// New text came in.
    pub fn changed(&self) {
        self.wake.notify_one();
    }

    /// Embeds the texts without a vector: at the start, after each change and every 10 minutes.
    pub async fn run(&self, db: &Db) {
        loop {
            if let Err(e) = self.fill(db).await {
                tracing::warn!("embedding: {e}");
            }
            let _ = tokio::time::timeout(Duration::from_secs(600), self.wake.notified()).await;
        }
    }

    async fn fill(&self, db: &Db) -> Result<()> {
        let info = self.http.get(join(&self.embedder, &["info"], None)).send().await?.error_for_status()?;
        let model = info.json::<Info>().await?.model_id;
        hash_texts(db)?;
        let pg = self.pool.get().await?;
        pg.batch_execute(SCHEMA).await?;

        // Vectors of another model or of texts gone are dropped.
        let sql = "SELECT hash, length(text) FROM chunks WHERE hash IS NOT NULL AND text <> ''
                   UNION ALL SELECT hash, length(text) FROM book_pages WHERE hash IS NOT NULL AND text <> ''";
        let wanted: HashMap<Vec<u8>, i64> = db.read(|c| {
            c.prepare(sql)?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()
        })?;
        pg.execute("DELETE FROM embeddings WHERE model <> $1", &[&model]).await?;
        let have: HashSet<Vec<u8>> =
            pg.query("SELECT hash FROM embeddings", &[]).await?.iter().map(|r| r.get(0)).collect();
        let gone: Vec<&Vec<u8>> = have.iter().filter(|h| !wanted.contains_key(*h)).collect();
        pg.execute("DELETE FROM embeddings WHERE hash = ANY($1)", &[&gone]).await?;
        self.ready.store(true, Ordering::Relaxed);

        // Shortest first: most texts are searchable soonest, and a batch of similar lengths pads little.
        let mut missing: Vec<(&Vec<u8>, &i64)> = wanted.iter().filter(|(h, _)| !have.contains(*h)).collect();
        missing.sort_by_key(|(_, len)| **len);
        let missing: Vec<&Vec<u8>> = missing.into_iter().map(|(h, _)| h).collect();
        if !missing.is_empty() {
            tracing::info!("embedding {} texts", missing.len());
        }
        let insert =
            pg.prepare("INSERT INTO embeddings (model, hash, v) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING").await?;
        let sql =
            "SELECT text FROM chunks WHERE hash = ?1 UNION ALL SELECT text FROM book_pages WHERE hash = ?1 LIMIT 1";
        for batch in missing.chunks(BATCH) {
            let texts: Vec<String> = db.read(|c| {
                let mut q = c.prepare_cached(sql)?;
                batch.iter().map(|h| q.query_row([h], |r| r.get(0))).collect()
            })?;
            for (hash, v) in batch.iter().zip(self.embed(&texts, None).await?) {
                pg.execute(&insert, &[&model, hash, &v]).await?;
            }
        }
        Ok(())
    }

    async fn embed(&self, texts: &[impl AsRef<str>], timeout: Option<Duration>) -> Result<Vec<Vector>> {
        let texts: Vec<&str> = texts.iter().map(AsRef::as_ref).collect();
        let body = json!({"inputs": texts, "normalize": false, "truncate": true});
        let mut req = self.http.post(join(&self.embedder, &["embed"], None)).json(&body);
        if let Some(t) = timeout {
            req = req.timeout(t);
        }
        let out: Vec<Vec<f32>> = req.send().await?.error_for_status()?.json().await?;
        if out.len() != texts.len() || out.iter().any(|v| v.len() != DIMS) {
            return Err(Error::Upstream { service: None, status: 502, detail: "vectors of another shape".into() });
        }
        Ok(out.into_iter().map(Vector::from).collect())
    }

    /// The hashes of the texts nearest to `q`, nearest first.
    pub async fn nearest(&self, q: &str) -> Result<Vec<Vec<u8>>> {
        if !self.ready.load(Ordering::Relaxed) {
            return Ok(vec![]);
        }
        // Behind a batch of a running pass it waits: then the words alone answer.
        let v = self.embed(&[q], Some(Duration::from_secs(2))).await?.remove(0);
        let mut pg = self.pool.get().await?;
        let tx = pg.transaction().await?;
        // The index even while the table is small, and as many candidates as hashes asked for. A pass leaves only the
        // vectors of `model`.
        tx.batch_execute("SET LOCAL hnsw.ef_search = 400; SET LOCAL enable_seqscan = off").await?;
        let sql = "SELECT hash FROM embeddings ORDER BY v <=> $1 LIMIT $2";
        Ok(tx.query(sql, &[&v, &NEAREST]).await?.iter().map(|r| r.get(0)).collect())
    }
}

/// Gives texts stored since the last pass their hash.
fn hash_texts(db: &Db) -> Result<()> {
    for table in ["chunks", "book_pages"] {
        loop {
            let select = format!("SELECT rowid, text FROM {table} WHERE hash IS NULL LIMIT 500");
            let rows: Vec<(i64, String)> =
                db.read(|c| c.prepare_cached(&select)?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())?;
            if rows.is_empty() {
                break;
            }
            let update = format!("UPDATE {table} SET hash = ?2 WHERE rowid = ?1");
            db.write(|c| {
                let tx = c.unchecked_transaction()?;
                for (rowid, text) in &rows {
                    tx.prepare_cached(&update)?.execute((rowid, Sha256::digest(text).to_vec()))?;
                }
                tx.commit()
            })?;
        }
    }
    Ok(())
}
