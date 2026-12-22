use argon2::password_hash::SaltString;
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use rand::rngs::OsRng;
use scrypt::Params as ScryptParams;
use subtle::ConstantTimeEq;
use unicode_normalization::UnicodeNormalization;

/// Prefix marking a password hash imported from v1 Better Auth (`saltHex:keyHex`).
pub const LEGACY_BETTER_AUTH_PREFIX: &str = "scrypt-ba$";

pub enum VerifyOutcome {
    Valid,
    ValidNeedsRehash,
    Invalid,
}

pub fn hash_password(password: &str) -> anyhow::Result<String> {
    let salt = SaltString::generate(&mut OsRng);
    let hash = Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map_err(|e| anyhow::anyhow!("Argon2 hashing failed: {e}"))?
        .to_string();
    Ok(hash)
}

pub fn verify_password(stored_hash: &str, password: &str) -> VerifyOutcome {
    if let Some(legacy) = stored_hash.strip_prefix(LEGACY_BETTER_AUTH_PREFIX) {
        if verify_better_auth_scrypt(legacy, password) {
            return VerifyOutcome::ValidNeedsRehash;
        }
        return VerifyOutcome::Invalid;
    }

    let Ok(parsed) = PasswordHash::new(stored_hash) else {
        return VerifyOutcome::Invalid;
    };
    if Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
    {
        VerifyOutcome::Valid
    } else {
        VerifyOutcome::Invalid
    }
}

/// Verifies Better Auth's `@better-auth/utils` Node scrypt format:
/// `N=16384 (log_n=14), r=16, p=1, dkLen=64`, NFKC-normalized password,
/// salt passed as the UTF-8 hex string (`<saltHex>:<derivedKeyHex>`).
fn verify_better_auth_scrypt(stored: &str, password: &str) -> bool {
    let Some((salt_hex, expected_hex)) = stored.split_once(':') else {
        return false;
    };
    if salt_hex.is_empty() || expected_hex.len() != 128 {
        return false;
    }
    let Ok(expected_bytes) = hex::decode(expected_hex) else {
        return false;
    };
    if expected_bytes.len() != 64 {
        return false;
    }

    let normalized: String = password.nfkc().collect();
    let Ok(params) = ScryptParams::new(14, 16, 1, 64) else {
        return false;
    };
    let mut derived = [0u8; 64];
    if scrypt::scrypt(normalized.as_bytes(), salt_hex.as_bytes(), &params, &mut derived).is_err() {
        return false;
    }
    bool::from(derived.ct_eq(&expected_bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argon2_roundtrip() {
        let hash = hash_password("correct-horse-battery-staple").unwrap();
        assert!(hash.starts_with("$argon2id$"));
        assert!(matches!(
            verify_password(&hash, "correct-horse-battery-staple"),
            VerifyOutcome::Valid
        ));
        assert!(matches!(
            verify_password(&hash, "wrong"),
            VerifyOutcome::Invalid
        ));
    }

    #[test]
    fn better_auth_scrypt_verification_and_rehash_flag() {
        // Compute a reference vector using Better Auth's exact params (N=16384, r=16, p=1, dkLen=64)
        let salt = "0123456789abcdef0123456789abcdef";
        let pw = "GateyTest!2026";
        let params = ScryptParams::new(14, 16, 1, 64).unwrap();
        let mut key = [0u8; 64];
        scrypt::scrypt(pw.as_bytes(), salt.as_bytes(), &params, &mut key).unwrap();
        let stored = format!("{LEGACY_BETTER_AUTH_PREFIX}{salt}:{}", hex::encode(key));

        assert!(matches!(
            verify_password(&stored, pw),
            VerifyOutcome::ValidNeedsRehash
        ));
        assert!(matches!(
            verify_password(&stored, "wrong"),
            VerifyOutcome::Invalid
        ));
    }
}
