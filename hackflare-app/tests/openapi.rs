#![allow(clippy::unwrap_used)]

use hackflare_app::api::routes::{openapi_spec, scalar_html};

#[test]
fn generated_openapi_documents_api_route_families() {
    let spec = serde_json::to_value(openapi_spec()).unwrap();
    let paths = spec["paths"].as_object().unwrap();

    for path in [
        "/api/v1/health",
        "/api/v1/auth/register",
        "/api/v1/auth/login",
        "/api/v1/users/me",
        "/api/v1/sessions",
        "/api/v1/dns/zones",
        "/api/v1/settings/api-keys",
        "/api/v1/logs/query-logs",
        "/api/v1/notifications/unread-count",
        "/api/v1/traffic/summary",
        "/api/v1/admin/stats",
    ] {
        assert!(paths.contains_key(path), "missing OpenAPI path {path}");
    }

    let login_methods = paths["/api/v1/auth/login"].as_object().unwrap();
    assert!(login_methods.contains_key("get"));
    assert!(login_methods.contains_key("post"));

    let security_schemes = spec["components"]["securitySchemes"].as_object().unwrap();
    assert!(security_schemes.contains_key("bearer_auth"));
    assert!(security_schemes.contains_key("cookie_auth"));
}

#[test]
fn generated_openapi_has_json_and_yaml_serializations() {
    let spec = openapi_spec();
    let json = serde_json::to_string(&spec).unwrap();
    let yaml = spec.to_yaml().unwrap();

    assert!(json.contains("\"openapi\""));
    assert!(yaml.contains("openapi:"));
    assert!(yaml.contains("/api/v1/dns/zones"));
}

#[test]
fn scalar_agent_is_disabled_in_the_docs_html() {
    let html = scalar_html();

    assert!(html.contains(r#"data-configuration='{"agent":{"disabled":true}}'"#));
    assert!(html.contains("https://cdn.jsdelivr.net/npm/@scalar/api-reference"));
}
