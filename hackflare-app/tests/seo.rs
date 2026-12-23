use askama::Template;
use axum::{
    body::to_bytes,
    http::{HeaderMap, HeaderValue, StatusCode, header},
};
use hackflare_app::frontend::{
    HomeTemplate, LoginTemplate, PrivacyTemplate, PublicHeader, SitemapTemplate,
    routes::public::robots,
};

fn public_header(origin: &str) -> PublicHeader {
    PublicHeader {
        is_signed_in: false,
        display_name: String::new(),
        email: String::new(),
        initials: String::new(),
        is_admin: false,
        origin: origin.to_string(),
    }
}

async fn robots_body(headers: HeaderMap) -> String {
    let response = robots(headers).await;
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("robots body should collect");
    String::from_utf8(bytes.to_vec()).expect("robots body should be utf-8")
}

#[test]
fn home_page_has_seo_tags() {
    let html = HomeTemplate {
        header: public_header("https://example.com"),
    }
    .render()
    .expect("home page should render");

    assert!(html.contains("<title>Hackflare - Free, open-source DNS</title>"));
    assert!(html.contains(r#"<link rel="canonical" href="https://example.com/" />"#));
    assert!(
        html.contains(
            r#"<meta property="og:title" content="Hackflare - Free, open-source DNS" />"#
        )
    );
    assert!(html.contains(r#""@type": "WebSite""#));
}

#[test]
fn legal_page_sets_canonical_and_indexable_robots() {
    let html = PrivacyTemplate {
        header: public_header("https://example.com"),
    }
    .render()
    .expect("privacy page should render");

    assert!(html.contains(r#"<link rel="canonical" href="https://example.com/privacy" />"#));
    assert!(html.contains(r#"<meta name="robots" content="index, follow" />"#));
}

#[test]
fn auth_page_is_noindex() {
    let html = LoginTemplate::new(
        String::new(),
        "/api/v1/auth/login".into(),
        true,
        false,
        true,
    )
    .render()
    .expect("login page should render");

    assert!(html.contains(r#"<meta name="robots" content="noindex, nofollow" />"#));
}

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

#[tokio::test]
async fn robots_points_to_the_sitemap() {
    let body = robots_body(HeaderMap::new()).await;

    assert!(body.contains("Disallow: /dash"));
    assert!(body.contains("Sitemap: http://localhost:3000/sitemap.xml"));
}

#[tokio::test]
async fn robots_uses_forwarded_https_and_rejects_invalid_hosts() {
    let mut headers = HeaderMap::new();
    headers.insert(header::HOST, HeaderValue::from_static("hackflare.net"));
    headers.insert("x-forwarded-proto", HeaderValue::from_static("https"));

    let body = robots_body(headers).await;
    assert!(body.contains("Sitemap: https://hackflare.net/sitemap.xml"));

    let mut headers = HeaderMap::new();
    headers.insert(header::HOST, HeaderValue::from_static("evil.example/path"));

    let body = robots_body(headers).await;
    assert!(body.contains("Sitemap: http://localhost:3000/sitemap.xml"));
}
