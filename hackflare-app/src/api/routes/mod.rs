use axum::{Router, routing::get};
use tower_http::trace::TraceLayer;

use crate::{config::Config, state::AppState};

mod docs;
pub(crate) mod admin;
pub(crate) mod dns;
pub(crate) mod health;
pub(crate) mod logs;
pub(crate) mod notifications;
pub(crate) mod sessions;
pub(crate) mod settings;
pub(crate) mod traffic;
pub(crate) mod users;

pub fn openapi_spec() -> utoipa::openapi::OpenApi {
    docs::openapi_spec()
}

pub fn scalar_html() -> String {
    docs::scalar_html()
}

fn v1_routes(state: AppState, config: &Config) -> Router<AppState> {
    Router::new()
        .route("/health", get(health::health))
        .nest("/auth", crate::auth::routes::routes(config))
        .nest("/users", users::routes(state.clone()))
        .nest("/sessions", sessions::routes(state.clone()))
        .nest("/dns", dns::routes(state.clone()))
        .nest("/admin", admin::routes(state.clone()))
        .nest("/settings", settings::routes(state.clone()))
        .nest("/logs", logs::routes(state.clone()))
        .nest(
            "/notifications",
            notifications::routes().route_layer(axum::middleware::from_fn_with_state(
                state.clone(),
                crate::auth::middleware::auth_middleware,
            )),
        )
        .nest(
            "/traffic",
            traffic::user_routes().route_layer(axum::middleware::from_fn_with_state(
                state.clone(),
                crate::auth::middleware::auth_middleware,
            )),
        )
}

pub fn build_router(state: AppState) -> Router {
    let ip_source_extension = axum::Extension(state.config.client_ip_source);
    Router::new()
        .nest("/api/v1", v1_routes(state.clone(), &state.config))
        .merge(docs::routes(state.clone()))
        .layer(TraceLayer::new_for_http())
        .layer(ip_source_extension)
        .with_state(state)
}
