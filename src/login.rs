//! What the logins at the school services share (AI-written).

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use crate::{
    db::UserId,
    error::{Error, Result, Service},
};

/// The pause after a service rejected a new login: schools lock accounts after a few.
const PAUSE: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct Cooldown(Mutex<Option<Instant>>);

impl Cooldown {
    /// Refuses a login while the pause after a rejected one runs.
    pub fn check(&self, service: Service) -> Result<()> {
        if self.0.lock().expect("lock").is_some_and(|until| Instant::now() < until) {
            return Err(Error::login_refused(
                service,
                format!("{} just rejected a login, try again in a minute", service.name()),
            ));
        }
        Ok(())
    }

    pub fn start(&self) {
        *self.0.lock().expect("lock") = Some(Instant::now() + PAUSE);
    }
}

/// A service's state of each user, made on first use.
pub struct PerUser<T>(Arc<Mutex<HashMap<UserId, Arc<T>>>>);

impl<T> Clone for PerUser<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> Default for PerUser<T> {
    fn default() -> Self {
        Self(Arc::default())
    }
}

impl<T: Default> PerUser<T> {
    pub fn get(&self, user: UserId) -> Arc<T> {
        self.0.lock().expect("lock").entry(user).or_default().clone()
    }
}
