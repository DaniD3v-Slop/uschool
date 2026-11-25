//! Lists merged over several services (AI-written): what one of them answered still shows when another fails.

use serde::Serialize;
use utoipa::ToSchema;

use crate::error::{Code, ErrorBody, Result};

#[derive(Serialize, ToSchema)]
pub struct Page<T> {
    pub items: Vec<T>,
    /// The errors of the services that failed, in the shape of an error response.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub failed: Vec<ErrorBody>,
}

impl<T> Page<T> {
    /// Services the user hasn't connected are left out.
    pub fn merge(results: impl IntoIterator<Item = Result<Vec<T>>>) -> Self {
        let mut page = Self { items: vec![], failed: vec![] };
        for result in results {
            match result {
                Ok(items) => page.items.extend(items),
                Err(e) if e.is(Code::NotConnected) => {}
                Err(e) => page.failed.push(e.reply().1),
            }
        }
        page
    }
}
