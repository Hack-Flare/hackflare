//! Handlers for the public (non-dashboard) server-rendered pages.
//!
//! POST handlers call the backend directly

use askama::Template;
use axum::{
    extract::{ConnectInfo, Form, Json, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{Html, IntoResponse, Redirect, Response},
};
use serde::Deserialize;
use std::net::SocketAddr;
use axum_extra::extract::{CookieJar, cookie::{Cookie, SameSite}};

use crate::{
    auth::{middleware, routes as auth_routes},
    client_ip::ClientIp,
    flipper::{DISABLE_DEV_LOGIN, DISABLE_HCA, DISABLE_HOME_PAGE, DISABLE_SIGNUPS},
    frontend::pages::{
        ErrorTemplate, ForgotPasswordTemplate, HomeTemplate, LoginTemplate, PublicHeader,
        RegisterTemplate, ResetPasswordTemplate,
    },
    state::AppState,
};

// --- Helpers ---

fn attach_cookies(response: &mut Response, source: &Response) {
    for value in source.headers().get_all(header::SET_COOKIE).iter() {
        response.headers_mut().append(header::SET_COOKIE, value.clone());
    }
}

/// Request origin derived from the standard proxy headers.
pub(crate) fn origin_for(headers: &HeaderMap) -> String {
    let scheme = headers
        .get("x-forwarded-proto")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(',').next())
        .map(str::trim)
        .filter(|proto| *proto == "https")
        .unwrap_or("http");
    // Only accept a valid authority so a crafted Host header cannot escape into canonical, sitemap, or structured-data URLs.
    let host = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<axum::http::uri::Authority>().ok())
        .map_or_else(|| "localhost:3000".to_string(), |authority| authority.to_string());
    format!("{scheme}://{host}")
}

fn encode_component(value: &str) -> String {
    percent_encoding::utf8_percent_encode(value, percent_encoding::NON_ALPHANUMERIC).to_string()
}

/// Hack Club auth entry point
pub fn hackclub_target_url(headers: &HeaderMap, return_to: &str) -> String {
    let target = format!(
        "{}/auth/hackclub?returnTo={}",
        origin_for(headers),
        encode_component(return_to)
    );
    format!(
        "/api/v1/auth/login?target={}",
        encode_component(&target)
    )
}

/// Sanitize a user-supplied `returnTo` so it can never be an open redirect.
pub fn safe_return_to(return_to: Option<String>) -> String {
    match return_to {
        Some(value)
            if value.starts_with('/')
                && !value.starts_with("//")
                && !value.contains('\\')
                && !value.contains(':') =>
        {
            value
        }
        _ => "/dash".to_string(),
    }
}

/// Bail out to `/login` when the incoming cookies don't describe a session.
pub async fn require_user(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<crate::frontend::models::AuthenticatedUser, Redirect> {
    let Some(user) = middleware::user_from_headers(state, headers).await else {
        return Err(Redirect::to("/login"));
    };
    let email = user.email.clone();
    let is_admin = crate::api::middlewares::admin::is_admin_user(&user, &state.config);
    Ok(crate::frontend::models::AuthenticatedUser {
        id: user.id,
        first_name: user.first_name,
        last_name: user.last_name,
        email,
        eligible: user.ysws_eligible,
        has_password: user.password_hash.is_some(),
        is_admin,
        created_at: user.created_at.to_rfc3339(),
    })
}

pub fn render_error(status: u16, message: &str, details: &str) -> Response {
    let template = ErrorTemplate {
        status,
        message: message.to_string(),
        details: details.to_string(),
    };
    match Template::render(&template) {
        Ok(html) => (
            StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            Html(html),
        )
            .into_response(),
        Err(e) => {
            tracing::error!(error = %e, "failed to render error template");
            (StatusCode::INTERNAL_SERVER_ERROR, "template error").into_response()
        }
    }
}

/// Whether new account creation is open.
async fn signups_enabled(state: &AppState) -> bool {
    !state
        .flags
        .is_enabled(DISABLE_SIGNUPS)
        .await
        .unwrap_or(false)
}

// --- Home page ---

pub async fn public_header(state: &AppState, headers: &HeaderMap) -> PublicHeader {
    let origin = origin_for(headers);
    let Some(user) = middleware::user_from_headers(state, headers).await else {
        return PublicHeader {
            is_signed_in: false,
            display_name: String::new(),
            email: String::new(),
            initials: String::new(),
            is_admin: false,
            origin,
        };
    };
    let display_name = format!("{} {}", user.first_name, user.last_name)
        .trim()
        .to_string();
    let display_name = if display_name.is_empty() {
        user.email.clone()
    } else {
        display_name
    };
    let initials = user
        .first_name
        .chars()
        .next()
        .map(|first| first.to_ascii_uppercase().to_string())
        .unwrap_or_else(|| {
            user.last_name
                .chars()
                .next()
                .map(|last| last.to_ascii_uppercase().to_string())
                .unwrap_or_else(|| {
                    user.email
                        .chars()
                        .next()
                        .map(|email| email.to_ascii_uppercase().to_string())
                        .unwrap_or_default()
                })
        });
    PublicHeader {
        is_signed_in: true,
        display_name,
        email: user.email.clone(),
        initials,
        is_admin: crate::api::middlewares::admin::is_admin_user(&user, &state.config),
        origin,
    }
}

/// `GET /`: renders the home page unless `disable_home_page` is enabled.
pub async fn home(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if state
        .flags
        .is_enabled(DISABLE_HOME_PAGE)
        .await
        .unwrap_or(false)
    {
        return Redirect::to("/dash").into_response();
    }
    HomeTemplate {
        header: public_header(&state, &headers).await,
    }
    .into_response()
}

#[derive(Debug, Deserialize)]
pub struct ThemeParams {
    theme: Option<String>,
}

pub async fn theme(headers: HeaderMap, Query(params): Query<ThemeParams>) -> Response {
    let value = if params.theme.as_deref() == Some("dark") {
        "dark"
    } else {
        "light"
    };
    let return_to = headers
        .get(header::REFERER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| reqwest::Url::parse(value).ok())
        .map(|url| {
            let mut path = url.path().to_string();
            if let Some(query) = url.query() {
                path.push('?');
                path.push_str(query);
            }
            path
        })
        .filter(|path| path.starts_with('/') && !path.starts_with("//"))
        .unwrap_or_else(|| "/".to_string());
    let cookie = Cookie::build(("theme", value))
        .path("/")
        .same_site(SameSite::Lax)
        .permanent()
        .build();
    let jar = CookieJar::new().add(cookie);
    (jar, Redirect::to(&return_to)).into_response()
}

pub async fn auth_redirect() -> Redirect {
    Redirect::to("/login")
}

// --- Login ---

#[derive(Debug, Deserialize)]
pub struct LoginForm {
    email: String,
    password: String,
}

pub async fn login_get(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if middleware::user_from_headers(&state, &headers).await.is_some() {
        return Redirect::to("/dash").into_response();
    }
    LoginTemplate::new(
        String::new(),
        hackclub_target_url(&headers, "/dash"),
        !state.flags.is_enabled(DISABLE_HCA).await.unwrap_or(false),
        dev_login_enabled(&state).await,
        signups_enabled(&state).await,
    )
    .into_response()
}

pub async fn login_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    ConnectInfo(address): ConnectInfo<SocketAddr>,
    Form(form): Form<LoginForm>,
) -> Response {
    let template = LoginTemplate::new(
        form.email.clone(),
        hackclub_target_url(&headers, "/dash"),
        !state.flags.is_enabled(DISABLE_HCA).await.unwrap_or(false),
        dev_login_enabled(&state).await,
        signups_enabled(&state).await,
    );
    match auth_routes::email_login_handler(
        State(state),
        ClientIp(address.ip()),
        Json(auth_routes::LoginRequest { email: form.email, password: form.password }),
    )
    .await
    {
        Ok(auth_response) if auth_response.status().is_success() => {
            let mut response = Redirect::to("/dash").into_response();
            attach_cookies(&mut response, &auth_response);
            response
        }
        Err((_, code)) => template.with_error(code).into_response(),
        Ok(_) => template
            .with_error("Something went wrong. Please try again.")
            .into_response(),
    }
}

// --- Register ---

#[derive(Debug, Deserialize)]
pub struct RegisterForm {
    first_name: String,
    last_name: String,
    email: String,
    password: String,
    #[serde(default)]
    agree_terms: Option<String>,
}

pub async fn register_get(State(state): State<AppState>) -> Response {
    if !signups_enabled(&state).await {
        return Redirect::to("/login").into_response();
    }
    RegisterTemplate {
        error: None,
        first_name: String::new(),
        last_name: String::new(),
        email: String::new(),
        dev_login_enabled: dev_login_enabled(&state).await,
    }
    .into_response()
}

pub async fn register_post(
    State(state): State<AppState>,
    ConnectInfo(address): ConnectInfo<SocketAddr>,
    Form(form): Form<RegisterForm>,
) -> Response {
    if !signups_enabled(&state).await {
        return Redirect::to("/login").into_response();
    }
    let dev_login_enabled = dev_login_enabled(&state).await;
    if form.agree_terms.is_none() {
        return RegisterTemplate {
            error: Some(
                "You must agree to the Terms of Service and Privacy Policy.".to_string(),
            ),
            first_name: form.first_name,
            last_name: form.last_name,
            email: form.email,
            dev_login_enabled,
        }
        .into_response();
    }
    match auth_routes::register_handler(
        State(state),
        ClientIp(address.ip()),
        Json(auth_routes::RegisterRequest {
            email: form.email.clone(),
            password: form.password,
            first_name: form.first_name.clone(),
            last_name: form.last_name.clone(),
        }),
    )
    .await
    {
        Ok(auth_response) if auth_response.status().is_success() => {
            let mut response = Redirect::to("/dash").into_response();
            attach_cookies(&mut response, &auth_response);
            response
        }
        Err((_, code)) => {
            RegisterTemplate {
                error: Some(code.to_string()),
                first_name: form.first_name,
                last_name: form.last_name,
                email: form.email,
                dev_login_enabled,
            }
            .into_response()
        }
        Ok(_) => RegisterTemplate {
            error: Some("Something went wrong. Please try again.".to_string()),
            first_name: form.first_name,
            last_name: form.last_name,
            email: form.email,
            dev_login_enabled,
        }
        .into_response(),
    }
}

pub async fn dev_login_post(
    State(state): State<AppState>,
    ConnectInfo(address): ConnectInfo<SocketAddr>,
) -> Response {
    match auth_routes::dev_login_handler(State(state), ClientIp(address.ip())).await {
        Ok(auth_response) if auth_response.status().is_success() => {
            let mut response = Redirect::to("/dash").into_response();
            attach_cookies(&mut response, &auth_response);
            response
        }
        Err((status, _)) => status.into_response(),
        Ok(response) => response,
    }
}

async fn dev_login_enabled(state: &AppState) -> bool {
    state.dev_mode && !state.flags.is_enabled(DISABLE_DEV_LOGIN).await.unwrap_or(false)
}

// --- Forgot password ---

#[derive(Debug, Deserialize)]
pub struct ForgotForm {
    email: String,
}

pub async fn forgot_get() -> ForgotPasswordTemplate {
    ForgotPasswordTemplate {
        error: None,
        message: None,
        email: String::new(),
    }
}

pub async fn forgot_post(State(state): State<AppState>, Form(form): Form<ForgotForm>) -> Response {
    match auth_routes::forgot_password_handler(
        State(state),
        Json(auth_routes::ForgotPasswordRequest { email: form.email.clone() }),
    )
    .await
    {
        Ok(_) => ForgotPasswordTemplate {
            error: None,
            message: Some(
                "If an account exists for that email, a reset link has been sent.".to_string(),
            ),
            email: String::new(),
        }
        .into_response(),
        Err((_, code)) => {
            ForgotPasswordTemplate {
                error: Some(code.to_string()),
                message: None,
                email: form.email,
            }
            .into_response()
        }
    }
}

// --- Reset password ---

#[derive(Debug, Deserialize)]
pub struct ResetForm {
    password: String,
    password_confirm: String,
}

#[derive(Debug, Deserialize)]
pub struct ResetQuery {
    token: String,
}

pub async fn reset_get(Query(query): Query<ResetQuery>) -> ResetPasswordTemplate {
    ResetPasswordTemplate {
        error: None,
        token: query.token,
    }
}

pub async fn reset_post(
    State(state): State<AppState>,
    Query(query): Query<ResetQuery>,
    Form(form): Form<ResetForm>,
) -> Response {
    let template = ResetPasswordTemplate {
        error: None,
        token: query.token.clone(),
    };

    if form.password != form.password_confirm {
        return ResetPasswordTemplate {
            error: Some("Passwords do not match.".to_string()),
            ..template
        }
        .into_response();
    }

    match auth_routes::reset_password_handler(
        State(state),
        Json(auth_routes::ResetPasswordRequest {
            token: query.token,
            password: form.password,
        }),
    )
    .await
    {
        Ok(_) => Redirect::to("/login").into_response(),
        Err((_, code)) => {
            ResetPasswordTemplate {
                error: Some(code.to_string()),
                ..template
            }
            .into_response()
        }
    }
}

// --- Hack Club auth ---

#[derive(Debug, Deserialize)]
pub struct HackClubParams {
    return_to: Option<String>,
}

pub async fn hackclub(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<HackClubParams>,
) -> Response {
    let return_to = safe_return_to(params.return_to);
    if middleware::user_from_headers(&state, &headers).await.is_some() {
        return Redirect::to(&return_to).into_response();
    }
    Redirect::to("/login").into_response()
}

// --- Logout ---

pub async fn logout(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let jar = CookieJar::from_headers(&headers);
    let auth_response = auth_routes::logout_handler(
        State(state.clone()),
        State(state.user_sessions.clone()),
        jar,
    )
    .await;
    let mut response = Redirect::to("/").into_response();
    attach_cookies(&mut response, &auth_response);
    response
}

// --- Health / errors ---

pub async fn health() -> impl IntoResponse {
    (StatusCode::OK, "ok")
}

pub async fn not_found() -> Response {
    render_error(
        404,
        "Page not found",
        "The page you are looking for doesn't exist or has moved.",
    )
}
