//! Microsoft sign-in (AI-written): device code flow with the Teams public client, one refresh token for everything.
//! The refresh token (the user's `microsoft` login row) is exchanged per resource: spaces (api.spaces.skype.com) for the chat
//! service's skype token, graph for Graph and the Assignments backend.

use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;
use utoipa::ToSchema;

use super::{Capped, Microsoft, join};
use crate::error::{Error, Result, Service};

/// The `logins.service` of the Microsoft account.
pub const SERVICE: &str = "microsoft";
const CLIENT_ID: &str = "1fec8e78-bce4-4aaf-ab1b-5451cc387264";
pub const SPACES: &str = "https://api.spaces.skype.com/.default";
pub const GRAPH: &str = "https://graph.microsoft.com/.default";

pub struct Skype {
    token: String,
    chat_service: Url,
    expires: SystemTime,
}

#[derive(Serialize, Deserialize)]
pub struct Stored {
    pub refresh_token: String,
}

/// A running device login, for the UI.
#[derive(Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    #[serde(skip)]
    id: u64,
    state: DeviceState,
    user_code: String,
    url: String,
    /// Unix seconds.
    expires_at: f64,
}

#[derive(Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum DeviceState {
    Pending,
    Done,
    Failed,
    Expired,
}

#[derive(Deserialize)]
struct DeviceCode {
    device_code: String,
    user_code: String,
    verification_uri: String,
    expires_in: u64,
    #[serde(default = "default_interval")]
    interval: u64,
}

fn default_interval() -> u64 {
    5
}

static DEVICE_IDS: AtomicU64 = AtomicU64::new(0);

fn epoch() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).expect("clock after 1970").as_secs_f64()
}

/// `expires_in` comes as a number or a numeric string.
fn seconds(v: &Value) -> u64 {
    v.as_u64().or_else(|| v.as_str()?.parse().ok()).unwrap_or(3600)
}

impl Microsoft {
    pub fn connected(&self) -> bool {
        self.refresh.lock().expect("lock").is_some()
    }

    pub fn device(&self) -> Option<Device> {
        self.device.lock().expect("lock").clone()
    }

    /// Under the `refreshing` lock.
    async fn save(&self, refresh: &str) -> Result<()> {
        self.db.set_login(self.user, SERVICE, &Stored { refresh_token: refresh.to_owned() }).await?;
        *self.refresh.lock().expect("lock") = Some(refresh.to_owned());
        Ok(())
    }

    /// Forgets the account and everything cached for it.
    async fn forget(&self) -> Result<()> {
        self.access.lock().expect("lock").clear();
        *self.skype.lock().expect("lock") = None;
        self.cache.forget(self.user, "microsoft").await
    }

    /// Under the `refreshing` lock: a device login that finishes now is either saved before this or sees it was
    /// cancelled.
    pub async fn logout(&self) -> Result<()> {
        let _guard = self.refreshing.lock().await;
        *self.device.lock().expect("lock") = None;
        self.drop_login().await
    }

    /// Under the `refreshing` lock.
    async fn drop_login(&self) -> Result<()> {
        *self.refresh.lock().expect("lock") = None;
        self.forget().await?;
        self.db.delete_login(self.user, SERVICE).await
    }

    pub async fn start_device_login(self: &Arc<Self>) -> Result<Device> {
        let res = self
            .http
            .post(join(&self.up.ms_login, &["devicecode"], None))
            .form(&[("client_id", CLIENT_ID), ("scope", &format!("{SPACES} offline_access openid profile"))])
            .send()
            .await?;
        let code: DeviceCode = super::check(res).await?.json_capped().await?;
        let device = Device {
            id: DEVICE_IDS.fetch_add(1, Ordering::Relaxed),
            state: DeviceState::Pending,
            user_code: code.user_code,
            url: code.verification_uri,
            expires_at: epoch() + code.expires_in as f64,
        };
        // Under the `refreshing` lock, so an older device login can't save after this.
        let _guard = self.refreshing.lock().await;
        *self.device.lock().expect("lock") = Some(device.clone());
        tokio::spawn(self.clone().poll_device(device.id, code.device_code, code.interval, device.expires_at));
        Ok(device)
    }

    /// Polls until the user signed in, the code expired or a newer device login replaced this one.
    async fn poll_device(self: Arc<Self>, id: u64, code: String, mut interval: u64, expires_at: f64) {
        let current = || self.device.lock().expect("lock").as_ref().is_some_and(|d| d.id == id);
        let set = |state| {
            if let Some(d) = self.device.lock().expect("lock").as_mut().filter(|d| d.id == id) {
                d.state = state;
            }
        };

        while epoch() < expires_at && current() {
            tokio::time::sleep(Duration::from_secs(interval)).await;
            let form = [
                ("client_id", CLIENT_ID),
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ("device_code", &code),
            ];
            let res = self.http.post(join(&self.up.ms_login, &["token"], None)).form(&form).send().await;
            let Ok(body) = (match res {
                Ok(res) => res.json_capped::<Value>().await,
                Err(e) => Err(e.into()),
            }) else {
                continue;
            };

            if let Some(refresh) = body["refresh_token"].as_str() {
                let _guard = self.refreshing.lock().await;
                // A logout or a newer device login while this request ran drops its answer.
                if !current() {
                    return;
                }
                return set(
                    match async {
                        self.forget().await?;
                        self.save(refresh).await
                    }
                    .await
                    {
                        Ok(()) => DeviceState::Done,
                        Err(e) => {
                            tracing::error!("saving the Microsoft token failed: {e}");
                            DeviceState::Failed
                        }
                    },
                );
            }
            match body["error"].as_str() {
                Some("slow_down") => interval += 5,
                Some("authorization_pending") => {}
                error => {
                    tracing::warn!("device login failed: {error:?}");
                    return set(DeviceState::Failed);
                }
            }
        }
        set(DeviceState::Expired);
    }

    /// An access token for `scope`, cached until two minutes before it expires.
    pub(super) async fn token(&self, scope: &'static str) -> Result<String> {
        let cached = || {
            let access = self.access.lock().expect("lock");
            access
                .get(scope)
                .filter(|(_, exp)| *exp > SystemTime::now() + Duration::from_secs(120))
                .map(|(t, _)| t.clone())
        };
        if let Some(token) = cached() {
            return Ok(token);
        }

        let _guard = self.refreshing.lock().await;
        if let Some(token) = cached() {
            return Ok(token);
        }
        let refresh = self.refresh.lock().expect("lock").clone().ok_or(Error::ms_not_connected())?;
        let form =
            [("client_id", CLIENT_ID), ("grant_type", "refresh_token"), ("refresh_token", &refresh), ("scope", scope)];
        let body: Value =
            self.http.post(join(&self.up.ms_login, &["token"], None)).form(&form).send().await?.json_capped().await?;

        // A logout or a new sign-in while the exchange ran wins over its answer.
        if self.refresh.lock().expect("lock").as_deref() != Some(refresh.as_str()) {
            return Err(Error::ms_not_connected());
        }
        let Some(access) = body["access_token"].as_str() else {
            tracing::warn!("token refresh failed: {} {}", body["error"], body["error_codes"]);
            if matches!(body["error"].as_str(), Some("invalid_grant" | "interaction_required")) {
                self.drop_login().await?;
                return Err(Error::ms_not_connected());
            }
            let detail = body["error_description"].as_str().unwrap_or("token refresh failed");
            return Err(Error::upstream(Service::Microsoft, 502, detail));
        };

        if let Some(rotated) = body["refresh_token"].as_str().filter(|r| *r != refresh) {
            self.save(rotated).await?;
        }
        // Still under the lock: a logout after this clears the token again.
        let expires = SystemTime::now() + Duration::from_secs(seconds(&body["expires_in"]));
        self.access.lock().expect("lock").insert(scope, (access.to_owned(), expires));
        Ok(access.to_owned())
    }

    /// The skype token and the regional chat service base URL, cached until five minutes before expiry.
    pub(super) async fn skype(&self) -> Result<(String, Url)> {
        if let Some(s) = &*self.skype.lock().expect("lock")
            && s.expires > SystemTime::now() + Duration::from_secs(300)
        {
            return Ok((s.token.clone(), s.chat_service.clone()));
        }

        let bearer = self.token(SPACES).await?;
        let res = self.http.post(self.up.teams_authz.clone()).bearer_auth(bearer).send().await?;
        let a: Value = super::check(res).await?.json_capped().await?;
        let (Some(token), Some(service)) =
            (a["tokens"]["skypeToken"].as_str(), a["regionGtms"]["chatService"].as_str())
        else {
            return Err(Error::upstream(Service::Microsoft, 502, "authz answered without a skype token"));
        };
        let chat_service =
            Url::parse(service).map_err(|_| Error::upstream(Service::Microsoft, 502, "bad chat service URL"))?;
        let expires = SystemTime::now() + Duration::from_secs(seconds(&a["tokens"]["expiresIn"]));
        *self.skype.lock().expect("lock") =
            Some(Skype { token: token.to_owned(), chat_service: chat_service.clone(), expires });
        Ok((token.to_owned(), chat_service))
    }
}
