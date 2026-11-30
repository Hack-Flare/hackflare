use axum::{
    Json, Router,
    extract::{Extension, Path, State},
    http::StatusCode,
    routing::{get, put},
};
use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    models::{CurrentUser, db::UserNotification},
    services,
    state::AppState,
};

#[derive(Serialize, ToSchema)]
pub(crate) struct UnreadCountResponse {
    count: i64,
}

#[utoipa::path(
    get,
    path = "/api/v1/notifications/",
    tag = "Notifications",
    security(
        ("bearer_auth" = []),
        ("cookie_auth" = []),
    ),
    responses(
        (status = 200, description = "Recent notifications", body = Vec<UserNotification>),
        (status = 401, description = "Missing or invalid credentials"),
        (status = 500, description = "Database error"),
    )
)]
pub(crate) async fn list(
    State(db): State<sqlx::PgPool>,
    Extension(current_user): Extension<CurrentUser>,
) -> Result<Json<Vec<UserNotification>>, StatusCode> {
    services::notifications::list_notifications(&db, &current_user.user.id, 50)
        .await
        .map(Json)
        .map_err(|e| {
            tracing::error!("failed to list notifications: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })
}

#[utoipa::path(
    get,
    path = "/api/v1/notifications/unread-count",
    tag = "Notifications",
    security(
        ("bearer_auth" = []),
        ("cookie_auth" = []),
    ),
    responses(
        (status = 200, description = "Unread notification count", body = UnreadCountResponse),
        (status = 401, description = "Missing or invalid credentials"),
        (status = 500, description = "Database error"),
    )
)]
pub(crate) async fn get_unread_count(
    State(db): State<sqlx::PgPool>,
    Extension(current_user): Extension<CurrentUser>,
) -> Result<Json<UnreadCountResponse>, StatusCode> {
    services::notifications::unread_count(&db, &current_user.user.id)
        .await
        .map(|count| Json(UnreadCountResponse { count }))
        .map_err(|e| {
            tracing::error!("failed to get unread count: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })
}

#[utoipa::path(
    put,
    path = "/api/v1/notifications/{id}/read",
    tag = "Notifications",
    security(
        ("bearer_auth" = []),
        ("cookie_auth" = []),
    ),
    params(
        ("id" = Uuid, Path, description = "Notification id"),
    ),
    responses(
        (status = 200, description = "Notification marked as read"),
        (status = 401, description = "Missing or invalid credentials"),
        (status = 500, description = "Database error"),
    )
)]
pub(crate) async fn mark_one_read(
    State(db): State<sqlx::PgPool>,
    Extension(current_user): Extension<CurrentUser>,
    Path(id): Path<Uuid>,
) -> Result<Json<()>, StatusCode> {
    services::notifications::mark_read(&db, id, &current_user.user.id)
        .await
        .map(Json)
        .map_err(|e| {
            tracing::error!("failed to mark notification read: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })
}

#[utoipa::path(
    put,
    path = "/api/v1/notifications/read-all",
    tag = "Notifications",
    security(
        ("bearer_auth" = []),
        ("cookie_auth" = []),
    ),
    responses(
        (status = 200, description = "All notifications marked as read"),
        (status = 401, description = "Missing or invalid credentials"),
        (status = 500, description = "Database error"),
    )
)]
pub(crate) async fn mark_all_read(
    State(db): State<sqlx::PgPool>,
    Extension(current_user): Extension<CurrentUser>,
) -> Result<Json<()>, StatusCode> {
    services::notifications::mark_all_read(&db, &current_user.user.id)
        .await
        .map(Json)
        .map_err(|e| {
            tracing::error!("failed to mark all notifications read: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })
}

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/", get(list))
        .route("/unread-count", get(get_unread_count))
        .route("/{id}/read", put(mark_one_read))
        .route("/read-all", put(mark_all_read))
}
