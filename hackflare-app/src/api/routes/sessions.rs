use axum::{
    Extension, Json, Router,
    extract::{Path, Query, State},
    middleware,
    routing::get,
};
use reqwest::StatusCode;
use serde::Deserialize;
use utoipa::IntoParams;
use uuid::Uuid;

use crate::{
    middlewares::auth_middleware,
    models::{CurrentUser, db::UserSession},
    services::user_sessions::UserSessionsService,
    state::AppState,
};

#[derive(Deserialize, IntoParams)]
pub(super) struct SessionQuery {
    /// Maximum number of sessions to return.
    limit: Option<i64>,
    /// Number of sessions to skip.
    offset: Option<i64>,
}

#[utoipa::path(
    get,
    path = "/api/v1/sessions",
    tag = "Sessions",
    security(
        ("bearer_auth" = []),
        ("cookie_auth" = []),
    ),
    params(SessionQuery),
    responses(
        (status = 200, description = "Sessions owned by the current user", body = Vec<UserSession>),
        (status = 401, description = "Missing or invalid credentials"),
        (status = 500, description = "Database error"),
    )
)]
pub(super) async fn sessions_handler(
    Extension(current_user): Extension<CurrentUser>,
    State(sessions): State<UserSessionsService>,
    Query(query): Query<SessionQuery>,
) -> Result<Json<Vec<UserSession>>, (StatusCode, &'static str)> {
    let result = sessions
        .get_all_for_user(
            &current_user.user.id,
            query.limit.unwrap_or(20),
            query.offset.unwrap_or(0),
        )
        .await
        .map_err(|error| {
            error!(%error, "failed to get user sessions");
            (StatusCode::INTERNAL_SERVER_ERROR, "db_error")
        })?;
    Ok(Json(result))
}

#[utoipa::path(
    get,
    path = "/api/v1/sessions/{id}",
    tag = "Sessions",
    security(
        ("bearer_auth" = []),
        ("cookie_auth" = []),
    ),
    params(
        ("id" = Uuid, Path, description = "Session id"),
    ),
    responses(
        (status = 200, description = "Session details", body = UserSession),
        (status = 401, description = "Missing or invalid credentials"),
        (status = 403, description = "Session belongs to another user"),
        (status = 404, description = "Session not found"),
        (status = 500, description = "Database error"),
    )
)]
pub(super) async fn session_by_id_handler(
    Extension(current_user): Extension<CurrentUser>,
    State(sessions): State<UserSessionsService>,
    Path(id): Path<Uuid>,
) -> Result<Json<UserSession>, (StatusCode, &'static str)> {
    let result = sessions.get_by_id(&id).await.map_err(|error| {
        error!(%error, "failed to get user sessions");
        (StatusCode::INTERNAL_SERVER_ERROR, "db_error")
    })?;

    let Some(session) = result else {
        return Err((StatusCode::NOT_FOUND, "session_not_found"));
    };

    if session.user_id != current_user.user.id {
        return Err((StatusCode::FORBIDDEN, "forbidden"));
    }

    Ok(Json(session))
}

pub(super) fn routes(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/", get(sessions_handler))
        .route("/{id}", get(session_by_id_handler))
        .layer(middleware::from_fn_with_state(state, auth_middleware))
}
