//! Web Push in pure Rust: message encryption (RFC 8291, `aes128gcm` from
//! RFC 8188) and VAPID authentication (RFC 8292). Replaces the `web-push`
//! npm package, with the same defaults (4-week TTL, 12-hour VAPID tokens).

use aes_gcm::{Aes128Gcm, KeyInit, Nonce, aead::Aead};
use anyhow::{Context, anyhow};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use hkdf::Hkdf;
use p256::{
    PublicKey, SecretKey,
    ecdh::diffie_hellman,
    ecdsa::{Signature, SigningKey, signature::Signer},
    elliptic_curve::sec1::ToEncodedPoint,
};
use serde_json::json;
use sha2::Sha256;
use std::time::Duration;

const TTL_SECS: u32 = 4 * 7 * 24 * 60 * 60;
const VAPID_EXPIRY_SECS: i64 = 12 * 60 * 60;
const RECORD_SIZE: u32 = 4096;

pub enum PushOutcome {
    Delivered,
    /// 404/410: the subscription is gone and should be deleted
    Expired,
}

/// Decodes base64url with or without padding
fn b64(s: &str) -> anyhow::Result<Vec<u8>> {
    B64.decode(s.trim_end_matches('='))
        .context("invalid base64url")
}

fn hkdf_expand(prk_salt: &[u8], ikm: &[u8], info: &[u8], len: usize) -> Vec<u8> {
    let mut out = vec![0u8; len];
    Hkdf::<Sha256>::new(Some(prk_salt), ikm)
        .expand(info, &mut out)
        .expect("valid HKDF length");
    out
}

/// Encrypts `plaintext` for a subscription. `as_secret` and `salt` are
/// random per message; they're parameters so the RFC test vector can be checked.
fn encrypt(
    ua_public: &[u8],
    auth_secret: &[u8],
    plaintext: &[u8],
    as_secret: &SecretKey,
    salt: &[u8; 16],
) -> anyhow::Result<Vec<u8>> {
    let ua_key =
        PublicKey::from_sec1_bytes(ua_public).map_err(|_| anyhow!("invalid p256dh key"))?;
    let as_public = as_secret.public_key().to_encoded_point(false);
    let ecdh = diffie_hellman(as_secret.to_nonzero_scalar(), ua_key.as_affine());

    // IKM = HKDF(auth_secret, ecdh_secret, "WebPush: info" || 0 || ua_public || as_public)
    let mut key_info = b"WebPush: info\0".to_vec();
    key_info.extend_from_slice(ua_public);
    key_info.extend_from_slice(as_public.as_bytes());
    let ikm = hkdf_expand(auth_secret, ecdh.raw_secret_bytes(), &key_info, 32);

    let cek = hkdf_expand(salt, &ikm, b"Content-Encoding: aes128gcm\0", 16);
    let nonce = hkdf_expand(salt, &ikm, b"Content-Encoding: nonce\0", 12);

    // Single record: plaintext followed by the 0x02 last-record delimiter
    let mut padded = plaintext.to_vec();
    padded.push(2);
    let cipher = Aes128Gcm::new_from_slice(&cek).expect("16-byte key");
    let ciphertext = cipher
        .encrypt(Nonce::from_slice(&nonce), padded.as_slice())
        .map_err(|_| anyhow!("encryption failed"))?;

    // Header: salt(16) || record size(4) || key id length(1) || key id (as_public)
    let mut body = salt.to_vec();
    body.extend_from_slice(&RECORD_SIZE.to_be_bytes());
    body.push(as_public.as_bytes().len() as u8);
    body.extend_from_slice(as_public.as_bytes());
    body.extend_from_slice(&ciphertext);
    Ok(body)
}

fn random_secret() -> SecretKey {
    loop {
        if let Ok(key) = SecretKey::from_slice(&rand::random::<[u8; 32]>()) {
            return key;
        }
    }
}

/// `Authorization: vapid t=<ES256 JWT>, k=<public key>` for the push service's origin
fn vapid_header(
    endpoint: &str,
    subject: &str,
    public_key: &str,
    private_key: &str,
) -> anyhow::Result<String> {
    let url = url::Url::parse(endpoint)?;
    let audience = url.origin().ascii_serialization();
    let header = B64.encode(json!({ "typ": "JWT", "alg": "ES256" }).to_string());
    let claims = B64.encode(
        json!({ "aud": audience, "exp": chrono::Utc::now().timestamp() + VAPID_EXPIRY_SECS, "sub": subject }).to_string(),
    );
    let signing_input = format!("{header}.{claims}");
    let key = SigningKey::from_slice(&b64(private_key)?)
        .map_err(|_| anyhow!("invalid VAPID private key"))?;
    let signature: Signature = key.sign(signing_input.as_bytes());
    Ok(format!(
        "vapid t={signing_input}.{}, k={public_key}",
        B64.encode(signature.to_bytes())
    ))
}

pub struct Vapid<'a> {
    pub subject: &'a str,
    pub public_key: &'a str,
    pub private_key: &'a str,
}

pub async fn send(
    http: &reqwest::Client,
    vapid: &Vapid<'_>,
    endpoint: &str,
    p256dh: &str,
    auth: &str,
    payload: &[u8],
) -> anyhow::Result<PushOutcome> {
    let mut salt = [0u8; 16];
    salt.copy_from_slice(&rand::random::<[u8; 16]>());
    let body = encrypt(&b64(p256dh)?, &b64(auth)?, payload, &random_secret(), &salt)?;

    let res = http
        .post(endpoint)
        .header("TTL", TTL_SECS.to_string())
        .header("Urgency", "normal")
        .header("Content-Encoding", "aes128gcm")
        .header("Content-Type", "application/octet-stream")
        .header(
            "Authorization",
            vapid_header(endpoint, vapid.subject, vapid.public_key, vapid.private_key)?,
        )
        .timeout(Duration::from_secs(30))
        .body(body)
        .send()
        .await?;

    match res.status().as_u16() {
        200..=299 => Ok(PushOutcome::Delivered),
        404 | 410 => Ok(PushOutcome::Expired),
        status => Err(anyhow!(
            "push service returned {status}: {}",
            res.text().await.unwrap_or_default()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::{VerifyingKey, signature::Verifier};

    /// RFC 8291 §5 example — also reproduced with the `http_ece` npm package
    /// the Node backend used
    #[test]
    fn matches_rfc8291_vector() {
        let as_secret =
            SecretKey::from_slice(&b64("yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw").unwrap())
                .unwrap();
        let mut salt = [0u8; 16];
        salt.copy_from_slice(&b64("DGv6ra1nlYgDCS1FRnbzlw").unwrap());
        let body = encrypt(
            &b64("BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4").unwrap(),
            &b64("BTBZMqHH6r4Tts7J_aSIgg").unwrap(),
            b"When I grow up, I want to be a watermelon",
            &as_secret,
            &salt,
        )
        .unwrap();
        assert_eq!(
            B64.encode(body),
            "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN"
        );
    }

    #[test]
    fn vapid_jwt_is_verifiable() {
        let secret = random_secret();
        let private = B64.encode(secret.to_bytes());
        let public = B64.encode(secret.public_key().to_encoded_point(false).as_bytes());
        let header = vapid_header(
            "https://fcm.googleapis.com/fcm/send/abc",
            "mailto:a@b.c",
            &public,
            &private,
        )
        .unwrap();

        let jwt = header
            .strip_prefix("vapid t=")
            .unwrap()
            .split(", k=")
            .next()
            .unwrap();
        let parts: Vec<&str> = jwt.split('.').collect();
        let claims: serde_json::Value = serde_json::from_slice(&b64(parts[1]).unwrap()).unwrap();
        assert_eq!(claims["aud"], "https://fcm.googleapis.com");
        assert_eq!(claims["sub"], "mailto:a@b.c");

        let sig = Signature::from_slice(&b64(parts[2]).unwrap()).unwrap();
        let verifying = VerifyingKey::from(secret.public_key());
        assert!(
            verifying
                .verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &sig)
                .is_ok()
        );
    }
}
