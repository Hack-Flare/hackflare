use std::net::IpAddr;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::prelude::*;
use utoipa::ToSchema;
use uuid::Uuid;

#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct User {
    pub id: String,
    pub email: String,
    pub first_name: String,
    pub last_name: String,
    pub verification_status: String,
    pub ysws_eligible: bool,
    pub password_hash: Option<String>,
    pub email_verified: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,

    // HCA Access Data
    pub hca_access_token: String,
    pub hca_refresh_token: String,
    pub hca_token_expires_at: DateTime<Utc>,
    pub is_admin: bool,
}

#[derive(Debug, Clone, FromRow, Serialize, Deserialize, ToSchema)]
pub struct UserNotification {
    pub id: Uuid,
    pub user_id: String,
    pub title: String,
    pub message: String,
    #[sqlx(rename = "type")]
    pub notif_type: String,
    pub read: bool,
    pub link: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, FromRow, Serialize, Deserialize, ToSchema)]
pub struct UserSession {
    pub id: Uuid,
    pub user_id: String,
    #[schema(value_type = String)]
    pub ip_address: IpAddr,

    pub expires_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,

    pub revoked_at: Option<DateTime<Utc>>,
}
