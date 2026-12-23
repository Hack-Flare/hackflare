use askama::Template;
use axum::{
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};

fn template_response<T: Template>(template: &T) -> Response {
    match template.render() {
        Ok(html) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
            html,
        )
            .into_response(),
        Err(error) => {
            tracing::error!(%error, "failed to render template");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
                "INTERNAL SERVER ERROR",
            )
                .into_response()
        }
    }
}

macro_rules! impl_template_response {
    ($($ty:ty),* $(,)?) => {
        $(
            impl IntoResponse for $ty {
                fn into_response(self) -> Response {
                    template_response(&self)
                }
            }
        )*
    };
}

use crate::frontend::models::{
    AdminStats, AdminUser, AdminZone, ApiKey, AuthenticatedUser, CreatedApiKey, DnsRecord,
    DnsZone, FeatureFlagGroup, Notification, QueryLogEntry, QueryLogsSummary, TimeseriesPoint,
    TopQuery, TrafficSummary, UserSession, ZoneTraffic,
};

fn friendly_error(error: &str) -> String {
    match error {
        "invalid_email_or_password" => "Invalid email or password.",
        "signups_disabled" => "Signups are currently closed.",
        "email_already_registered" => "An account with this email already exists.",
        "password_too_short" => "Password must be at least 8 characters.",
        "invalid_email" => "Please enter a valid email address.",
        "email_and_password_required" => "Email and password are required.",
        "invalid_or_expired_token" => "This reset link is invalid or has expired.",
        "email_required" => "Please enter your email address.",
        "token_required" => "Reset token is required.",
        "current_password_incorrect" => "Your current password is incorrect.",
        other => other,
    }
    .to_string()
}

// --- Public pages ---

#[derive(Template)]
#[template(path = "home.html")]
pub struct HomeTemplate {
    pub header: PublicHeader,
}

#[derive(Template)]
#[template(path = "legal/privacy.html")]
pub struct PrivacyTemplate {
    pub header: PublicHeader,
}

#[derive(Template)]
#[template(path = "legal/terms.html")]
pub struct TermsTemplate {
    pub header: PublicHeader,
}

#[derive(Template)]
#[template(path = "legal/security.html")]
pub struct SecurityTemplate {
    pub header: PublicHeader,
}

#[derive(Debug, Clone)]
pub struct PublicHeader {
    pub is_signed_in: bool,
    pub display_name: String,
    pub email: String,
    pub initials: String,
    pub is_admin: bool,
}

#[derive(Template)]
#[template(path = "login.html")]
pub struct LoginTemplate {
    pub error: Option<String>,
    pub email: String,
    pub hackclub_target_url: String,
    pub hca_enabled: bool,
    pub dev_login_enabled: bool,
    pub signups_enabled: bool,
}

impl LoginTemplate {
    pub fn new(
        email: String,
        hackclub_target_url: String,
        hca_enabled: bool,
        dev_login_enabled: bool,
        signups_enabled: bool,
    ) -> Self {
        Self {
            error: None,
            email,
            hackclub_target_url,
            hca_enabled,
            dev_login_enabled,
            signups_enabled,
        }
    }

    /// Render with a user-facing error derived from a backend error code.
    pub fn with_error(mut self, error_code: impl AsRef<str>) -> Self {
        self.error = Some(friendly_error(error_code.as_ref()));
        self
    }
}

#[derive(Template)]
#[template(path = "register.html")]
pub struct RegisterTemplate {
    pub error: Option<String>,
    pub first_name: String,
    pub last_name: String,
    pub email: String,
    pub dev_login_enabled: bool,
}

#[derive(Template)]
#[template(path = "forgot_password.html")]
pub struct ForgotPasswordTemplate {
    pub error: Option<String>,
    pub message: Option<String>,
    pub email: String,
}

#[derive(Template)]
#[template(path = "reset_password.html")]
pub struct ResetPasswordTemplate {
    pub error: Option<String>,
    pub token: String,
}

#[derive(Template)]
#[template(path = "error.html")]
pub struct ErrorTemplate {
    pub status: u16,
    pub message: String,
    pub details: String,
}

#[derive(Template)]
#[template(path = "team.html")]
pub struct TeamTemplate {
    pub header: PublicHeader,
}

#[derive(Template)]
#[template(path = "sitemap.xml")]
pub struct SitemapTemplate {
    pub origin: String,
    pub home_enabled: bool,
    pub docs_enabled: bool,
}

// --- Dashboard ---

/// Context shared by every dashboard template
#[derive(Debug, Clone)]
pub struct DashContext {
    pub page_title: String,
    pub active: String,
    pub display_name: String,
    pub email: String,
    pub initials: String,
    pub is_admin: bool,
}

impl DashContext {
    pub fn from_user(user: &AuthenticatedUser, active: &str, page_title: &str) -> Self {
        let full_name = format!("{} {}", user.first_name, user.last_name);
        let display_name = if full_name.trim().is_empty() {
            user.email.clone()
        } else {
            full_name.trim().to_string()
        };
        let initials = initials_from(&user.first_name, &user.last_name, &user.email);
        Self {
            page_title: page_title.to_string(),
            active: active.to_string(),
            display_name,
            email: user.email.clone(),
            initials,
            is_admin: user.is_admin,
        }
    }
}

fn initials_from(first_name: &str, last_name: &str, email: &str) -> String {
    let mut out = String::new();
    for part in [first_name, last_name]
        .into_iter()
        .filter(|p| !p.is_empty())
    {
        if let Some(c) = part.chars().next() {
            out.push(c.to_ascii_uppercase());
        }
    }
    if out.is_empty()
        && let Some(c) = email.chars().next()
    {
        out.push(c.to_ascii_uppercase());
    }
    out
}

#[derive(Template)]
#[template(path = "dash/base.html")]
#[allow(dead_code)]
pub struct DashboardTemplate {
    pub page_title: String,
    pub active: String,
    pub display_name: String,
    pub email: String,
    pub initials: String,
    pub is_admin: bool,
    pub domain: Option<String>,
    pub nameservers: Vec<String>,
    pub title: String,
    pub description: String,
    pub zones: Vec<DnsZone>,
    pub verified_count: usize,
    pub pending_count: usize,
    pub zone_name: String,
    pub records: Vec<DnsRecord>,
    /// Record type names offered by the DNS record form.
    pub record_types: Vec<String>,
    pub recent_logs: Vec<QueryLogEntry>,
    pub ns_verified: bool,
    pub a_count: usize,
    pub cname_count: usize,
    pub other_count: usize,
    pub summary: Option<TrafficSummary>,
    pub timeseries: Vec<TimeseriesPoint>,
    pub by_zone: Vec<ZoneTraffic>,
    pub top_queries: Vec<TopQuery>,
    pub logs: Vec<QueryLogEntry>,
    pub log_summary: QueryLogsSummary,
    pub log_zone: String,
    pub notifications: Vec<Notification>,
    pub keys: Vec<ApiKey>,
    pub created_key: Option<CreatedApiKey>,
    pub user: AuthenticatedUser,
    pub sessions: Vec<UserSession>,
    pub users: Vec<AdminUser>,
    pub admin_zones: Vec<AdminZone>,
    pub show_admin_zones: bool,
    pub stats: Option<AdminStats>,
    /// Registered feature flags grouped by tag for the admin panel.
    pub feature_flag_groups: Vec<FeatureFlagGroup>,
    pub feature_flag_count: i64,
    /// Every registered tag, for the feature flag category filter.
    pub feature_flag_tags: Vec<String>,
    pub feature_flag_query: String,
    pub feature_flag_tag: String,
    pub feature_flag_sort: String,
    pub traffic_summary: Option<TrafficSummary>,
    pub traffic_timeseries: Vec<TimeseriesPoint>,
    pub message: Option<String>,
    pub error: Option<String>,
    /// Total records across every zone, for the DNS tool tile.
    pub record_count: i64,
    /// Non-revoked API keys, for the API tokens tile.
    pub active_tokens: usize,
    /// Public origin for the dashboard's example API request.
    pub api_base_url: String,
}

impl_template_response!(
    HomeTemplate,
    PrivacyTemplate,
    TermsTemplate,
    SecurityTemplate,
    LoginTemplate,
    RegisterTemplate,
    ForgotPasswordTemplate,
    ResetPasswordTemplate,
    ErrorTemplate,
    TeamTemplate,
    DashboardTemplate,
);

#[cfg(test)]
mod tests {
    use askama::Template;

    use super::SitemapTemplate;

    #[test]
    fn sitemap_renders_balanced_urls_and_respects_flags() {
        let xml = SitemapTemplate {
            origin: "https://example.com".into(),
            home_enabled: true,
            docs_enabled: false,
        }
        .render()
        .expect("sitemap should render");

        assert_eq!(xml.matches("<url>").count(), xml.matches("</url>").count());
        assert!(xml.contains("<loc>https://example.com/</loc>"));
        assert!(xml.contains("<loc>https://example.com/privacy</loc>"));
        assert!(!xml.contains("/api/v1/docs/"));

        let xml = SitemapTemplate {
            origin: "https://example.com".into(),
            home_enabled: false,
            docs_enabled: true,
        }
        .render()
        .expect("sitemap should render");

        assert!(!xml.contains("<loc>https://example.com/</loc>"));
        assert!(xml.contains("<loc>https://example.com/api/v1/docs/</loc>"));
    }
}
