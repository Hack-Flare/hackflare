use chrono::{Duration, Utc};
use hackflare_app::{
    flipper::{FeatureFlag, KIND_BOOLEAN, KIND_TEXT},
    frontend::routes::dash::{feature_flag_groups, feature_flag_tags},
};
use uuid::Uuid;

fn flag(
    key: &str,
    tag: &str,
    kind: &str,
    enabled: bool,
    updated_at: chrono::DateTime<Utc>,
) -> FeatureFlag {
    FeatureFlag {
        id: Uuid::new_v4(),
        key: key.to_string(),
        tag: tag.to_string(),
        description: format!("{key} description"),
        kind: kind.to_string(),
        enabled,
        value: String::new(),
        default_value: String::new(),
        updated_by: None,
        created_at: updated_at,
        updated_at,
    }
}

#[test]
fn groups_filter_by_query_and_category() {
    let now = Utc::now();
    let flags = vec![
        flag("alpha", "frontend", KIND_BOOLEAN, true, now),
        flag("beta", "frontend", KIND_TEXT, false, now),
        flag("gamma", "dns", KIND_BOOLEAN, false, now),
    ];

    let groups = feature_flag_groups(flags, "beta", "frontend", "key");
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].tag, "frontend");
    assert_eq!(groups[0].flags.len(), 1);
    assert_eq!(groups[0].flags[0].key, "beta");
}

#[test]
fn groups_sort_by_recent_update() {
    let now = Utc::now();
    let flags = vec![
        flag(
            "older",
            "frontend",
            KIND_BOOLEAN,
            true,
            now - Duration::minutes(5),
        ),
        flag("newer", "frontend", KIND_BOOLEAN, true, now),
    ];

    let groups = feature_flag_groups(flags, "", "", "updated");
    let keys: Vec<&str> = groups[0]
        .flags
        .iter()
        .map(|flag| flag.key.as_str())
        .collect();
    assert_eq!(keys, ["newer", "older"]);
}

#[test]
fn tags_are_unique_and_sorted() {
    let now = Utc::now();
    let flags = vec![
        flag("a", "frontend", KIND_BOOLEAN, true, now),
        flag("b", "dns", KIND_BOOLEAN, true, now),
        flag("c", "frontend", KIND_BOOLEAN, true, now),
    ];

    assert_eq!(
        feature_flag_tags(&flags),
        vec!["dns".to_string(), "frontend".to_string()]
    );
}
