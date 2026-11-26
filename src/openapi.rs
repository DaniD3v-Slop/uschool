//! The API description at `/api/v1/openapi.json`, built from the handlers' own annotations (AI-written).

use utoipa::{
    OpenApi,
    openapi::{self, Ref},
};

use crate::error::ErrorBody;

#[derive(OpenApi)]
#[openapi(
    info(title = "uschool", description = "docs/API.md describes the behavior behind the shapes."),
    components(schemas(ErrorBody), responses(ErrorBody))
)]
pub struct Doc;

/// The finished description: every operation can also answer with an error body.
pub fn finish(mut api: openapi::OpenApi) -> openapi::OpenApi {
    for item in api.paths.paths.values_mut() {
        for op in
            [&mut item.get, &mut item.put, &mut item.post, &mut item.delete, &mut item.patch].into_iter().flatten()
        {
            op.responses.responses.insert("default".to_owned(), Ref::from_response_name("ErrorBody").into());
        }
    }
    api
}
