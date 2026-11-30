//! Database-backed feature flags grouped by tag.
//!
//! Boolean flags are disabled by default unless registered with an enabled default.
//! A feature becomes toggleable in the admin dashboard after it is registered.
//! Boolean flags stay disabled until enabled, while text flags keep their last saved value and registered default.

use std::{collections::HashMap, sync::Arc, time::Duration};

use anyhow::{Result, bail};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, query_as};
use tokio::sync::{Mutex, RwLock};
use uuid::Uuid;

/// Replaces the public home page with a redirect to the dashboard.
pub const DISABLE_HOME_PAGE: &str = "disable_home_page";

/// Closes new account creation while keeping existing accounts able to sign in.
pub const DISABLE_SIGNUPS: &str = "disable_signups";

/// Disables Hack Club Authentication.
pub const DISABLE_HCA: &str = "disable_hca";

/// Disables API documentation.
pub const DISABLE_DOCS: &str = "disable_docs";

/// Disables the development-only login option.
pub const DISABLE_DEV_LOGIN: &str = "disable_dev_login";

/// Boolean flags are toggled on or off.
pub const KIND_BOOLEAN: &str = "boolean";

/// Text flags store a free-form string value.
pub const KIND_TEXT: &str = "text";

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct FeatureFlag {
    pub id: Uuid,
    pub key: String,
    pub tag: String,
    pub description: String,
    pub kind: String,
    pub enabled: bool,
    pub value: String,
    pub default_value: String,
    pub updated_by: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Clone)]
pub struct FeatureFlags {
    db: PgPool,
    cache: Arc<RwLock<HashMap<String, FeatureFlag>>>,
    cache_update: Arc<Mutex<()>>,
}

impl FeatureFlags {
    pub fn new(db: PgPool) -> Self {
        Self {
            db,
            cache: Arc::new(RwLock::new(HashMap::new())),
            cache_update: Arc::new(Mutex::new(())),
        }
    }

    /// Load flags into memory and refresh the cache every 30 seconds.
    pub async fn initialize(&self) -> Result<()> {
        self.refresh().await?;
        let flags = self.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(30));
            interval.tick().await;
            loop {
                interval.tick().await;
                if let Err(error) = flags.refresh().await {
                    warn!(%error, "failed to refresh feature flag cache");
                }
            }
        });
        Ok(())
    }

    /// Replace the in-memory catalogue with the current database values.
    pub async fn refresh(&self) -> Result<()> {
        let _update = self.cache_update.lock().await;
        let rows = query_as::<_, FeatureFlag>(
            r#"
            SELECT id, key, tag, description, kind, enabled, value, default_value, updated_by, created_at, updated_at
            FROM feature_flags
            ORDER BY tag, key
            "#,
        )
        .fetch_all(&self.db)
        .await?;
        let flags = rows
            .into_iter()
            .map(|flag| (flag.key.clone(), flag))
            .collect();
        *self.cache.write().await = flags;
        Ok(())
    }

    /// Every registered flag, grouped by tag when read in order.
    pub async fn list(&self) -> Result<Vec<FeatureFlag>> {
        let mut flags: Vec<_> = self.cache.read().await.values().cloned().collect();
        flags.sort_by(|left, right| (&left.tag, &left.key).cmp(&(&right.tag, &right.key)));
        Ok(flags)
    }

    pub async fn count(&self) -> Result<i64> {
        Ok(self.cache.read().await.len() as i64)
    }

    pub async fn find(&self, key: &str) -> Result<Option<FeatureFlag>> {
        Ok(self.cache.read().await.get(key).cloned())
    }

    /// Whether a boolean feature is enabled. Unknown flags and text flags are always disabled.
    pub async fn is_enabled(&self, key: &str) -> Result<bool> {
        Ok(self
            .cache
            .read()
            .await
            .get(key)
            .is_some_and(|flag| flag.kind == KIND_BOOLEAN && flag.enabled))
    }

    /// The saved value of a text flag. Unknown flags and boolean flags return `None`.
    pub async fn text_value(&self, key: &str) -> Result<Option<String>> {
        Ok(self.cache.read().await.get(key).and_then(|flag| {
            (flag.kind == KIND_TEXT).then(|| flag.value.clone())
        }))
    }

    /// Add a boolean flag to the catalogue or refresh its metadata without changing its current state.
    pub async fn register(&self, key: &str, tag: &str, description: &str) -> Result<FeatureFlag> {
        self.register_boolean_with_default(key, tag, description, false)
            .await
    }

    /// Add a boolean flag with a registered default or refresh its metadata without changing its current state.
    pub async fn register_boolean_with_default(
        &self,
        key: &str,
        tag: &str,
        description: &str,
        default_enabled: bool,
    ) -> Result<FeatureFlag> {
        self.register_with(key, tag, description, KIND_BOOLEAN, "", default_enabled)
            .await
    }

    /// Add a text flag to the catalogue or refresh its metadata without changing its current value.
    pub async fn register_text(
        &self,
        key: &str,
        tag: &str,
        description: &str,
        default_value: &str,
    ) -> Result<FeatureFlag> {
        self.register_with(key, tag, description, KIND_TEXT, default_value, false)
            .await
    }

    /// Remove a flag from the database and the in-memory catalogue.
    pub async fn unregister(&self, key: &str) -> Result<()> {
        let _update = self.cache_update.lock().await;
        sqlx::query("DELETE FROM feature_flags WHERE key = $1")
            .bind(key)
            .execute(&self.db)
            .await?;
        self.cache.write().await.remove(key);
        Ok(())
    }

    async fn register_with(
        &self,
        key: &str,
        tag: &str,
        description: &str,
        kind: &str,
        default_value: &str,
        default_enabled: bool,
    ) -> Result<FeatureFlag> {
        let key = key.trim();
        let tag = tag.trim();
        if key.is_empty() {
            bail!("feature flag key is required");
        }
        if tag.is_empty() {
            bail!("feature flag tag is required");
        }

        let _update = self.cache_update.lock().await;
        let flag = query_as::<_, FeatureFlag>(
            r#"
            INSERT INTO feature_flags (key, tag, description, kind, value, default_value, enabled)
            VALUES ($1, $2, $3, $4, $5, $5, $6)
            ON CONFLICT (key) DO UPDATE
            SET tag = EXCLUDED.tag,
                description = EXCLUDED.description,
                kind = EXCLUDED.kind,
                default_value = EXCLUDED.default_value,
                value = CASE
                    WHEN feature_flags.kind = EXCLUDED.kind THEN feature_flags.value
                    ELSE EXCLUDED.value
                END
            RETURNING id, key, tag, description, kind, enabled, value, default_value, updated_by, created_at, updated_at
            "#,
        )
        .bind(key)
        .bind(tag)
        .bind(description)
        .bind(kind)
        .bind(default_value)
        .bind(default_enabled)
        .fetch_one(&self.db)
        .await?;
        self.cache
            .write()
            .await
            .insert(flag.key.clone(), flag.clone());
        Ok(flag)
    }

    /// Enable or disable a boolean flag. Returns `None` when the flag is missing or not boolean.
    pub async fn set_enabled(
        &self,
        key: &str,
        enabled: bool,
        updated_by: Option<&str>,
    ) -> Result<Option<FeatureFlag>> {
        let _update = self.cache_update.lock().await;
        let flag = query_as::<_, FeatureFlag>(
            r#"
            UPDATE feature_flags
            SET enabled = $2, updated_by = $3, updated_at = NOW()
            WHERE key = $1 AND kind = $4
            RETURNING id, key, tag, description, kind, enabled, value, default_value, updated_by, created_at, updated_at
            "#,
        )
        .bind(key)
        .bind(enabled)
        .bind(updated_by)
        .bind(KIND_BOOLEAN)
        .fetch_optional(&self.db)
        .await?;
        if let Some(flag) = &flag {
            self.cache
                .write()
                .await
                .insert(flag.key.clone(), flag.clone());
        }
        Ok(flag)
    }

    /// Save a text flag value. Returns `None` when the flag is missing or not text.
    pub async fn set_value(
        &self,
        key: &str,
        value: &str,
        updated_by: Option<&str>,
    ) -> Result<Option<FeatureFlag>> {
        let _update = self.cache_update.lock().await;
        let flag = query_as::<_, FeatureFlag>(
            r#"
            UPDATE feature_flags
            SET value = $2, updated_by = $3, updated_at = NOW()
            WHERE key = $1 AND kind = $4
            RETURNING id, key, tag, description, kind, enabled, value, default_value, updated_by, created_at, updated_at
            "#,
        )
        .bind(key)
        .bind(value)
        .bind(updated_by)
        .bind(KIND_TEXT)
        .fetch_optional(&self.db)
        .await?;
        if let Some(flag) = &flag {
            self.cache
                .write()
                .await
                .insert(flag.key.clone(), flag.clone());
        }
        Ok(flag)
    }

    /// Restore a text flag to its registered default. Returns `None` when the flag is missing or not text.
    pub async fn reset_value(
        &self,
        key: &str,
        updated_by: Option<&str>,
    ) -> Result<Option<FeatureFlag>> {
        let _update = self.cache_update.lock().await;
        let flag = query_as::<_, FeatureFlag>(
            r#"
            UPDATE feature_flags
            SET value = default_value, updated_by = $2, updated_at = NOW()
            WHERE key = $1 AND kind = $3
            RETURNING id, key, tag, description, kind, enabled, value, default_value, updated_by, created_at, updated_at
            "#,
        )
        .bind(key)
        .bind(updated_by)
        .bind(KIND_TEXT)
        .fetch_optional(&self.db)
        .await?;
        if let Some(flag) = &flag {
            self.cache
                .write()
                .await
                .insert(flag.key.clone(), flag.clone());
        }
        Ok(flag)
    }
}
