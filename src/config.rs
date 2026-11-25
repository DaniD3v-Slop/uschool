//! Settings from the environment (AI-written). Everything the server stores lives in DATA_DIR/school.db.

use std::{net::SocketAddr, path::PathBuf};

use clap::{ArgAction, Parser, ValueEnum, builder::BoolishValueParser};
use url::Url;

#[derive(Parser, Debug, Clone)]
#[command(version, about = "School hub server")]
pub struct Config {
    #[arg(long, env = "LISTEN", default_value = "0.0.0.0:8000")]
    pub listen: SocketAddr,

    #[arg(long, env = "DATA_DIR", default_value = "/data")]
    pub data_dir: PathBuf,

    #[arg(long, env = "WEB_DIR", default_value = "/app/web")]
    pub web_dir: PathBuf,

    #[arg(long, env = "SECURE_COOKIES", default_value = "1", value_parser = BoolishValueParser::new(), action = ArgAction::Set)]
    pub secure_cookies: bool,

    /// The public host name; empty is none. Page requests on another name under the same parent domain are redirected to it.
    #[arg(long, env = "CANONICAL_HOST")]
    pub canonical_host: Option<String>,

    /// The server's public origin: the OIDC redirect and the links the MCP tools hand out.
    #[arg(long, env = "PUBLIC_URL")]
    pub public_url: Option<Url>,

    /// `oidc`, or `none` for one implicit local user (development and tests only).
    #[arg(long, env = "APP_AUTH", value_enum, default_value = "oidc")]
    pub app_auth: AppAuth,

    /// Exactly as the IdP's discovery document spells it (a trailing slash counts).
    #[arg(long, env = "OIDC_ISSUER")]
    pub oidc_issuer: Option<String>,

    #[arg(long, env = "OIDC_CLIENT_ID")]
    pub oidc_client_id: Option<String>,

    /// Absent or empty for a public client (PKCE only).
    #[arg(long, env = "OIDC_CLIENT_SECRET", hide_env_values = true)]
    pub oidc_client_secret: Option<String>,

    /// The one Moodle site users connect to.
    #[arg(long, env = "MOODLE_URL", default_value = "https://moodle.spengergasse.at/")]
    pub moodle_url: Url,

    /// Disk space each user's downloaded books may take.
    #[arg(long, env = "BOOK_QUOTA_GB", default_value_t = 10)]
    pub book_quota_gb: u64,

    /// The largest file the search downloads to index, in MB.
    #[arg(long, env = "RAG_FILE_LIMIT", default_value_t = 50)]
    pub rag_file_limit: usize,

    /// The `school-extract` service that reads PDF and Office files for the search; without it, only text files.
    #[arg(long, env = "EXTRACT_URL")]
    pub extract_url: Option<Url>,

    /// The text-embeddings-inference service for the search's vectors, with `VECTORS_URL`; without both, the search is
    /// full text only.
    #[arg(long, env = "EMBED_URL", requires = "vectors_url")]
    pub embed_url: Option<Url>,

    /// The Postgres with pgvector that keeps the vectors, as `postgres://user:password@host/db`.
    #[arg(long, env = "VECTORS_URL", requires = "embed_url")]
    pub vectors_url: Option<String>,

    #[arg(skip)]
    pub upstreams: Upstreams,
}

#[derive(ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppAuth {
    Oidc,
    None,
}

/// Base URLs of the services the server talks to; tests point them at mocks.
#[derive(Debug, Clone)]
pub struct Upstreams {
    pub ms_login: Url,
    pub teams_authz: Url,
    pub graph: Url,
    pub assignments: Url,
    /// Replaces every school's `https://{server}/WebUntis/` (tests).
    pub untis: Option<Url>,
    /// WebUntis' public school search.
    pub untis_schools: Url,
    pub books: digi4school::Sites,
    /// Lets OAuth client metadata documents come over http from any address (tests).
    pub local_client_documents: bool,
}

impl Default for Upstreams {
    fn default() -> Self {
        let url = |s: &str| Url::parse(s).expect("static URL");
        Self {
            ms_login: url("https://login.microsoftonline.com/organizations/oauth2/v2.0/"),
            teams_authz: url("https://teams.microsoft.com/api/authsvc/v1.0/authz"),
            graph: url("https://graph.microsoft.com/v1.0/"),
            assignments: url("https://assignments.onenote.com/api/v1.0/edu/"),
            untis: None,
            untis_schools: url("https://mobile.webuntis.com/ms/schoolquery2"),
            books: digi4school::Sites::default(),
            local_client_documents: false,
        }
    }
}
