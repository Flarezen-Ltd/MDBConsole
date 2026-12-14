//! S3 destinations (credentials encrypted at rest).

use super::s3::{S3Config, S3};
use crate::secrets::Secrets;
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Destination {
    pub id: i64,
    pub name: String,
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub prefix: String,
    pub access_key: String,
    #[serde(skip)]
    pub secret_enc: String,
    pub path_style: bool,
    pub created_at: i64,
}

#[derive(Debug, Deserialize)]
pub struct DestinationInput {
    pub name: String,
    pub endpoint: String,
    #[serde(default)]
    pub region: String,
    pub bucket: String,
    #[serde(default)]
    pub prefix: String,
    pub access_key: String,
    /// Required on create; omit/empty on update to keep the stored secret.
    #[serde(default)]
    pub secret_key: String,
    #[serde(default = "yes")]
    pub path_style: bool,
}
fn yes() -> bool {
    true
}

/// "backups/prod" -> "backups/prod/" ; "" -> ""
pub fn normalize_prefix(p: &str) -> Result<String> {
    let p = p.trim().trim_matches('/');
    if p.is_empty() {
        return Ok(String::new());
    }
    if p.len() > 200 || !p.chars().all(|c| c.is_ascii_alphanumeric() || "-_./".contains(c)) || p.contains("..") {
        bail!("Prefix may contain letters, digits, - _ . and /");
    }
    Ok(format!("{p}/"))
}

impl DestinationInput {
    fn validate(&self) -> Result<(String, String)> {
        if self.name.trim().is_empty() || self.name.len() > 60 {
            bail!("Name is required (max 60 characters)");
        }
        let region = if self.region.trim().is_empty() { "us-east-1".to_string() } else { self.region.trim().to_string() };
        if !region.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            bail!("Invalid region");
        }
        if self.access_key.trim().is_empty() {
            bail!("Access key is required");
        }
        Ok((region, normalize_prefix(&self.prefix)?))
    }
}

impl Destination {
    pub fn client(&self, secrets: &Secrets) -> Result<S3> {
        S3::new(S3Config {
            endpoint: self.endpoint.clone(),
            region: self.region.clone(),
            bucket: self.bucket.clone(),
            access_key: self.access_key.clone(),
            secret_key: secrets.decrypt(&self.secret_enc)?,
            path_style: self.path_style,
        })
    }
}

pub async fn list(db: &SqlitePool) -> Result<Vec<Destination>> {
    Ok(sqlx::query_as("SELECT * FROM backup_destinations ORDER BY name").fetch_all(db).await?)
}

pub async fn get(db: &SqlitePool, id: i64) -> Result<Destination> {
    sqlx::query_as("SELECT * FROM backup_destinations WHERE id = ?")
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| anyhow::anyhow!("Destination not found"))
}

/// Build a client from unsaved input (for "Test connection" before saving).
pub fn client_from_input(input: &DestinationInput, existing_secret: Option<String>) -> Result<(S3, String)> {
    let (region, prefix) = input.validate()?;
    let secret = if input.secret_key.is_empty() { existing_secret.unwrap_or_default() } else { input.secret_key.clone() };
    if secret.is_empty() {
        bail!("Secret key is required");
    }
    let s3 = S3::new(S3Config {
        endpoint: input.endpoint.trim().trim_end_matches('/').to_string(),
        region,
        bucket: input.bucket.trim().to_string(),
        access_key: input.access_key.trim().to_string(),
        secret_key: secret,
        path_style: input.path_style,
    })?;
    Ok((s3, prefix))
}

pub async fn create(db: &SqlitePool, secrets: &Secrets, input: &DestinationInput) -> Result<i64> {
    let (region, prefix) = input.validate()?;
    if input.secret_key.is_empty() {
        bail!("Secret key is required");
    }
    // Validates endpoint/bucket format.
    client_from_input(input, None)?;
    let r = sqlx::query(
        "INSERT INTO backup_destinations(name, endpoint, region, bucket, prefix, access_key, secret_enc, path_style, created_at)
         VALUES(?,?,?,?,?,?,?,?,?)",
    )
    .bind(input.name.trim())
    .bind(input.endpoint.trim().trim_end_matches('/'))
    .bind(region)
    .bind(input.bucket.trim())
    .bind(prefix)
    .bind(input.access_key.trim())
    .bind(secrets.encrypt(&input.secret_key)?)
    .bind(input.path_style)
    .bind(crate::util::now())
    .execute(db)
    .await;
    match r {
        Ok(r) => Ok(r.last_insert_rowid()),
        Err(sqlx::Error::Database(e)) if e.is_unique_violation() => bail!("A destination named '{}' already exists", input.name.trim()),
        Err(e) => Err(e.into()),
    }
}

pub async fn update(db: &SqlitePool, secrets: &Secrets, id: i64, input: &DestinationInput) -> Result<()> {
    let existing = get(db, id).await?;
    let (region, prefix) = input.validate()?;
    let secret_enc = if input.secret_key.is_empty() { existing.secret_enc } else { secrets.encrypt(&input.secret_key)? };
    client_from_input(input, Some("x".into()))?;
    sqlx::query(
        "UPDATE backup_destinations SET name=?, endpoint=?, region=?, bucket=?, prefix=?, access_key=?, secret_enc=?, path_style=? WHERE id=?",
    )
    .bind(input.name.trim())
    .bind(input.endpoint.trim().trim_end_matches('/'))
    .bind(region)
    .bind(input.bucket.trim())
    .bind(prefix)
    .bind(input.access_key.trim())
    .bind(secret_enc)
    .bind(input.path_style)
    .bind(id)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn delete(db: &SqlitePool, id: i64) -> Result<()> {
    sqlx::query("DELETE FROM backup_destinations WHERE id = ?").bind(id).execute(db).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixes() {
        assert_eq!(normalize_prefix("").unwrap(), "");
        assert_eq!(normalize_prefix("/backups/prod/").unwrap(), "backups/prod/");
        assert!(normalize_prefix("../etc").is_err());
        assert!(normalize_prefix("a b").is_err());
    }
}
