//! Upload builds to a release server instead of a GitHub release.
//!
//! Each file is PUT to `<base>/<version>/<file name>/` with the same auth header the
//! manifest endpoint takes. The server stores it and answers `{"url": "..."}`: the
//! link the manifest carries. For Gilroy Digital the base is
//! `https://backend.gilroy.digital/api/apps/<slug>/file`, which keeps builds in a
//! private Backblaze bucket and hands out short-lived download links.

use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use serde::Deserialize;
use std::error::Error;
use std::fs;
use std::path::Path;

/// Path segments: everything but unreserved characters is encoded (spaces in product names).
const SEGMENT: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'~');

pub struct UrlStore {
    pub base_url: String,
    pub auth_header: String,
}

#[derive(Deserialize)]
struct UploadResponse {
    url: String,
}

impl UrlStore {
    pub fn file_url(&self, version: &str, file_name: &str) -> String {
        format!(
            "{}/{}/{}/",
            self.base_url.trim_end_matches('/'),
            utf8_percent_encode(version, SEGMENT),
            utf8_percent_encode(file_name, SEGMENT)
        )
    }

    /// Uploads one file and returns the download link the manifest should carry.
    pub async fn upload(&self, path: &Path, version: &str) -> Result<String, Box<dyn Error>> {
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("Release file has no usable name")?;
        let url = self.file_url(version, file_name);
        let contents = fs::read(path)?;
        println!("  Uploading: {} ({} bytes)", url, contents.len());

        let mut request = reqwest::Client::new()
            .put(&url)
            .header("Content-Type", "application/octet-stream")
            .body(contents);
        if !self.auth_header.trim().is_empty() {
            request = request.header("Authorization", self.auth_header.trim());
        }
        let response = request.send().await?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(format!("Upload failed (HTTP {}): {}", status, body).into());
        }
        let uploaded: UploadResponse = response.json().await?;
        Ok(uploaded.url)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_url_is_base_version_name_with_spaces_encoded() {
        let store = UrlStore {
            base_url: "https://backend.gilroy.digital/api/apps/involve-desk/file/".into(),
            auth_header: String::new(),
        };
        assert_eq!(
            store.file_url("0.2.0", "Involve Desk-darwin-aarch64.app.tar.gz"),
            "https://backend.gilroy.digital/api/apps/involve-desk/file/0.2.0/Involve%20Desk-darwin-aarch64.app.tar.gz/"
        );
    }
}
