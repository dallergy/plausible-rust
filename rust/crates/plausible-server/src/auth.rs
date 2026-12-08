//! API keys, hashed exactly like upstream `Plausible.Auth.ApiKey.do_hash/1`
//! (sha256(secret_key_base <> key), lowercase hex), so keys from a CE database keep working.
//!
//! SCAFFOLD LIMITATION: there is no user/team model yet, so any valid key can read any site.
//! Upstream scopes keys to the owner's sites; that lands with the accounts port.

use sha2::{Digest, Sha256};

pub fn hash_key(secret_key_base: &str, key: &str) -> String {
    let mut h = Sha256::new();
    h.update(secret_key_base.as_bytes());
    h.update(key.as_bytes());
    hex::encode(h.finalize())
}

pub async fn create_api_key(
    pool: &pl_db::sqlx::PgPool,
    secret_key_base: &str,
    name: &str,
) -> anyhow::Result<String> {
    let bytes: [u8; 48] = std::array::from_fn(|_| rand::random::<u8>());
    let key: String = hex::encode(bytes);
    pl_db::sqlx::query("INSERT INTO api_keys (name, key_prefix, key_hash) VALUES ($1, $2, $3)")
        .bind(name)
        .bind(&key[..6])
        .bind(hash_key(secret_key_base, &key))
        .execute(pool)
        .await?;
    Ok(key)
}

pub async fn verify(pool: &pl_db::sqlx::PgPool, secret_key_base: &str, key: &str) -> bool {
    let hash = hash_key(secret_key_base, key);
    pl_db::sqlx::query_scalar::<_, i64>("SELECT id FROM api_keys WHERE key_hash = $1")
        .bind(hash)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()
        .is_some()
}
