use std::{path::Path, sync::Arc, time::Duration};

use tokio::sync::RwLock;

use anyhow::Result;
use axum::extract::FromRef;
use hackflare_dns::{
    DnsConfig,
    ns::{AuthorityStore, PostgresPersistence, ZonePersistence},
};
use sqlx::{
    PgPool,
    migrate::{Migrate, Migrator},
    postgres::PgPoolOptions,
};

use crate::{
    api::services::{
        api_keys::ApiKeysService, email::EmailService, user_sessions::UserSessionsService,
        users::UsersService,
    },
    auth::password_reset::PasswordResetService,
    config::Config,
    flipper::{
        DISABLE_DEV_LOGIN, DISABLE_DOCS, DISABLE_HCA, DISABLE_HOME_PAGE, DISABLE_SIGNUPS,
        FeatureFlags,
    },
};

#[derive(Clone, FromRef)]
pub struct AppState {
    pub config: Arc<Config>,
    pub(crate) dev_mode: bool,
    pub(crate) http_client: reqwest::Client,
    pub db: PgPool,

    // -- dns --
    pub(crate) dns_config: DnsConfig,
    pub dns_authority: Arc<AuthorityStore>,

    // -- services --
    pub(crate) flags: FeatureFlags,
    pub(crate) api_keys: ApiKeysService,
    pub(crate) users: UsersService,
    pub(crate) user_sessions: UserSessionsService,
    pub(crate) email: Arc<RwLock<Option<EmailService>>>,
    pub(crate) password_reset: PasswordResetService,
}

#[instrument(skip(db))]
async fn migrate_or_verify(db: &PgPool, config: &Config) -> Result<()> {
    let migrations_path =
        std::env::var("MIGRATIONS_PATH").unwrap_or_else(|_| "database/migrations".to_string());
    let migrator = Migrator::new(Path::new(&migrations_path)).await?;

    if config.auto_migrate {
        migrator.run(db).await?;
    } else {
        let mut conn = db.acquire().await?;

        if let Some(version) = conn.dirty_version(migrator.table_name.as_ref()).await? {
            anyhow::bail!(
                "database in dirty state at version {}, manual intervention required",
                version
            );
        }

        let applied_map: std::collections::HashMap<_, _> = conn
            .list_applied_migrations(migrator.table_name.as_ref())
            .await?
            .into_iter()
            .map(|m| (m.version, m.checksum))
            .collect();

        debug!("number of applied migrations: {}", applied_map.len());

        for migration in migrator.iter() {
            if migration.migration_type.is_down_migration() {
                continue;
            }

            match applied_map.get(&migration.version) {
                Some(applied) => {
                    if migration.checksum.as_ref() != applied.as_ref() {
                        anyhow::bail!(
                            "checksum mismatch for migration {} '{}', manual intervention required",
                            migration.version,
                            migration.description
                        )
                    }
                }
                None => {
                    anyhow::bail!("migration {} missing from db", migration.version)
                }
            }
        }

        if applied_map.len()
            > migrator
                .migrations
                .iter()
                .filter(|m| !m.migration_type.is_down_migration())
                .count()
        {
            for applied_version in applied_map.keys() {
                if !migrator
                    .migrations
                    .iter()
                    .any(|m| m.version == *applied_version)
                {
                    anyhow::bail!(
                        "Database has migration {} which is missing locally.",
                        applied_version
                    );
                }
            }
        }

        info!("database schema verified");
    }
    Ok(())
}

impl AppState {
    pub async fn new(config: Config) -> Result<Self> {
        Self::new_with_dev_mode(config, false).await
    }

    pub async fn new_with_dev_mode(config: Config, dev_mode: bool) -> Result<Self> {
        info!(%config.environment, "setting up app state");

        let http_client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .expect("failed to create http client");
        info!("http client initialized");

        let db = PgPoolOptions::new()
            .max_connections(50)
            .connect(config.database_url.as_str())
            .await?;
        info!("database connection pool initialized");

        migrate_or_verify(&db, &config).await?;

        let users = UsersService::new(db.clone());
        let user_sessions = UserSessionsService::new(db.clone());
        let api_keys = ApiKeysService::new(db.clone());
        let flags = FeatureFlags::new(db.clone());
        flags.initialize().await?;
        flags
            .register(
                DISABLE_HOME_PAGE,
                "frontend",
                "Redirect / to the dashboard instead of rendering the public home page.",
            )
            .await?;
        flags
            .register(
                DISABLE_SIGNUPS,
                "auth",
                "Close new account creation while keeping existing accounts able to sign in.",
            )
            .await?;
        flags
            .register_boolean_with_default(
                DISABLE_HCA,
                "auth",
                "Disable Hack Club Authentication.",
                true,
            )
            .await?;
        flags
            .register_boolean_with_default(
                DISABLE_DOCS,
                "api",
                "Disable the Scalar API reference and OpenAPI specification endpoints.",
                false,
            )
            .await?;
        if dev_mode {
            flags
                .register_boolean_with_default(
                    DISABLE_DEV_LOGIN,
                    "auth",
                    "Disable the development-only login option.",
                    false,
                )
                .await?;
        } else {
            flags.unregister(DISABLE_DEV_LOGIN).await?;
        }

        let dns_config = DnsConfig::from_env();
        let persistence: Arc<dyn ZonePersistence> = Arc::new(PostgresPersistence::new(db.clone()));
        let dns_authority = Arc::new(AuthorityStore::with_persistence(
            dns_config.clone(),
            persistence,
        ));
        dns_authority.load_zones_from_storage().await?;
        info!("dns zones loaded from storage");

        let email = Arc::new(RwLock::new(config.smtp.as_ref().map(EmailService::new)));
        let password_reset = PasswordResetService::new(db.clone());

        Ok(Self {
            config: Arc::new(config),
            dev_mode,
            http_client,
            db,
            dns_config,
            dns_authority,
            flags,
            api_keys,
            users,
            user_sessions,
            email,
            password_reset,
        })
    }
}
