//! The Postgres database at DATABASE_URL (AI-written), with pgvector for the search's vectors. The schema lives in
//! `migrations/`, applied on start.

use deadpool_postgres::{
    Manager, Object, Pool,
    tokio_postgres::{Config, NoTls},
};
use postgres_types::{FromSql, ToSql};
use serde::{Serialize, de::DeserializeOwned};

use crate::error::{Error, Result};

mod embedded {
    refinery::embed_migrations!("migrations");
}

/// A row of `users`: whose data a request reads and writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, ToSql, FromSql)]
#[postgres(transparent)]
pub struct UserId(pub i64);

pub struct Db {
    pool: Pool,
}

/// Seconds since the epoch, the unit of every `*_at` column.
pub fn now() -> i64 {
    jiff::Timestamp::now().as_second()
}

impl Db {
    /// Connects to `url` (`postgres://user:password@host/db`) and brings the schema up to date.
    pub async fn open(url: &str) -> Result<Self, Box<dyn std::error::Error>> {
        let config: Config = url.parse()?;
        let pool = Pool::builder(Manager::new(config, NoTls)).max_size(16).build()?;
        let mut conn = pool.get().await?;
        embedded::migrations::runner().run_async(&mut **conn).await?;
        Ok(Self { pool })
    }

    /// A connection from the pool, back in it when dropped.
    pub async fn conn(&self) -> Result<Object> {
        Ok(self.pool.get().await?)
    }

    /// The stored login of `service` (a `logins.service` value).
    pub async fn login<T: DeserializeOwned>(&self, user: UserId, service: &str) -> Result<Option<T>> {
        let sql = "SELECT data FROM logins WHERE user_id = $1 AND service = $2";
        let data: Option<String> = self.conn().await?.query_opt(sql, &[&user, &service]).await?.map(|r| r.get(0));
        data.map(|d| serde_json::from_str(&d).map_err(|e| Error::Internal(std::io::Error::other(e)))).transpose()
    }

    pub async fn set_login(&self, user: UserId, service: &str, data: &impl Serialize) -> Result<()> {
        let data = serde_json::to_string(data).expect("logins serialize");
        let sql = "INSERT INTO logins (user_id, service, data) VALUES ($1, $2, $3)
                   ON CONFLICT (user_id, service) DO UPDATE SET data = excluded.data";
        self.conn().await?.execute(sql, &[&user, &service, &data]).await?;
        Ok(())
    }

    pub async fn delete_login(&self, user: UserId, service: &str) -> Result<()> {
        let sql = "DELETE FROM logins WHERE user_id = $1 AND service = $2";
        self.conn().await?.execute(sql, &[&user, &service]).await?;
        Ok(())
    }
}
