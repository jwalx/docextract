use serde::Serialize;

/// Content hash used for document ids and cache keys (`b3:<hex>`).
pub fn content_hash(bytes: &[u8]) -> String {
    format!("b3:{}", blake3::hash(bytes).to_hex())
}

/// Hash of any serialisable value, via its canonical JSON form.
pub fn json_hash<T: Serialize>(value: &T) -> String {
    let bytes = serde_json::to_vec(value).unwrap_or_default();
    content_hash(&bytes)
}

/// Combines several parts into one cache key.
pub fn cache_key(parts: &[&str]) -> String {
    let mut h = blake3::Hasher::new();
    for p in parts {
        h.update(p.as_bytes());
        h.update(&[0x1f]);
    }
    format!("b3:{}", h.finalize().to_hex())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable() {
        assert_eq!(content_hash(b"abc"), content_hash(b"abc"));
        assert_ne!(cache_key(&["a", "bc"]), cache_key(&["ab", "c"]));
    }
}
