use crate::error::ApiError;
use axum::http::{HeaderMap, StatusCode};
use governor::{DefaultKeyedRateLimiter, Quota, RateLimiter};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::num::NonZeroU32;

/// API keys, stored only as SHA-256 hashes, each mapped to a tenant.
pub struct Auth {
    keys: HashMap<String, String>,
    limiter: DefaultKeyedRateLimiter<String>,
}

pub fn hash_key(k: &str) -> String {
    hex::encode(Sha256::digest(k.trim().as_bytes()))
}

impl Auth {
    /// `spec` is `tenant:key,tenant2:key2` (plain keys, hashed on load) or
    /// `tenant:sha256:<hex>` entries. Empty disables authentication.
    pub fn from_spec(spec: &str, per_minute: u32) -> Self {
        let mut keys = HashMap::new();
        for entry in spec.split(',').map(str::trim).filter(|e| !e.is_empty()) {
            let Some((tenant, rest)) = entry.split_once(':') else {
                continue;
            };
            let hash = match rest.strip_prefix("sha256:") {
                Some(h) => h.to_lowercase(),
                None => hash_key(rest),
            };
            keys.insert(hash, tenant.to_string());
        }
        let quota = Quota::per_minute(NonZeroU32::new(per_minute.max(1)).expect("non-zero"));
        Self {
            keys,
            limiter: RateLimiter::keyed(quota),
        }
    }

    pub fn enabled(&self) -> bool {
        !self.keys.is_empty()
    }

    /// Returns the tenant for the request's key (`X-API-Key` or bearer).
    pub fn tenant(&self, headers: &HeaderMap) -> Result<String, ApiError> {
        if !self.enabled() {
            return Ok("default".into());
        }
        let presented = headers
            .get("x-api-key")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
            .or_else(|| {
                headers
                    .get("authorization")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.strip_prefix("Bearer "))
                    .map(str::to_string)
            })
            .ok_or_else(|| {
                ApiError::new(StatusCode::UNAUTHORIZED, "unauthorized", "missing API key")
            })?;
        let tenant = self
            .keys
            .get(&hash_key(&presented))
            .cloned()
            .ok_or_else(|| {
                ApiError::new(StatusCode::UNAUTHORIZED, "unauthorized", "invalid API key")
            })?;
        if self.limiter.check_key(&tenant).is_err() {
            return Err(ApiError {
                retry_after: Some(5),
                ..ApiError::new(
                    StatusCode::TOO_MANY_REQUESTS,
                    "rate_limited",
                    "too many requests for this key",
                )
            });
        }
        Ok(tenant)
    }
}
