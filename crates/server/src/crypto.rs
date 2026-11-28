//! Passwörter, Tokens und verschlüsselte Geheimnisse.

use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::Engine;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use rand::RngCore;
use sha2::{Digest, Sha256};

/// Argon2id mit den OWASP-Mindestwerten (19 MiB, 2 Durchläufe).
fn argon2() -> Argon2<'static> {
    let params = Params::new(19 * 1024, 2, 1, None).unwrap_or_default();
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
}

pub fn hash_password(password: &str) -> anyhow::Result<String> {
    let mut salt = [0u8; 16];
    rand::rng().fill_bytes(&mut salt);
    let salt = SaltString::encode_b64(&salt).map_err(|e| anyhow::anyhow!("salt: {e}"))?;
    Ok(argon2()
        .hash_password(password.as_bytes(), &salt)
        .map_err(|e| anyhow::anyhow!("hash: {e}"))?
        .to_string())
}

pub fn verify_password(password: &str, phc: &str) -> bool {
    match PasswordHash::new(phc) {
        Ok(parsed) => argon2()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok(),
        Err(_) => false,
    }
}

/// Hash eines Dummy-Passworts, damit unbekannte Benutzer genauso lange
/// brauchen wie bekannte (kein Timing-Orakel für Benutzernamen).
pub fn dummy_verify(password: &str) {
    static DUMMY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let phc = DUMMY.get_or_init(|| hash_password("opspulse-dummy-password").unwrap_or_default());
    let _ = verify_password(password, phc);
}

/// Prüft die Mindestanforderungen an ein Passwort.
pub fn check_password_policy(password: &str, username: &str) -> Result<(), String> {
    let len = password.chars().count();
    if len < 12 {
        return Err("Das Passwort muss mindestens 12 Zeichen lang sein.".into());
    }
    if len > 256 {
        return Err("Das Passwort darf höchstens 256 Zeichen lang sein.".into());
    }
    if password.eq_ignore_ascii_case(username) {
        return Err("Das Passwort darf nicht dem Benutzernamen entsprechen.".into());
    }
    Ok(())
}

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    rand::rng().fill_bytes(&mut b);
    b
}

/// URL-sicheres zufälliges Token mit 256 Bit.
pub fn random_token() -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(random_bytes::<32>())
}

const BASE62: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

/// Zufällige Base62-Zeichenkette (Rejection Sampling, keine Verzerrung).
pub fn random_base62(len: usize) -> String {
    let mut out = String::with_capacity(len);
    let mut rng = rand::rng();
    while out.len() < len {
        let mut b = [0u8; 1];
        rng.fill_bytes(&mut b);
        // 248 = 62 * 4: alles darüber verwerfen.
        if b[0] < 248 {
            out.push(BASE62[(b[0] % 62) as usize] as char);
        }
    }
    out
}

pub fn sha256_hex(data: impl AsRef<[u8]>) -> String {
    hex::encode(Sha256::digest(data.as_ref()))
}

/// Vergleich in konstanter Zeit.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Verschlüsselt Geheimnisse der Benachrichtigungsziele.
#[derive(Clone)]
pub struct SecretBox {
    cipher: XChaCha20Poly1305,
}

impl SecretBox {
    pub fn new(key: [u8; 32]) -> Self {
        Self {
            cipher: XChaCha20Poly1305::new(&key.into()),
        }
    }

    /// Liefert (Ciphertext, Nonce).
    pub fn seal(&self, plaintext: &str) -> anyhow::Result<(Vec<u8>, Vec<u8>)> {
        let nonce_bytes = random_bytes::<24>();
        let nonce = XNonce::from_slice(&nonce_bytes);
        let ct = self
            .cipher
            .encrypt(nonce, plaintext.as_bytes())
            .map_err(|_| anyhow::anyhow!("encryption failed"))?;
        Ok((ct, nonce_bytes.to_vec()))
    }

    pub fn open(&self, ciphertext: &[u8], nonce: &[u8]) -> anyhow::Result<String> {
        if nonce.len() != 24 {
            anyhow::bail!("invalid nonce length");
        }
        let pt = self
            .cipher
            .decrypt(XNonce::from_slice(nonce), ciphertext)
            .map_err(|_| anyhow::anyhow!("decryption failed (wrong OPSPULSE_SECRET_KEY?)"))?;
        Ok(String::from_utf8(pt)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_roundtrip() {
        let h = hash_password("correct horse battery").unwrap();
        assert!(h.starts_with("$argon2id$"));
        assert!(verify_password("correct horse battery", &h));
        assert!(!verify_password("wrong", &h));
        assert!(!verify_password("x", "not a phc string"));
    }

    #[test]
    fn policy() {
        assert!(check_password_policy("short", "a").is_err());
        assert!(check_password_policy("administrator1", "administrator1").is_err());
        assert!(check_password_policy("lang-genug-passwort", "admin").is_ok());
    }

    #[test]
    fn secret_box_roundtrip() {
        let b = SecretBox::new([7u8; 32]);
        let (ct, n) = b.seal("geheim").unwrap();
        assert_eq!(b.open(&ct, &n).unwrap(), "geheim");
        let other = SecretBox::new([8u8; 32]);
        assert!(other.open(&ct, &n).is_err());
    }

    #[test]
    fn base62_and_tokens() {
        let s = random_base62(10);
        assert_eq!(s.len(), 10);
        assert!(s.chars().all(|c| c.is_ascii_alphanumeric()));
        assert_eq!(random_token().len(), 43);
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
    }
}
