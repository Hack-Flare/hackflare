use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{Query, State},
    http::{HeaderValue, header},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use axum_extra::extract::CookieJar;
use chrono::{Duration, Utc};
use jsonwebtoken::{Header, Validation};
use rand::{RngExt, distr::Alphanumeric};
use reqwest::{StatusCode, Url};
use serde::Deserialize;
use serde_json::json;
use sqlx::PgPool;
use utoipa::{IntoParams, ToSchema};
use tower_sessions::{
    Expiry, MemoryStore, Session, SessionManagerLayer,
    cookie::{self, Cookie, SameSite},
};
use uuid::Uuid;

use crate::{
    api::models::{HcaUser, JwtClaims, db::User},
    api::services::{user_sessions::UserSessionsService, users::UsersService},
    client_ip::ClientIp,
    config::{Config, HcaConfig},
    flipper::{DISABLE_DEV_LOGIN, DISABLE_HCA, DISABLE_SIGNUPS},
    state::AppState,
};

fn login_redirect(hca: &HcaConfig, csrf_token: &str) -> String {
    let scopes = "email name profile verification_status";

    let path = "https://auth.hackclub.com/oauth/authorize";
    let params = [
        ("client_id", hca.client_id.as_str()),
        ("redirect_uri", hca.redirect_uri.as_str()),
        ("response_type", "code"),
        ("scope", scopes),
        ("state", csrf_token),
    ];

    let url = Url::parse_with_params(path, params)
        .expect("failed to build HCA authorize URL from hardcoded base");

    url.to_string()
}

#[derive(Debug, Deserialize, IntoParams)]
pub(crate) struct LoginParams {
    #[serde(rename = "target")]
    target_url: Option<String>,
}

#[derive(Debug, Deserialize, IntoParams)]
pub(crate) struct AuthCallbackParams {
    code: String,
    #[serde(rename = "state")]
    csrf_token: String,
}

#[derive(Deserialize)]
enum TokenType {
    Bearer,
}

mod duration_seconds {
    use chrono::Duration;
    use serde::{Deserialize, Deserializer};

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Duration, D::Error>
    where
        D: Deserializer<'de>,
    {
        Ok(Duration::seconds(i64::deserialize(deserializer)?))
    }
}

#[allow(unused)]
#[derive(Deserialize)]
struct HcaTokenResponse {
    access_token: String,
    token_type: TokenType,
    #[serde(deserialize_with = "duration_seconds::deserialize")]
    expires_in: Duration,
    refresh_token: String,
    scope: String,
}

#[derive(Debug, Deserialize)]
struct HcaUserdataResponse {
    identity: HcaUser,
    scopes: Vec<String>,
}

/// Generate a random alphanumeric string that is `len` characters long.
fn random_string(len: usize) -> String {
    rand::rng()
        .sample_iter(&Alphanumeric)
        .take(len)
        .map(char::from)
        .collect()
}

const SESSION_CSRF_TOKEN_KEY: &str = "auth::csrf_token";
const SESSION_TARGET_URL_KEY: &str = "auth::target_url";

pub fn make_cookie(
    name: String,
    value: String,
    path: String,
    max_age_seconds: i64,
    is_secure: bool,
) -> cookie::Cookie<'static> {
    Cookie::build((name, value))
        .path(path)
        .http_only(true)
        .same_site(SameSite::Lax)
        .secure(is_secure)
        .max_age(cookie::time::Duration::seconds(max_age_seconds))
        .build()
}

fn make_tokens(
    jwt_encoding_key: &jsonwebtoken::EncodingKey,
    access_minutes: i64,
    refresh_days: i64,
    jit: Uuid,
    user_id: &str,
    now: chrono::DateTime<Utc>,
) -> Result<(String, String), (StatusCode, &'static str)> {
    let access_exp = now + chrono::Duration::minutes(access_minutes);
    let refresh_exp = now + chrono::Duration::days(refresh_days);

    let access_claims = JwtClaims {
        sub: user_id.to_string(),
        iat: now,
        jit,
        exp: access_exp,
        typ: None,
    };

    let refresh_claims = JwtClaims {
        sub: user_id.to_string(),
        iat: now,
        jit,
        exp: refresh_exp,
        typ: Some("refresh".to_string()),
    };

    let access_token = jsonwebtoken::encode(&Header::default(), &access_claims, jwt_encoding_key)
        .map_err(|error| {
        error!(%error, "failed to encode access jwt");
        (StatusCode::INTERNAL_SERVER_ERROR, "jwt_encode_error")
    })?;

    let refresh_token = jsonwebtoken::encode(&Header::default(), &refresh_claims, jwt_encoding_key)
        .map_err(|error| {
            error!(%error, "failed to encode refresh jwt");
            (StatusCode::INTERNAL_SERVER_ERROR, "jwt_encode_error")
        })?;

    Ok((access_token, refresh_token))
}

fn set_cookie_header(response: &mut Response, cookie: &Cookie<'static>) {
    response.headers_mut().append(
        header::SET_COOKIE,
        HeaderValue::from_str(&cookie.to_string()).expect("cookie is valid header value"),
    );
}

fn make_auth_cookies(
    access_minutes: i64,
    refresh_days: i64,
    access_token: String,
    refresh_token: String,
    is_secure: bool,
) -> (Cookie<'static>, Cookie<'static>) {
    let access = make_cookie(
        "jwt".into(),
        access_token,
        "/".into(),
        access_minutes * 60,
        is_secure,
    );
    let refresh = make_cookie(
        "refresh_jwt".into(),
        refresh_token,
        "/api/v1/auth".into(),
        refresh_days * 86400,
        is_secure,
    );
    (access, refresh)
}

/// Resolve token TTLs from the application environment configuration.
fn effective_ttls(state: &AppState) -> (i64, i64) {
    (state.config.access_token_minutes, state.config.refresh_token_days)
}

#[utoipa::path(
    get,
    path = "/api/v1/auth/login",
    tag = "Authentication",
    params(LoginParams),
    responses(
        (status = 302, description = "Redirect to Hack Club authentication"),
        (status = 503, description = "Hack Club authentication is disabled"),
    )
)]
pub(crate) async fn login_handler(
    State(state): State<AppState>,
    session: Session,
    Query(LoginParams { target_url }): Query<LoginParams>,
) -> Result<Redirect, (StatusCode, &'static str)> {
    if state
        .flags
        .is_enabled(DISABLE_HCA)
        .await
        .unwrap_or(false)
    {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "hca_disabled"));
    }

    let csrf_token = random_string(32);

    session
        .insert(SESSION_CSRF_TOKEN_KEY, &csrf_token)
        .await
        .expect("failed to set csrf token in session");
    if let Some(target_url) = target_url.as_ref() {
        session
            .insert(SESSION_TARGET_URL_KEY, &target_url)
            .await
            .expect("failed to set target url in session");
    } else {
        session
            .remove::<String>(SESSION_TARGET_URL_KEY)
            .await
            .expect("failed to set target url in session");
    }
    trace!(target_url, "persisted login state");
    let hca = &state.config.hca;
    let redirect = login_redirect(hca, &csrf_token);

    Ok(Redirect::to(&redirect))
}

#[utoipa::path(
    get,
    path = "/api/v1/auth/callback",
    tag = "Authentication",
    params(AuthCallbackParams),
    responses(
        (status = 302, description = "Login completed and redirected"),
        (status = 400, description = "Invalid or missing OAuth state"),
        (status = 403, description = "Signups are disabled for new accounts"),
        (status = 503, description = "Hack Club authentication is disabled"),
        (status = 500, description = "Authentication or database error"),
    )
)]
pub(crate) async fn callback_handler(
    State(state): State<AppState>,
    State(config): State<Arc<Config>>,
    State(http_client): State<reqwest::Client>,
    State(db): State<PgPool>,
    session: Session,
    Query(query): Query<AuthCallbackParams>,
    ClientIp(ip_addr): ClientIp,
) -> Result<Response, (StatusCode, &'static str)> {
    if state
        .flags
        .is_enabled(DISABLE_HCA)
        .await
        .unwrap_or(false)
    {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "hca_disabled"));
    }

    info!("callback_handler called with code={:?}", query.code);

    let session_csrf_token: String = session
        .remove(SESSION_CSRF_TOKEN_KEY)
        .await
        .expect("failed to get csrf token from session")
        .ok_or((StatusCode::BAD_REQUEST, "missing_auth_state"))?;

    let session_target_url: Option<String> = session
        .remove(SESSION_TARGET_URL_KEY)
        .await
        .expect("failed to get target url from session");

    if query.csrf_token != session_csrf_token {
        warn!(query.csrf_token, session_csrf_token, "csrf token mismatch");
        return Err((StatusCode::BAD_REQUEST, "csrf_token_mismatch"));
    }

    trace!(
        query.code,
        query.csrf_token,
        ?session_target_url,
        "got auth callback"
    );

    let hca = &state.config.hca;

    let payload = json!({
        "client_id": &hca.client_id,
        "client_secret": &hca.client_secret,
        "redirect_uri": hca.redirect_uri.to_string(),
        "code": query.code,
        "grant_type": "authorization_code",
    });

    let token_request_sent_at = Utc::now();
    let response = http_client
        .post("https://auth.hackclub.com/oauth/token")
        .json(&payload)
        .send()
        .await
        .map_err(|e| {
            error!(%e, "hca token exchange request failed");
            (StatusCode::INTERNAL_SERVER_ERROR, "exchange_failed")
        })?;

    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        error!(?status, %body, "HCA token exchange rejected");
        return Err((StatusCode::BAD_REQUEST, "hca_rejected_exchange"));
    }

    let token_response = response.json::<HcaTokenResponse>().await.map_err(|error| {
        error!(%error, "failed to parse HCA success JSON");
        (StatusCode::INTERNAL_SERVER_ERROR, "token_parse_failed")
    })?;

    let user_response = http_client
        .get("https://auth.hackclub.com/api/v1/me")
        .bearer_auth(&token_response.access_token)
        .send()
        .await
        .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "identity_request_failed"))?;

    if !user_response.status().is_success() {
        let status = user_response.status();
        let error_info = user_response.text().await.unwrap_or_default();
        error!(%status, %error_info, "HCA identity API error");
        return Err((StatusCode::UNAUTHORIZED, "hca_identity_denied"));
    }

    let hca_response = user_response
        .json::<HcaUserdataResponse>()
        .await
        .map_err(|e| {
            error!(%e, "Failed to parse HCA User JSON");
            (StatusCode::INTERNAL_SERVER_ERROR, "invalid_user_data")
        })?;

    let user_info = hca_response.identity;

    debug!(user_info.first_name, user_info.last_name, ?hca_response.scopes, "login successful");

    let signups_disabled = state
        .flags
        .is_enabled(DISABLE_SIGNUPS)
        .await
        .unwrap_or(false);
    if signups_disabled {
        let existing = state
            .users
            .exists_by_email(&user_info.primary_email)
            .await
            .map_err(|error| {
                error!(%error, "failed to check existing user");
                (StatusCode::INTERNAL_SERVER_ERROR, "db_error")
            })?;
        if !existing {
            return Err((StatusCode::FORBIDDEN, "signups_disabled"));
        }
    }

    // NB: we capture the time *before* sending the request - this slightly underestimates
    // the token lifetime, but that's the safer tradeoff: treating a valid token as expired
    // is harmless, while treating an expired token as valid is a security issue.
    let token_expires_at = token_request_sent_at + token_response.expires_in;

    let mut tx = db.begin().await.map_err(|error| {
        error!(%error, "failed to start transaction");
        (StatusCode::INTERNAL_SERVER_ERROR, "db_error")
    })?;

    let user_id = UsersService::upsert_with(
        &mut tx,
        &user_info,
        &token_response.access_token,
        &token_response.refresh_token,
        token_expires_at,
    )
    .await
    .map_err(|error| {
        error!(%error, "failed to upsert user");
        (StatusCode::INTERNAL_SERVER_ERROR, "db_error")
    })?;

    let now = Utc::now();
    let (access_minutes, refresh_days) = effective_ttls(&state);
    let refresh_exp = now + chrono::Duration::days(refresh_days);

    let jit = UserSessionsService::create_with(&mut *tx, &user_id, ip_addr, refresh_exp)
        .await
        .map_err(|error| {
            error!(%error, "failed to create session");
            (StatusCode::INTERNAL_SERVER_ERROR, "db_error")
        })?;

    tx.commit().await.map_err(|error| {
        error!(%error, "failed to commit transaction");
        (StatusCode::INTERNAL_SERVER_ERROR, "db_error")
    })?;

    let (access_token, refresh_token) = make_tokens(
        &config.jwt_encoding_key,
        access_minutes,
        refresh_days,
        jit,
        &user_id,
        now,
    )?;

    let is_secure = hca.is_secure();
    let (access_cookie, refresh_cookie) = make_auth_cookies(
        access_minutes,
        refresh_days,
        access_token,
        refresh_token,
        is_secure,
    );

    let target_url = session_target_url
        .as_deref()
        .filter(|u| {
            if u.starts_with('/') && !u.contains("://") && !u.contains("\\") {
                return true;
            }
            // Accept absolute URLs on the same host (for dev: different port)
            if let Ok(url) = Url::parse(u) {
                return url.host_str() == hca.redirect_uri.host_str() && !u.contains("\\");
            }
            false
        })
        .unwrap_or("/");

    let mut response = (StatusCode::FOUND, ()).into_response();
    set_cookie_header(&mut response, &access_cookie);
    set_cookie_header(&mut response, &refresh_cookie);
    response.headers_mut().append(
        header::LOCATION,
        HeaderValue::from_str(target_url).expect("target url is valid header value"),
    );

    info!(
        "response set-cookie headers: {:?}",
        response
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .collect::<Vec<_>>(),
    );

    Ok(response)
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/logout",
    tag = "Authentication",
    responses(
        (status = 204, description = "Session ended and auth cookies cleared"),
    )
)]
pub(crate) async fn logout_handler(
    State(state): State<AppState>,
    State(sessions): State<UserSessionsService>,
    jar: CookieJar,
) -> Response {
    let is_secure = state.config.hca.is_secure();

    if let Some(jwt) = jar.get("jwt")
        && let Ok(data) = jsonwebtoken::decode::<JwtClaims>(
            jwt.value(),
            &state.config.jwt_decoding_key,
            &Validation::default(),
        )
    {
        let jit = data.claims.jit;
        if let Err(e) = sessions.revoke(&jit).await {
            error!(%e, "failed to revoke session");
        }
    }

    let clear_access = make_cookie("jwt".into(), "".into(), "/".into(), 0, is_secure);
    let clear_refresh = make_cookie(
        "refresh_jwt".into(),
        "".into(),
        "/api/v1/auth".into(),
        0,
        is_secure,
    );

    let mut response = (StatusCode::NO_CONTENT, ()).into_response();
    set_cookie_header(&mut response, &clear_access);
    set_cookie_header(&mut response, &clear_refresh);
    response
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/refresh",
    tag = "Authentication",
    security(("refresh_cookie" = [])),
    responses(
        (status = 200, description = "Session refreshed"),
        (status = 401, description = "Missing or invalid refresh token"),
        (status = 500, description = "Database error"),
    )
)]
pub(crate) async fn refresh_handler(
    jar: CookieJar,
    State(state): State<AppState>,
    State(config): State<Arc<Config>>,
    State(sessions): State<UserSessionsService>,
) -> Result<Response, (StatusCode, &'static str)> {
    let refresh_jwt = jar
        .get("refresh_jwt")
        .map(|c| c.value().to_owned())
        .ok_or((StatusCode::UNAUTHORIZED, "missing_refresh_token"))?;

    let claims = jsonwebtoken::decode::<JwtClaims>(
        &refresh_jwt,
        &config.jwt_decoding_key,
        &Validation::default(),
    )
    .map_err(|error| {
        debug!(%error, "refresh jwt validation failed");
        (StatusCode::UNAUTHORIZED, "invalid_refresh_token")
    })?
    .claims;

    if claims.typ.as_deref() != Some("refresh") {
        warn!("access token used as refresh token");
        return Err((StatusCode::UNAUTHORIZED, "invalid_token_type"));
    }

    let session = sessions.get_by_id(&claims.jit).await.map_err(|error| {
        error!(%error, "failed to get session during refresh");
        (StatusCode::INTERNAL_SERVER_ERROR, "db_error")
    })?;

    let Some(_session) = session else {
        warn!("session revoked or expired during refresh");
        return Err((StatusCode::UNAUTHORIZED, "session_invalid"));
    };

    let now = Utc::now();
    let (access_minutes, refresh_days) = effective_ttls(&state);
    let (access_token, refresh_token) = make_tokens(
        &config.jwt_encoding_key,
        access_minutes,
        refresh_days,
        claims.jit,
        &claims.sub,
        now,
    )?;

    let is_secure = state.config.hca.is_secure();
    let (access_cookie, refresh_cookie) = make_auth_cookies(
        access_minutes,
        refresh_days,
        access_token,
        refresh_token,
        is_secure,
    );

    let mut response = (StatusCode::OK, ()).into_response();
    set_cookie_header(&mut response, &access_cookie);
    set_cookie_header(&mut response, &refresh_cookie);
    Ok(response)
}

#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct RegisterRequest {
    pub(crate) email: String,
    pub(crate) password: String,
    pub(crate) first_name: String,
    pub(crate) last_name: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct LoginRequest {
    pub(crate) email: String,
    pub(crate) password: String,
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/register",
    tag = "Authentication",
    request_body = RegisterRequest,
    responses(
        (status = 201, description = "Account created"),
        (status = 400, description = "Invalid registration details"),
        (status = 403, description = "Signups are disabled"),
        (status = 409, description = "Account already exists"),
        (status = 500, description = "Database error"),
    )
)]
pub(crate) async fn register_handler(
    State(state): State<AppState>,
    ClientIp(ip_addr): ClientIp,
    Json(req): Json<RegisterRequest>,
) -> Result<Response, (StatusCode, &'static str)> {
    if state
        .flags
        .is_enabled(DISABLE_SIGNUPS)
        .await
        .unwrap_or(false)
    {
        return Err((StatusCode::FORBIDDEN, "signups_disabled"));
    }
    if req.email.is_empty() || !req.email.contains('@') {
        return Err((StatusCode::BAD_REQUEST, "invalid_email"));
    }
    if req.password.len() < 8 {
        return Err((StatusCode::BAD_REQUEST, "password_too_short"));
    }
    if req.first_name.is_empty() || req.last_name.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "name_required"));
    }

    let existing = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM users WHERE email = $1")
        .bind(&req.email)
        .fetch_one(&state.db)
        .await
        .map_err(|error| {
            error!(%error, "failed to check existing user");
            (StatusCode::INTERNAL_SERVER_ERROR, "db_error")
        })?;

    if existing > 0 {
        return Err((StatusCode::CONFLICT, "email_already_registered"));
    }

    use argon2::{Argon2, PasswordHasher};
    let password_hash = Argon2::default()
        .hash_password(req.password.as_bytes())
        .map_err(|error| {
            error!(%error, "failed to hash password");
            (StatusCode::INTERNAL_SERVER_ERROR, "password_hash_error")
        })?
        .to_string();

    let user_id = format!("hf!{}", Uuid::new_v4());
    let now = Utc::now();

    let mut tx = state.db.begin().await.map_err(|error| {
        error!(%error, "failed to start transaction");
        (StatusCode::INTERNAL_SERVER_ERROR, "db_error")
    })?;

    sqlx::query(
        r#"
        INSERT INTO users (id, email, first_name, last_name, verification_status, ysws_eligible, password_hash, email_verified, hca_access_token, hca_refresh_token, hca_token_expires_at)
        VALUES ($1, $2, $3, $4, 'email', false, $5, false, '', '', NOW())
        "#,
    )
    .bind(&user_id)
    .bind(&req.email)
    .bind(&req.first_name)
    .bind(&req.last_name)
    .bind(&password_hash)
    .execute(&mut *tx)
    .await
    .map_err(|error| {
        error!(%error, "failed to insert user");
        (StatusCode::INTERNAL_SERVER_ERROR, "db_error")
    })?;

    let (access_minutes, refresh_days) = effective_ttls(&state);
    let refresh_exp = now + chrono::Duration::days(refresh_days);
    let jit = UserSessionsService::create_with(&mut *tx, &user_id, ip_addr, refresh_exp)
        .await
        .map_err(|error| {
            error!(%error, "failed to create session");
            (StatusCode::INTERNAL_SERVER_ERROR, "db_error")
        })?;

    tx.commit().await.map_err(|error| {
        error!(%error, "failed to commit transaction");
        (StatusCode::INTERNAL_SERVER_ERROR, "db_error")
    })?;

    let (access_token, refresh_token) = make_tokens(
        &state.config.jwt_encoding_key,
        access_minutes,
        refresh_days,
        jit,
        &user_id,
        now,
    )?;

    let is_secure = state.config.hca.is_secure();
    let (access_cookie, refresh_cookie) = make_auth_cookies(
        access_minutes,
        refresh_days,
        access_token,
        refresh_token,
        is_secure,
    );

    let mut response = (StatusCode::CREATED, ()).into_response();
    set_cookie_header(&mut response, &access_cookie);
    set_cookie_header(&mut response, &refresh_cookie);
    Ok(response)
}

pub(crate) async fn dev_login_handler(
    State(state): State<AppState>,
    ClientIp(ip_addr): ClientIp,
) -> Result<Response, (StatusCode, &'static str)> {
    if !state.dev_mode
        || state
            .flags
            .is_enabled(DISABLE_DEV_LOGIN)
            .await
            .unwrap_or(false)
    {
        return Err((StatusCode::NOT_FOUND, "dev_login_disabled"));
    }

    let now = Utc::now();
    let mut tx = state.db.begin().await.map_err(|error| {
        error!(%error, "failed to start dev login transaction");
        (StatusCode::INTERNAL_SERVER_ERROR, "db_error")
    })?;
    let new_user_id = format!("hf!{}", Uuid::new_v4());
    let user_id = sqlx::query_scalar::<_, String>(
        r#"
        INSERT INTO users (
            id, email, first_name, last_name, verification_status, ysws_eligible,
            email_verified, is_admin, hca_access_token, hca_refresh_token, hca_token_expires_at
        )
        VALUES ($1, 'dev-login@localhost', 'Dev', 'User', 'dev', false, true, true, '', '', NOW())
        ON CONFLICT (email) DO NOTHING
        RETURNING id
        "#,
    )
    .bind(new_user_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|error| {
        error!(%error, "failed to create dev login user");
        (StatusCode::INTERNAL_SERVER_ERROR, "db_error")
    })?;
    let user_id = match user_id {
        Some(user_id) => user_id,
        None => {
            let existing = sqlx::query_as::<_, (String, String)>(
                "SELECT id, verification_status FROM users WHERE email = 'dev-login@localhost'",
            )
            .fetch_one(&mut *tx)
            .await
            .map_err(|error| {
                error!(%error, "failed to find dev login user");
                (StatusCode::INTERNAL_SERVER_ERROR, "db_error")
            })?;
            if existing.1 != "dev" {
                return Err((StatusCode::CONFLICT, "dev_login_email_in_use"));
            }
            existing.0
        }
    };
    sqlx::query("UPDATE users SET is_admin = true WHERE id = $1")
        .bind(&user_id)
        .execute(&mut *tx)
        .await
        .map_err(|error| {
            error!(%error, "failed to grant admin access to dev login user");
            (StatusCode::INTERNAL_SERVER_ERROR, "db_error")
        })?;

    let (access_minutes, refresh_days) = effective_ttls(&state);
    let refresh_exp = now + chrono::Duration::days(refresh_days);
    let jit = UserSessionsService::create_with(&mut *tx, &user_id, ip_addr, refresh_exp)
        .await
        .map_err(|error| {
            error!(%error, "failed to create dev login session");
            (StatusCode::INTERNAL_SERVER_ERROR, "db_error")
        })?;
    tx.commit().await.map_err(|error| {
        error!(%error, "failed to commit dev login transaction");
        (StatusCode::INTERNAL_SERVER_ERROR, "db_error")
    })?;

    let (access_token, refresh_token) = make_tokens(
        &state.config.jwt_encoding_key,
        access_minutes,
        refresh_days,
        jit,
        &user_id,
        now,
    )?;
    let (access_cookie, refresh_cookie) = make_auth_cookies(
        access_minutes,
        refresh_days,
        access_token,
        refresh_token,
        state.config.hca.is_secure(),
    );
    let mut response = StatusCode::OK.into_response();
    set_cookie_header(&mut response, &access_cookie);
    set_cookie_header(&mut response, &refresh_cookie);
    Ok(response)
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/login",
    tag = "Authentication",
    request_body = LoginRequest,
    responses(
        (status = 200, description = "Login successful"),
        (status = 400, description = "Invalid login request"),
        (status = 401, description = "Invalid credentials"),
        (status = 500, description = "Authentication error"),
    )
)]
pub(crate) async fn email_login_handler(
    State(state): State<AppState>,
    ClientIp(ip_addr): ClientIp,
    Json(req): Json<LoginRequest>,
) -> Result<Response, (StatusCode, &'static str)> {
    if req.email.is_empty() || req.password.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "email_and_password_required"));
    }

    let user = sqlx::query_as::<_, User>("SELECT * FROM users WHERE email = $1 LIMIT 1")
        .bind(&req.email)
        .fetch_optional(&state.db)
        .await
        .map_err(|error| {
            error!(%error, "failed to look up user");
            (StatusCode::INTERNAL_SERVER_ERROR, "db_error")
        })?
        .ok_or((StatusCode::UNAUTHORIZED, "invalid_email_or_password"))?;

    let Some(ref stored_hash) = user.password_hash else {
        return Err((StatusCode::UNAUTHORIZED, "invalid_email_or_password"));
    };

    use argon2::{Argon2, PasswordHash, PasswordVerifier};
    let parsed_hash = PasswordHash::new(stored_hash).map_err(|error| {
        error!(%error, "failed to parse stored password hash");
        (StatusCode::INTERNAL_SERVER_ERROR, "password_parse_error")
    })?;

    Argon2::default()
        .verify_password(req.password.as_bytes(), &parsed_hash)
        .map_err(|_| (StatusCode::UNAUTHORIZED, "invalid_email_or_password"))?;

    let now = Utc::now();
    let (access_minutes, refresh_days) = effective_ttls(&state);
    let refresh_exp = now + chrono::Duration::days(refresh_days);

    let jit = UserSessionsService::create_with(&state.db, &user.id, ip_addr, refresh_exp)
        .await
        .map_err(|error| {
            error!(%error, "failed to create session");
            (StatusCode::INTERNAL_SERVER_ERROR, "db_error")
        })?;

    let (access_token, refresh_token) = make_tokens(
        &state.config.jwt_encoding_key,
        access_minutes,
        refresh_days,
        jit,
        &user.id,
        now,
    )?;

    let is_secure = state.config.hca.is_secure();
    let (access_cookie, refresh_cookie) = make_auth_cookies(
        access_minutes,
        refresh_days,
        access_token,
        refresh_token,
        is_secure,
    );

    let mut response = (StatusCode::OK, ()).into_response();
    set_cookie_header(&mut response, &access_cookie);
    set_cookie_header(&mut response, &refresh_cookie);
    Ok(response)
}

#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct ForgotPasswordRequest {
    pub(crate) email: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct ResetPasswordRequest {
    pub(crate) token: String,
    pub(crate) password: String,
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/forgot-password",
    tag = "Authentication",
    request_body = ForgotPasswordRequest,
    responses(
        (status = 200, description = "Reset link sent when the email exists"),
        (status = 400, description = "Email is required"),
        (status = 500, description = "Database error"),
    )
)]
pub(crate) async fn forgot_password_handler(
    State(state): State<AppState>,
    Json(req): Json<ForgotPasswordRequest>,
) -> Result<Json<serde_json::Value>, (StatusCode, &'static str)> {
    if req.email.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "email_required"));
    }

    let user = sqlx::query_as::<_, User>("SELECT * FROM users WHERE email = $1 LIMIT 1")
        .bind(&req.email)
        .fetch_optional(&state.db)
        .await
        .map_err(|error| {
            error!(%error, "failed to look up user");
            (StatusCode::INTERNAL_SERVER_ERROR, "db_error")
        })?;

    // Always return 200 to avoid revealing whether the email exists
    let Some(user) = user else {
        return Ok(Json(
            serde_json::json!({"message": "if the email exists, a reset link has been sent"}),
        ));
    };

    // Revoke existing reset tokens for this user, then create a new one
    if let Err(e) = state.password_reset.revoke_all_for_user(&user.id).await {
        error!(%e, "failed to revoke existing tokens");
    }

    let token = match state.password_reset.create_token(&user.id).await {
        Ok(t) => t,
        Err(error) => {
            error!(%error, "failed to create reset token");
            return Err((StatusCode::INTERNAL_SERVER_ERROR, "db_error"));
        }
    };

    // Send email (best-effort)
    if let Some(ref email_svc) = *state.email.read().await {
        let domain = state.config.domain.clone();
        let reset_link = match domain {
            Some(base) => format!(
                "{}/reset-password?token={}",
                base.as_str().trim_end_matches('/'),
                token
            ),
            None => format!(
                "{}/api/v1/auth/reset-password?token={}",
                state.config.hca.redirect_uri
                    .as_str()
                    .trim_end_matches('/'),
                token
            ),
        };

        let subject = "Password Reset for Hackflare";
        let body = format!(
            "Someone requested a password reset for your Hackflare account.\n\n\
             If this was you, click the link below to reset your password:\n\n\
             {reset_link}\n\n\
             This link will expire in 1 hour.\n\n\
             If you didn't request this, you can safely ignore this email."
        );

        if let Err(e) = email_svc.send(&user.email, subject, &body).await {
            error!(%e, "failed to send password reset email");
        }
    } else {
        warn!("password reset requested but SMTP not configured, email not sent");
    }

    Ok(Json(
        serde_json::json!({"message": "if the email exists, a reset link has been sent"}),
    ))
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/reset-password",
    tag = "Authentication",
    request_body = ResetPasswordRequest,
    responses(
        (status = 200, description = "Password reset"),
        (status = 400, description = "Invalid or expired reset token or password"),
        (status = 500, description = "Database error"),
    )
)]
pub(crate) async fn reset_password_handler(
    State(state): State<AppState>,
    Json(req): Json<ResetPasswordRequest>,
) -> Result<Json<serde_json::Value>, (StatusCode, &'static str)> {
    if req.token.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "token_required"));
    }
    if req.password.len() < 8 {
        return Err((StatusCode::BAD_REQUEST, "password_too_short"));
    }

    let user_id = state
        .password_reset
        .consume_token(&req.token)
        .await
        .map_err(|error| {
            error!(%error, "failed to consume reset token");
            (StatusCode::INTERNAL_SERVER_ERROR, "db_error")
        })?
        .ok_or((StatusCode::BAD_REQUEST, "invalid_or_expired_token"))?;

    use argon2::{Argon2, PasswordHasher};
    let password_hash = Argon2::default()
        .hash_password(req.password.as_bytes())
        .map_err(|error| {
            error!(%error, "failed to hash password");
            (StatusCode::INTERNAL_SERVER_ERROR, "password_hash_error")
        })?
        .to_string();

    sqlx::query("UPDATE users SET password_hash = $1, updated_at = NOW() WHERE id = $2")
        .bind(&password_hash)
        .bind(&user_id)
        .execute(&state.db)
        .await
        .map_err(|error| {
            error!(%error, "failed to update password");
            (StatusCode::INTERNAL_SERVER_ERROR, "db_error")
        })?;

    // Revoke all sessions for this user after password reset
    if let Err(e) = state.user_sessions.revoke_all_for_user(&user_id).await {
        error!(%e, "failed to revoke sessions after password reset");
    }

    Ok(Json(
        serde_json::json!({"message": "password reset successfully"}),
    ))
}

pub(crate) fn routes(config: &Config) -> Router<AppState> {
    let is_secure = config.hca.is_secure();
    let session_store = MemoryStore::default();
    let session_layer = SessionManagerLayer::new(session_store)
        .with_expiry(Expiry::OnInactivity(cookie::time::Duration::minutes(
            config.session_inactivity_minutes,
        )))
        .with_secure(is_secure)
        .with_same_site(SameSite::Lax);

    debug!(is_secure, "setting up auth routes with configured cookie security");

    Router::new()
        .route("/login", get(login_handler).post(email_login_handler))
        .route("/register", post(register_handler))
        .route("/forgot-password", post(forgot_password_handler))
        .route("/reset-password", post(reset_password_handler))
        .route("/callback", get(callback_handler))
        .route("/refresh", post(refresh_handler))
        .route("/logout", post(logout_handler))
        .layer(session_layer)
}
