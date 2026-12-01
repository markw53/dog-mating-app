//! Signed image uploads via Cloudinary's REST API (no official Rust SDK).

use anyhow::{Context, anyhow};
use bytes::Bytes;
use sha1::{Digest, Sha1};

use crate::config::CloudinaryConfig;

/// Uploads an image into `folder` and returns its `secure_url`
pub async fn upload(
    http: &reqwest::Client,
    cfg: &CloudinaryConfig,
    bytes: Bytes,
    folder: &str,
) -> anyhow::Result<String> {
    let timestamp = chrono::Utc::now().timestamp().to_string();
    // Signature: SHA-1 of the alphabetically sorted params plus the secret
    let to_sign = format!("folder={folder}&timestamp={timestamp}{}", cfg.api_secret);
    let signature = hex::encode(Sha1::digest(to_sign.as_bytes()));

    let form = reqwest::multipart::Form::new()
        .part(
            "file",
            reqwest::multipart::Part::stream(bytes).file_name("upload"),
        )
        .text("folder", folder.to_string())
        .text("timestamp", timestamp)
        .text("api_key", cfg.api_key.clone())
        .text("signature", signature);

    let url = format!(
        "https://api.cloudinary.com/v1_1/{}/image/upload",
        cfg.cloud_name
    );
    let res: serde_json::Value = http
        .post(url)
        .multipart(form)
        .send()
        .await?
        .json()
        .await
        .context("Cloudinary response")?;
    res["secure_url"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| {
            anyhow!(
                "Upload failed: {}",
                res["error"]["message"].as_str().unwrap_or("no secure_url")
            )
        })
}
