use axum::{
    extract::{Request, State},
    middleware::{self, Next},
    Json, Router,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use utoipa::{
    Modify, OpenApi,
    openapi::security::{ApiKey, ApiKeyValue, HttpAuthScheme, HttpBuilder, SecurityScheme},
};
use utoipa_scalar::{Scalar, Servable};

use crate::{flipper::DISABLE_DOCS, state::AppState};

const SCALAR_HTML: &str = r#"<!doctype html>
<html>
<head>
    <title>$title</title>
    <meta charset="utf-8"/>
    <meta name="viewport" content="width=device-width, initial-scale=1"/>
    <meta name="description" content="Interactive reference for the Hackflare HTTP API."/>
</head>
<body>
<script id="api-reference" type="application/json" data-configuration='{"agent":{"disabled":true}}'>
$spec
</script>
<script src="https://cdn.jsdelivr.net/npm/@scalar/api-reference"></script>
</body>
</html>"#;

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Hackflare API",
        version = "1.0.0",
        description = "HTTP API"
    ),
    servers(
        (url = "/", description = "Current host")
    ),
    tags(
        (name = "Health", description = "Service health"),
        (name = "Users", description = "Current user profile"),
        (name = "Sessions", description = "User sessions"),
        (name = "DNS", description = "DNS zones and records"),
        (name = "Admin", description = "Administrator operations"),
        (name = "Settings", description = "API keys and password"),
        (name = "Logs", description = "DNS query logs"),
        (name = "Notifications", description = "User notifications"),
        (name = "Traffic", description = "DNS traffic analytics"),
        (name = "Authentication", description = "OAuth, login, and password management")
    ),
    paths(
        super::health::health,
        super::users::me_handler,
        super::sessions::sessions_handler,
        super::sessions::session_by_id_handler,
        super::dns::list_zones,
        super::dns::create_zone,
        super::dns::delete_zone,
        super::dns::verify_zone,
        super::dns::list_records,
        super::dns::create_record,
        super::dns::update_record,
        super::dns::delete_record,
        super::admin::list_users,
        super::admin::get_stats,
        super::admin::grant_admin,
        super::settings::list_keys,
        super::settings::create_key,
        super::settings::revoke_key,
        super::settings::set_password,
        super::logs::list_query_logs,
        super::notifications::list,
        super::notifications::get_unread_count,
        super::notifications::mark_one_read,
        super::notifications::mark_all_read,
        super::traffic::user_summary,
        super::traffic::user_timeseries,
        super::traffic::user_by_zone,
        super::traffic::user_top_queries,
        super::traffic::admin_summary,
        super::traffic::admin_timeseries,
        super::traffic::admin_top_queries,
        crate::auth::routes::login_handler,
        crate::auth::routes::callback_handler,
        crate::auth::routes::logout_handler,
        crate::auth::routes::refresh_handler,
        crate::auth::routes::register_handler,
        crate::auth::routes::email_login_handler,
        crate::auth::routes::forgot_password_handler,
        crate::auth::routes::reset_password_handler
    ),
    modifiers(&SecurityAddon)
)]
pub(crate) struct ApiDoc;

pub(crate) fn openapi_spec() -> utoipa::openapi::OpenApi {
    ApiDoc::openapi()
}

pub(crate) fn scalar_html() -> String {
    scalar().to_html()
}

fn scalar() -> Scalar<utoipa::openapi::OpenApi> {
    Scalar::with_url("/api/v1/docs/", openapi_spec())
        .custom_html(SCALAR_HTML)
        .title("Hackflare API Reference")
}

struct SecurityAddon;

impl Modify for SecurityAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        if let Some(components) = openapi.components.as_mut() {
            components.add_security_scheme(
                "bearer_auth",
                SecurityScheme::Http(
                    HttpBuilder::new()
                        .scheme(HttpAuthScheme::Bearer)
                        .description(Some("Raw API key created from the dashboard settings."))
                        .build(),
                ),
            );
            components.add_security_scheme(
                "cookie_auth",
                SecurityScheme::ApiKey(ApiKey::Cookie(ApiKeyValue::with_description(
                    "jwt",
                    "Access token cookie set by the login endpoints.",
                ))),
            );
            components.add_security_scheme(
                "refresh_cookie",
                SecurityScheme::ApiKey(ApiKey::Cookie(ApiKeyValue::with_description(
                    "refresh_jwt",
                    "Refresh token cookie set by the login endpoints.",
                ))),
            );
        }
    }
}

async fn openapi_json() -> Json<utoipa::openapi::OpenApi> {
    Json(openapi_spec())
}

async fn openapi_yaml() -> impl IntoResponse {
    match openapi_spec().to_yaml() {
        Ok(spec) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/yaml; charset=utf-8")],
            spec,
        )
            .into_response(),
        Err(error) => {
            tracing::error!(%error, "failed to serialize OpenAPI YAML");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

pub(super) fn routes(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/api/v1/openapi.json", get(openapi_json))
        .route("/api/v1/openapi.yaml", get(openapi_yaml))
        .merge(Router::from(scalar()))
        .layer(middleware::from_fn_with_state(state, docs_enabled))
}

async fn docs_enabled(State(state): State<AppState>, request: Request, next: Next) -> Response {
    if state.flags.is_enabled(DISABLE_DOCS).await.unwrap_or(false) {
        return StatusCode::NOT_FOUND.into_response();
    }

    next.run(request).await
}
