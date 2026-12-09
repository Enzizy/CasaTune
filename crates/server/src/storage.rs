//! Object storage (S3 API; SeaweedFS in the Docker setup).
//!
//! Browsers upload recording chunks and download finished files straight from
//! storage with short-lived presigned URLs signed for the PUBLIC endpoint
//! (`S3_PUBLIC_ENDPOINT`, e.g. https://files.example.com). The server itself
//! talks to the INTERNAL endpoint (`S3_ENDPOINT`, e.g. http://storage:9000),
//! signing its own requests the same way, so no S3 SDK is needed.

use std::{path::Path, time::Duration};

use anyhow::{Context, Result, bail};
use rusty_s3::{Bucket, Credentials, S3Action, UrlStyle, actions::ListObjectsV2};
use tokio::io::AsyncWriteExt;
use url::Url;

const PUT_URL_TTL: Duration = Duration::from_secs(10 * 60);
const GET_URL_TTL: Duration = Duration::from_secs(10 * 60);
const INTERNAL_TTL: Duration = Duration::from_secs(60 * 60);

pub struct Storage {
    internal: Bucket,
    public: Bucket,
    creds: Credentials,
    http: reqwest::Client,
}

impl Storage {
    /// From `S3_*` env vars; `None` when storage isn't configured.
    pub fn from_env() -> Result<Option<Self>> {
        let var = |n: &str| {
            std::env::var(n)
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let (Some(endpoint), Some(bucket), Some(key), Some(secret)) = (
            var("S3_ENDPOINT"),
            var("S3_BUCKET"),
            var("S3_ACCESS_KEY_ID"),
            var("S3_SECRET_ACCESS_KEY"),
        ) else {
            return Ok(None);
        };
        let public = var("S3_PUBLIC_ENDPOINT").unwrap_or_else(|| endpoint.clone());
        let region = var("S3_REGION").unwrap_or_else(|| "us-east-1".into());
        let make = |url: &str| -> Result<Bucket> {
            Ok(Bucket::new(
                Url::parse(url).with_context(|| format!("bad storage url {url}"))?,
                UrlStyle::Path,
                bucket.clone(),
                region.clone(),
            )?)
        };
        Ok(Some(Self {
            internal: make(&endpoint)?,
            public: make(&public)?,
            creds: Credentials::new(key, secret),
            http: reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(10))
                .build()?,
        }))
    }

    /// Browser upload URL. Content type and exact size are signed in, so the
    /// upload must match what the server validated.
    pub fn presign_put(&self, key: &str, content_type: &str, size: u64) -> String {
        let mut action = self.public.put_object(Some(&self.creds), key);
        action
            .headers_mut()
            .insert("content-type", content_type.to_string());
        action
            .headers_mut()
            .insert("content-length", size.to_string());
        action.sign(PUT_URL_TTL).to_string()
    }

    /// Browser playback / download URL. With `download_name` the browser saves
    /// the file under that name instead of playing it.
    pub fn presign_get(&self, key: &str, download_name: Option<&str>) -> String {
        let mut action = self.public.get_object(Some(&self.creds), key);
        if let Some(name) = download_name {
            let safe: String = name
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || " .-_()".contains(c) {
                        c
                    } else {
                        '_'
                    }
                })
                .collect();
            action.query_mut().insert(
                "response-content-disposition",
                format!("attachment; filename=\"{safe}\""),
            );
        }
        action.sign(GET_URL_TTL).to_string()
    }

    /// A plain GET link that lasts `ttl` (avatars, shown for days).
    pub fn presign_get_for(&self, key: &str, ttl: Duration) -> String {
        self.public
            .get_object(Some(&self.creds), key)
            .sign(ttl)
            .to_string()
    }

    pub async fn exists(&self, key: &str) -> Result<bool> {
        let url = self
            .internal
            .head_object(Some(&self.creds), key)
            .sign(INTERNAL_TTL);
        let res = self.http.head(url).send().await?;
        match res.status().as_u16() {
            200 => Ok(true),
            404 => Ok(false),
            s => bail!("storage HEAD {key} returned {s}"),
        }
    }

    /// Download an object to a file. `Ok(false)` when it doesn't exist.
    pub async fn download_to(&self, key: &str, dest: &Path) -> Result<bool> {
        let url = self
            .internal
            .get_object(Some(&self.creds), key)
            .sign(INTERNAL_TTL);
        let mut res = self.http.get(url).send().await?;
        if res.status().as_u16() == 404 {
            return Ok(false);
        }
        if !res.status().is_success() {
            bail!("storage GET {key} returned {}", res.status());
        }
        let mut file = tokio::fs::File::create(dest).await?;
        while let Some(chunk) = res.chunk().await? {
            file.write_all(&chunk).await?;
        }
        file.flush().await?;
        Ok(true)
    }

    /// Append an object's bytes to an open file. `Ok(false)` when missing.
    pub async fn append_to(&self, key: &str, file: &mut tokio::fs::File) -> Result<bool> {
        let url = self
            .internal
            .get_object(Some(&self.creds), key)
            .sign(INTERNAL_TTL);
        let mut res = self.http.get(url).send().await?;
        if res.status().as_u16() == 404 {
            return Ok(false);
        }
        if !res.status().is_success() {
            bail!("storage GET {key} returned {}", res.status());
        }
        while let Some(chunk) = res.chunk().await? {
            file.write_all(&chunk).await?;
        }
        Ok(true)
    }

    /// First bytes of an object (to sniff container headers).
    pub async fn head_bytes(&self, key: &str, n: usize) -> Result<Option<Vec<u8>>> {
        let url = self
            .internal
            .get_object(Some(&self.creds), key)
            .sign(INTERNAL_TTL);
        let res = self
            .http
            .get(url)
            .header("range", format!("bytes=0-{}", n.saturating_sub(1)))
            .send()
            .await?;
        if res.status().as_u16() == 404 {
            return Ok(None);
        }
        if !res.status().is_success() {
            bail!("storage GET {key} returned {}", res.status());
        }
        Ok(Some(res.bytes().await?.to_vec()))
    }

    /// Upload a local file, streamed (masters can be several GB).
    pub async fn upload_file(&self, key: &str, path: &Path, content_type: &str) -> Result<u64> {
        let file = tokio::fs::File::open(path).await?;
        let size = file.metadata().await?.len();
        let url = self
            .internal
            .put_object(Some(&self.creds), key)
            .sign(INTERNAL_TTL);
        let body = reqwest::Body::wrap_stream(tokio_util::io::ReaderStream::new(file));
        let res = self
            .http
            .put(url)
            .header("content-type", content_type)
            .header("content-length", size)
            .body(body)
            .send()
            .await?;
        if !res.status().is_success() {
            bail!(
                "storage PUT {key} returned {}: {}",
                res.status(),
                res.text().await.unwrap_or_default()
            );
        }
        Ok(size)
    }

    pub async fn delete(&self, key: &str) -> Result<()> {
        let url = self
            .internal
            .delete_object(Some(&self.creds), key)
            .sign(INTERNAL_TTL);
        let res = self.http.delete(url).send().await?;
        if !res.status().is_success() && res.status().as_u16() != 404 {
            bail!("storage DELETE {key} returned {}", res.status());
        }
        Ok(())
    }

    /// Delete everything under a prefix (one recording session's files).
    pub async fn delete_prefix(&self, prefix: &str) -> Result<usize> {
        let mut deleted = 0;
        let mut token: Option<String> = None;
        for _ in 0..200 {
            let mut action = ListObjectsV2::new(&self.internal, Some(&self.creds));
            action.with_prefix(prefix);
            if let Some(t) = &token {
                action.with_continuation_token(t.clone());
            }
            let res = self.http.get(action.sign(INTERNAL_TTL)).send().await?;
            if !res.status().is_success() {
                bail!("storage LIST {prefix} returned {}", res.status());
            }
            let listed = ListObjectsV2::parse_response(&res.text().await?)
                .map_err(|e| anyhow::anyhow!("bad list response: {e}"))?;
            for obj in &listed.contents {
                self.delete(&obj.key).await?;
                deleted += 1;
            }
            match listed.next_continuation_token {
                Some(t) => token = Some(t),
                None => break,
            }
        }
        Ok(deleted)
    }
}
