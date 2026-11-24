//! Settings from the environment (AI-written). Secrets are generated into DATA_DIR on first start.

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

    /// The public host name; page requests on another name under the same parent domain are redirected to it.
    #[arg(long, env = "CANONICAL_HOST")]
    pub canonical_host: Option<String>,

    /// Origin for the signed links the MCP tools hand out; without it they use the request's Host.
    #[arg(long, env = "PUBLIC_URL")]
    pub public_url: Option<Url>,

    /// `none` when a gate in front does the login, `password` anywhere else.
    #[arg(long, env = "APP_AUTH", value_enum, default_value = "password")]
    pub app_auth: AppAuth,

    /// Without it a password is generated into DATA_DIR/app-password.
    #[arg(long, env = "APP_PASSWORD", hide_env_values = true)]
    pub app_password: Option<String>,

    #[arg(skip)]
    pub upstreams: Upstreams,
}

#[derive(ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppAuth {
    None,
    Password,
}

/// Base URLs of the services the server talks to; tests point them at mocks.
#[derive(Debug, Clone)]
pub struct Upstreams {
    pub ms_login: Url,
    pub teams_authz: Url,
    pub graph: Url,
    pub assignments: Url,
}

impl Default for Upstreams {
    fn default() -> Self {
        let url = |s: &str| Url::parse(s).expect("static URL");
        Self {
            ms_login: url("https://login.microsoftonline.com/organizations/oauth2/v2.0/"),
            teams_authz: url("https://teams.microsoft.com/api/authsvc/v1.0/authz"),
            graph: url("https://graph.microsoft.com/v1.0/"),
            assignments: url("https://assignments.onenote.com/api/v1.0/edu/"),
        }
    }
}
