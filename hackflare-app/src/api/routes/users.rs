use axum::{
    Extension, Json, Router, extract::State, middleware, response::IntoResponse, routing::get,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use utoipa::ToSchema;

use crate::{api::middlewares::admin::is_admin_user, middlewares::auth_middleware, models::CurrentUser, state::AppState};

#[derive(Serialize, ToSchema)]
pub(super) struct UserProfileResponse {
    /// Stable user id prefixed with `hf!`.
    id: String,
    first_name: String,
    last_name: String,
    email: String,
    /// Hack Club YSWS eligibility flag.
    eligible: bool,
    /// Whether the account has an email and password login.
    has_password: bool,
    /// True when the user has the admin flag or is listed in `ADMIN_EMAILS`.
    is_admin: bool,
    created_at: DateTime<Utc>,
}

#[utoipa::path(
    get,
    path = "/api/v1/users/me",
    tag = "Users",
    security(
        ("bearer_auth" = []),
        ("cookie_auth" = []),
    ),
    responses(
        (status = 200, description = "Current user profile", body = UserProfileResponse),
        (status = 401, description = "Missing or invalid credentials"),
    )
)]
pub(super) async fn me_handler(
    State(state): State<AppState>,
    Extension(current_user): Extension<CurrentUser>,
) -> impl IntoResponse {
    let user = current_user.user;
    let is_admin = is_admin_user(&user, &state.config);
    Json(UserProfileResponse {
        id: user.id,
        first_name: user.first_name,
        last_name: user.last_name,
        email: user.email,
        eligible: user.ysws_eligible,
        has_password: user.password_hash.is_some(),
        is_admin,
        created_at: user.created_at,
    })
}

pub(super) fn routes(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/me", get(me_handler))
        .layer(middleware::from_fn_with_state(state, auth_middleware))
}
