//! OpenAPI document generated from the implemented handlers and DTOs.

use axum::Json;
use utoipa::openapi::security::{Http, HttpAuthScheme, SecurityScheme};
use utoipa::{Modify, OpenApi};

use crate::errors::ErrorBody;
use crate::routes::{audit, branches, health, me, users};

struct BearerAuth;

impl Modify for BearerAuth {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        let components = openapi.components.get_or_insert_with(Default::default);
        let mut scheme = Http::new(HttpAuthScheme::Bearer);
        scheme.bearer_format = Some("JWT".into());
        scheme.description = Some(
            "Keycloak access token (realm `medina`, audience `medina-api`), obtained by the \
             client through the authorization-code flow with PKCE."
                .into(),
        );
        components.add_security_scheme("bearer", SecurityScheme::Http(scheme));
    }
}

#[derive(OpenApi)]
#[openapi(
    info(title = "Medina Remedies API", description = "Medina operational backend."),
    paths(
        health::live, health::ready,
        me::me, me::my_branches, me::select_working_branch, me::sign_out,
        branches::list, branches::create, branches::get, branches::update,
        branches::list_locations, branches::create_location,
        users::roles, users::list, users::invite, users::get, users::set_access,
        users::suspend, users::reactivate, users::revoke_sessions,
        audit::list,
    ),
    components(schemas(ErrorBody)),
    modifiers(&BearerAuth),
    tags(
        (name = "health", description = "Liveness and readiness"),
        (name = "me", description = "The signed-in user's workspace"),
        (name = "organization", description = "Branches and stock locations"),
        (name = "users", description = "Roles, user invitations, access and sessions"),
        (name = "audit", description = "Audit evidence"),
    )
)]
pub struct ApiDoc;

pub fn document() -> utoipa::openapi::OpenApi {
    ApiDoc::openapi()
}

pub async fn serve() -> Json<utoipa::openapi::OpenApi> {
    Json(document())
}
