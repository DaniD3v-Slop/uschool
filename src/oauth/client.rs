//! OAuth clients (AI-written): a client id is either the https URL of the client's metadata document, fetched and
//! cached, or an id from dynamic registration, stored in `oauth_clients`. Every client is public: it proves nothing
//! but its redirect URI and the PKCE verifier.

use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use axum::http::StatusCode;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use serde::Deserialize;
use url::{Host, Url};

use super::Refusal;
use crate::{
    db::{Db, now},
    error::{Error, Result, truncate},
};

const DOCUMENT_TTL: Duration = Duration::from_secs(600);
const MAX_DOCUMENT: usize = 16 * 1024;
const MAX_REDIRECTS: usize = 5;
const MAX_REDIRECT_LEN: usize = 500;
/// Registered clients without a grant go a day after their last use.
const UNUSED: i64 = 24 * 3600;
const MAX_REGISTERED: i64 = 10_000;

#[derive(Debug)]
pub struct Client {
    pub id: String,
    pub name: String,
    pub redirect_uris: Vec<String>,
}

impl Client {
    /// Exact match, except that a loopback redirect may use any port (RFC 8252 7.3): native apps get one when they
    /// start.
    pub fn redirects_to(&self, uri: &str) -> bool {
        let loopback = |u: &str| Url::parse(u).ok().filter(|u| u.scheme() == "http" && is_loopback(u));
        let without_port = |mut u: Url| {
            let _ = u.set_port(None);
            u
        };
        self.redirect_uris.iter().any(|r| {
            r == uri || loopback(r).zip(loopback(uri)).is_some_and(|(r, u)| without_port(r) == without_port(u))
        })
    }
}

pub struct Clients {
    db: Arc<Db>,
    http: reqwest::Client,
    documents: moka::future::Cache<String, Arc<Client>>,
    /// Tests serve documents over http from 127.0.0.1.
    anywhere: bool,
}

#[derive(Deserialize)]
struct Document {
    client_id: String,
    client_name: String,
    redirect_uris: Vec<String>,
    token_endpoint_auth_method: Option<String>,
}

impl Clients {
    pub fn new(db: Arc<Db>, anywhere: bool) -> reqwest::Result<Self> {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .timeout(Duration::from_secs(5));
        let http = if anywhere { http } else { http.https_only(true).dns_resolver(Arc::new(PublicOnly)) };
        Ok(Self {
            db,
            http: http.build()?,
            documents: moka::future::Cache::builder().max_capacity(1000).time_to_live(DOCUMENT_TTL).build(),
            anywhere,
        })
    }

    /// The client of an id; `Err` says why there is none, for the error page.
    pub async fn get(&self, id: &str) -> Result<Arc<Client>, String> {
        if id.starts_with("https://") || (self.anywhere && id.starts_with("http://")) {
            return self.documents.try_get_with(id.to_owned(), self.fetch(id)).await.map_err(|e| (*e).clone());
        }

        let sql = "SELECT name, redirect_uris FROM oauth_clients WHERE id = $1";
        let row = async { Ok::<_, Error>(self.db.conn().await?.query_opt(sql, &[&id]).await?) }.await;
        match row.map(|r| r.map(|r| (r.get::<_, String>(0), r.get::<_, String>(1)))) {
            Ok(Some((name, uris))) => Ok(Arc::new(Client {
                id: id.to_owned(),
                name,
                redirect_uris: serde_json::from_str(&uris).unwrap_or_default(),
            })),
            Ok(None) => Err("Unknown client; register it again".to_owned()),
            Err(e) => {
                tracing::error!("client lookup: {e}");
                Err("The client can't be looked up right now".to_owned())
            }
        }
    }

    async fn fetch(&self, id: &str) -> Result<Arc<Client>, String> {
        let url = Url::parse(id).map_err(|_| "The client id is no URL")?;
        let host_ok = matches!(url.host(), Some(Host::Domain(_))) || self.anywhere;
        if url.as_str() != id || !host_ok || url.path() == "/" || !url.username().is_empty() || url.fragment().is_some()
        {
            return Err("The client id must be a plain https URL with a host name and a path".to_owned());
        }

        let failed = |e: reqwest::Error| {
            tracing::info!("client document {}: {e}", url.host_str().unwrap_or_default());
            "The client's metadata document can't be fetched".to_owned()
        };
        let mut res = self.http.get(url.clone()).header("accept", "application/json").send().await.map_err(failed)?;
        if !res.status().is_success() {
            return Err(format!("The client's metadata document answered {}", res.status().as_u16()));
        }
        let mut body = vec![];
        while let Some(chunk) = res.chunk().await.map_err(failed)? {
            body.extend_from_slice(&chunk);
            if body.len() > MAX_DOCUMENT {
                return Err("The client's metadata document is too large".to_owned());
            }
        }

        let doc: Document = serde_json::from_slice(&body)
            .map_err(|e| format!("Bad client metadata document: {}", truncate(e.to_string(), 120)))?;
        if doc.client_id != id {
            return Err("The metadata document names another client id".to_owned());
        }
        if doc.token_endpoint_auth_method.as_deref().is_some_and(|m| m != "none") {
            return Err("Only public clients (token_endpoint_auth_method none) can connect".to_owned());
        }
        check_redirects(&doc.redirect_uris)?;
        Ok(Arc::new(Client { id: doc.client_id, name: name(Some(doc.client_name)), redirect_uris: doc.redirect_uris }))
    }

    /// Dynamic registration (RFC 7591) for clients without a metadata document.
    pub async fn register(&self, name: Option<String>, redirect_uris: Vec<String>) -> Result<Client, Refusal> {
        check_redirects(&redirect_uris).map_err(|e| Refusal::bad("invalid_redirect_uri", e))?;
        let client = Client { id: crate::store::token(18), name: self::name(name), redirect_uris };
        let uris = serde_json::to_string(&client.redirect_uris).expect("strings serialize");
        let stored = async {
            let mut c = self.db.conn().await?;
            let tx = c.transaction().await?;
            // One registration at a time, so the count below holds until the insert.
            tx.execute("LOCK TABLE oauth_clients IN SHARE ROW EXCLUSIVE MODE", &[]).await?;
            tx.execute(
                "DELETE FROM oauth_clients WHERE used_at < $1
                 AND NOT EXISTS (SELECT 1 FROM oauth_grants WHERE client_id = oauth_clients.id)",
                &[&(now() - UNUSED)],
            )
            .await?;
            // Full: the oldest client without a grant makes room, so registering in bulk can't lock new clients out.
            let count: i64 = tx.query_one("SELECT count(*) FROM oauth_clients", &[]).await?.get(0);
            if count >= MAX_REGISTERED
                && tx
                    .execute(
                        "DELETE FROM oauth_clients WHERE id = (SELECT id FROM oauth_clients
                         WHERE NOT EXISTS (SELECT 1 FROM oauth_grants WHERE client_id = oauth_clients.id)
                         ORDER BY used_at LIMIT 1)",
                        &[],
                    )
                    .await?
                    == 0
            {
                return Ok::<_, Error>(false);
            }
            tx.execute(
                "INSERT INTO oauth_clients (id, name, redirect_uris, used_at) VALUES ($1, $2, $3, $4)",
                &[&client.id, &client.name, &uris, &now()],
            )
            .await?;
            tx.commit().await?;
            Ok(true)
        }
        .await?;
        if !stored {
            return Err(Refusal {
                status: StatusCode::SERVICE_UNAVAILABLE,
                error: "temporarily_unavailable",
                description: "Every registered client has a grant; none can make room".to_owned(),
            });
        }
        Ok(client)
    }

    /// Keeps a registered client while it is used.
    pub async fn used(&self, id: &str) -> Result<()> {
        let sql = "UPDATE oauth_clients SET used_at = $2 WHERE id = $1";
        self.db.conn().await?.execute(sql, &[&id, &now()]).await?;
        Ok(())
    }
}

fn name(name: Option<String>) -> String {
    let name: String = name.unwrap_or_default().chars().filter(|c| !c.is_control()).collect();
    let name = truncate(name.trim().to_owned(), 80);
    if name.is_empty() { "Unnamed app".to_owned() } else { name }
}

/// Redirect URIs go to https, to this computer, or to an app's reverse domain name scheme (RFC 8252 7.1), without a
/// fragment (OAuth 2.1).
fn check_redirects(uris: &[String]) -> Result<(), String> {
    if uris.is_empty() || uris.len() > MAX_REDIRECTS {
        return Err(format!("Give 1 to {MAX_REDIRECTS} redirect URIs"));
    }
    for uri in uris {
        let ok = uri.len() <= MAX_REDIRECT_LEN
            && Url::parse(uri).is_ok_and(|u| {
                u.fragment().is_none()
                    && u.username().is_empty()
                    && (u.scheme() == "https" && u.host().is_some()
                        || u.scheme() == "http" && is_loopback(&u)
                        || u.scheme().contains('.') && u.host().is_none())
            });
        if !ok {
            return Err(format!(
                "Redirect URIs must be https, loopback or reverse domain name URLs of at most {MAX_REDIRECT_LEN} bytes"
            ));
        }
    }
    Ok(())
}

fn is_loopback(u: &Url) -> bool {
    match u.host() {
        Some(Host::Domain(d)) => d == "localhost",
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// Resolves host names to public addresses only, so a client id can't make the server fetch from its own network.
struct PublicOnly;

impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let addrs: Vec<SocketAddr> =
                tokio::net::lookup_host((name.as_str(), 0)).await?.filter(|a| public(a.ip())).collect();
            if addrs.is_empty() {
                return Err("no public address".into());
            }
            Ok(Box::new(addrs.into_iter()) as Addrs)
        })
    }
}

fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            !(ip.is_unspecified()
                || ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_broadcast()
                || ip.is_documentation()
                || ip.is_multicast()
                || a == 0
                || a >= 240
                // Shared address space (carrier-grade NAT) and the IETF protocol block.
                || (a == 100 && b & 0xc0 == 64)
                || (a == 192 && b == 0 && ip.octets()[2] == 0))
        }
        IpAddr::V6(ip) => {
            // IPv4-mapped and NAT64 addresses reach IPv4 hosts.
            let [s0, s1, ..] = ip.segments();
            if let Some(v4) = ip.to_ipv4_mapped() {
                return public(v4.into());
            }
            if s0 == 0x64 && s1 == 0xff9b {
                let o = ip.octets();
                return public(IpAddr::from([o[12], o[13], o[14], o[15]]));
            }
            !(ip.is_unspecified()
                || ip.is_loopback()
                || ip.is_multicast()
                || ip.is_unique_local()
                || ip.is_unicast_link_local()
                || (s0 == 0x2001 && s1 == 0xdb8))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Client, check_redirects, public};

    #[test]
    fn only_public_addresses_resolve() {
        for ip in ["8.8.8.8", "2a00:1450:4001::1", "100.128.0.1"] {
            assert!(public(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "255.255.255.255",
            "::1",
            "::",
            "fd00::1",
            "fe80::1",
            "::ffff:10.0.0.1",
            "64:ff9b::a00:1",
            "2001:db8::1",
        ] {
            assert!(!public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn redirects_are_https_loopback_or_app_schemes_and_loopback_ports_vary() {
        let ok = |u: &str| check_redirects(&[u.to_owned()]).is_ok();
        assert!(ok("https://app.example/cb") && ok("http://127.0.0.1:33418/cb") && ok("http://localhost/cb"));
        assert!(ok("example.app:/cb"));
        assert!(!ok("http://app.example/cb") && !ok("https://app.example/cb#x") && !ok("myapp://cb"));
        assert!(!ok("example.app://host/cb") && !ok("example.app:/cb#x"));
        assert!(check_redirects(&[]).is_err());

        let c = Client {
            id: "c".into(),
            name: "c".into(),
            redirect_uris: vec!["http://127.0.0.1/cb".into(), "https://app.example/cb".into()],
        };
        assert!(c.redirects_to("http://127.0.0.1:5000/cb") && c.redirects_to("https://app.example/cb"));
        assert!(!c.redirects_to("http://127.0.0.1:5000/other") && !c.redirects_to("https://app.example:8443/cb"));
        assert!(!c.redirects_to("http://localhost:5000/cb"));
    }
}
