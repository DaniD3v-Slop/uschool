//! The vector side of the search (AI-written): texts embedded by an OpenAI-compatible embedder and kept in
//! Postgres with pgvector by the SHA-256 of the text, so equal text is embedded once for everyone. Vectors of other
//! models and of texts gone stay: a switch back or a text coming back needs no new embedding.

use std::{collections::HashMap, time::Duration};

use pgvector::Vector;
use serde::Deserialize;
use serde_json::json;
use tokio::sync::{Notify, watch};
use url::Url;

use crate::{
    db::{Db, UserId},
    error::{Error, Result},
    microsoft::join,
};

/// The dimension of every candidate model.
const DIMS: usize = 1024;

/// Texts per embedding request.
const BATCH: usize = 32;

/// The nearest texts of the user a query reads.
const NEAREST: i64 = 400;

/// The hash and text of every text with words, from both tables.
const TEXTS: &str = "SELECT hash, text FROM chunks WHERE hash IS NOT NULL AND text <> ''
                     UNION ALL SELECT hash, text FROM book_pages WHERE hash IS NOT NULL AND text <> ''";

/// Drops the vectors of texts no user has anymore. Only a deleted account calls it: a text that is gone for a sync
/// or two keeps its vectors.
pub(crate) async fn drop_gone(db: &Db) -> Result<()> {
    let c = db.conn().await?;
    hash_texts(&c).await?;
    let sql = format!("DELETE FROM embeddings WHERE hash NOT IN (SELECT hash FROM ({TEXTS}) t)");
    c.execute(&sql, &[]).await?;
    Ok(())
}

/// Fills in the hash of new texts; Postgres's sha256 is the same SHA-256 of the UTF-8 text.
async fn hash_texts(c: &deadpool_postgres::Object) -> Result<()> {
    for table in ["chunks", "book_pages"] {
        let sql = format!("UPDATE {table} SET hash = sha256(convert_to(text, 'UTF8')) WHERE hash IS NULL");
        c.execute(&sql, &[]).await?;
    }
    Ok(())
}

pub struct Vectors {
    http: reqwest::Client,
    embedder: Url,
    model: String,
    token: Option<String>,
    wake: Notify,
}

/// The embedder's answer, in any order.
#[derive(Deserialize)]
struct Embeddings {
    data: Vec<Embedding>,
}

#[derive(Deserialize)]
struct Embedding {
    index: usize,
    embedding: Vec<f32>,
}

impl Vectors {
    pub fn new(embedder: Url, model: String, token: Option<String>) -> reqwest::Result<Self> {
        // A batch of long texts takes a minute on a small CPU.
        let http = reqwest::Client::builder().connect_timeout(Duration::from_secs(5)).timeout(Duration::from_secs(600));
        Ok(Self { http: http.build()?, embedder, model, token, wake: Notify::new() })
    }

    /// New text came in.
    pub fn changed(&self) {
        self.wake.notify_one();
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    /// Embeds the texts without a vector: at the start, after each change and every 10 minutes; bumps `progress`
    /// after each batch.
    pub async fn run(&self, db: &Db, progress: &watch::Sender<()>) {
        loop {
            if let Err(e) = self.fill(db, progress).await {
                tracing::warn!("embedding: {e}");
            }
            let _ = tokio::time::timeout(Duration::from_secs(600), self.wake.notified()).await;
        }
    }

    async fn fill(&self, db: &Db, progress: &watch::Sender<()>) -> Result<()> {
        let model = &self.model;
        let c = db.conn().await?;
        hash_texts(&c).await?;

        // Shortest first: most texts are searchable soonest, and a batch of similar lengths pads little.
        let sql = format!(
            "SELECT hash FROM ({TEXTS}) t WHERE hash NOT IN (SELECT hash FROM embeddings WHERE model = $1)
             GROUP BY hash ORDER BY min(length(text))"
        );
        let missing: Vec<Vec<u8>> = c.query(&sql, &[&model]).await?.iter().map(|r| r.get(0)).collect();
        if !missing.is_empty() {
            tracing::info!("embedding {} texts", missing.len());
        }
        let insert =
            c.prepare("INSERT INTO embeddings (model, hash, v) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING").await?;
        let sql = format!("SELECT DISTINCT ON (hash) hash, text FROM ({TEXTS}) t WHERE hash = ANY($1)");
        for batch in missing.chunks(BATCH) {
            let rows = c.query(&sql, &[&batch]).await?;
            let mut texts: HashMap<Vec<u8>, String> = rows.iter().map(|r| (r.get(0), r.get(1))).collect();
            // A text that went since the list was read has nothing to embed.
            let batch: Vec<(&Vec<u8>, String)> = batch.iter().filter_map(|h| Some((h, texts.remove(h)?))).collect();
            let vectors = self.embed(&batch.iter().map(|(_, t)| t).collect::<Vec<_>>(), None).await?;
            for ((hash, _), v) in batch.iter().zip(vectors) {
                c.execute(&insert, &[&model, hash, &v]).await?;
            }
            progress.send_replace(());
        }
        Ok(())
    }

    async fn embed(&self, texts: &[impl AsRef<str>], timeout: Option<Duration>) -> Result<Vec<Vector>> {
        let texts: Vec<&str> = texts.iter().map(AsRef::as_ref).collect();
        let body = json!({"model": self.model, "input": texts});
        let mut req = self.http.post(join(&self.embedder, &["embeddings"], None)).json(&body);
        if let Some(token) = &self.token {
            req = req.bearer_auth(token);
        }
        if let Some(t) = timeout {
            req = req.timeout(t);
        }
        let mut data = req.send().await?.error_for_status()?.json::<Embeddings>().await?.data;
        data.sort_by_key(|e| e.index);
        let out: Vec<Vec<f32>> = data.into_iter().map(|e| e.embedding).collect();
        if out.len() != texts.len() || out.iter().any(|v| v.len() != DIMS) {
            return Err(Error::Upstream { service: None, status: 502, detail: "vectors of another shape".into() });
        }
        Ok(out.into_iter().map(Vector::from).collect())
    }

    /// The hashes of the user's texts nearest to `q`, nearest first.
    pub async fn nearest(&self, db: &Db, user: UserId, q: &str) -> Result<Vec<Vec<u8>>> {
        let model = &self.model;
        // Behind a batch of a running pass it waits: then the words alone answer.
        let v = self.embed(&[q], Some(Duration::from_secs(2))).await?.remove(0);
        let mut c = db.conn().await?;
        let tx = c.transaction().await?;
        // The index even while the table is small, and as many candidates as hashes asked for. The scan goes on past
        // the vectors of other models and other users' texts until it has that many.
        tx.batch_execute(
            "SET LOCAL hnsw.ef_search = 400; SET LOCAL hnsw.iterative_scan = relaxed_order; SET LOCAL enable_seqscan = off",
        )
        .await?;
        let sql = "SELECT hash FROM embeddings WHERE model = $3 AND hash IN (
                       SELECT c.hash FROM chunks c JOIN items i ON i.doc_id = c.doc_id WHERE i.user_id = $4
                       UNION ALL SELECT hash FROM book_pages WHERE user_id = $4)
                   ORDER BY v <=> $1 LIMIT $2";
        Ok(tx.query(sql, &[&v, &NEAREST, &model, &user]).await?.iter().map(|r| r.get(0)).collect())
    }
}
