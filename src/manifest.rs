use reqwest::header::USER_AGENT;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::error::Error;

use crate::config::update_tauri_config_endpoint;

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ManifestContent {
    pub version: String,
    pub notes: String,
    pub pub_date: String,
    pub platforms: HashMap<String, PlatformDetail>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct PlatformDetail {
    pub signature: String,
    pub url: String,
    /// Direct download URL for the installer (DMG, exe, deb).
    /// Not used by the Tauri updater — extra fields are ignored.
    /// Useful for custom backends that serve a download page alongside updates.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installer_url: Option<String>,
}

/// Where the update manifest gets published.
#[derive(Debug, Clone)]
pub enum ManifestBackend {
    /// GitHub Gist - the original approach. Stores manifest as a gist file.
    Gist {
        gist_id: String,
        github_username: String,
        github_pat: String,
    },
    /// Custom HTTP endpoint. Javelin will PUT the manifest JSON to this URL.
    /// The URL can contain `{platform}` which will be replaced with the platform key.
    /// e.g. "https://releases.example.com/myapp/{platform}/manifest.json"
    Custom {
        endpoint: String,
        /// Optional auth header value (e.g. "Bearer <token>" or "Basic <base64>").
        /// If empty, no Authorization header is sent.
        auth_header: String,
    },
}

impl ManifestBackend {
    /// Create a placeholder manifest on first run (only relevant for Gist mode).
    /// For custom endpoints, this is a no-op since the user manages the endpoint.
    pub async fn init_if_needed(
        &mut self,
        github_repo: &str,
        platform_key: &str,
        current_version: &str,
        tauri_config_path: &str,
    ) -> Result<(), Box<dyn Error>> {
        match self {
            ManifestBackend::Gist {
                gist_id,
                github_username,
                github_pat,
            } => {
                if !gist_id.trim().is_empty() {
                    return Ok(());
                }

                println!("\nGist ID is empty. Creating placeholder gist...");
                let content = ManifestContent {
                    version: current_version.to_string(),
                    notes: "draft".to_string(),
                    pub_date: "".to_string(),
                    platforms: {
                        let mut p = HashMap::new();
                        p.insert(
                            platform_key.to_string(),
                            PlatformDetail {
                                signature: "".to_string(),
                                url: "".to_string(),
                                installer_url: None,
                            },
                        );
                        p
                    },
                };

                let new_gist_id = create_gist(
                    github_repo,
                    github_username,
                    github_pat,
                    &content,
                    platform_key,
                    tauri_config_path,
                )
                .await?;

                println!("Gist created: {}", new_gist_id);
                *gist_id = new_gist_id;
                Ok(())
            }
            ManifestBackend::Custom { endpoint, .. } => {
                // For custom endpoints, just set the updater endpoint in Tauri config
                let resolved = endpoint.replace("{platform}", platform_key);
                update_tauri_config_endpoint(tauri_config_path, &resolved)?;
                println!("Custom manifest endpoint configured: {}", resolved);
                Ok(())
            }
        }
    }

    /// Publish the manifest with updated platform details.
    /// Returns the final manifest content so it can be saved locally.
    pub async fn publish(
        &self,
        github_repo: &str,
        platform_key: &str,
        new_version: &str,
        new_notes: &str,
        new_pub_date: &str,
        new_platform_detail: PlatformDetail,
    ) -> Result<ManifestContent, Box<dyn Error>> {
        match self {
            ManifestBackend::Gist {
                gist_id,
                github_pat,
                ..
            } => {
                fetch_and_update_gist(
                    github_repo,
                    github_pat,
                    gist_id,
                    new_version,
                    new_notes,
                    new_pub_date,
                    platform_key,
                    new_platform_detail,
                )
                .await
            }
            ManifestBackend::Custom {
                endpoint,
                auth_header,
            } => {
                publish_to_custom_endpoint(
                    endpoint,
                    auth_header,
                    platform_key,
                    new_version,
                    new_notes,
                    new_pub_date,
                    new_platform_detail,
                )
                .await
            }
        }
    }

    /// Returns the gist_id if in Gist mode (for saving back to config).
    pub fn gist_id(&self) -> Option<&str> {
        match self {
            ManifestBackend::Gist { gist_id, .. } => Some(gist_id),
            ManifestBackend::Custom { .. } => None,
        }
    }

    pub fn summary(&self) -> String {
        match self {
            ManifestBackend::Gist { gist_id, .. } => format!("Gist ({})", gist_id),
            ManifestBackend::Custom { endpoint, .. } => format!("Custom ({})", endpoint),
        }
    }
}

// --- Gist implementation ---

async fn create_gist(
    github_repo: &str,
    github_username: &str,
    token: &str,
    content: &ManifestContent,
    platform_key: &str,
    tauri_config_path: &str,
) -> Result<String, Box<dyn Error>> {
    let client = reqwest::Client::new();

    let gist_file_content = serde_json::to_string_pretty(content)?;
    let description = format!("{}-javelin-{}", github_repo, platform_key);
    let filename = format!("{}-javelin-{}-manifest.json", github_repo, platform_key);

    println!("Creating gist: {}", filename);

    let payload = json!({
        "description": description,
        "public": false,
        "files": {
            filename: {
                "content": gist_file_content
            }
        }
    });

    let response = client
        .post("https://api.github.com/gists")
        .bearer_auth(token)
        .header(USER_AGENT, "javelin-v2")
        .json(&payload)
        .send()
        .await?
        .error_for_status()?;

    let gist_response: Value = response.json().await?;

    if let Some(gist_id) = gist_response["id"].as_str() {
        let gist_updater_endpoint = format!(
            "https://gist.github.com/{}/{}/raw",
            github_username, gist_id
        );
        update_tauri_config_endpoint(tauri_config_path, &gist_updater_endpoint)?;
        Ok(gist_id.to_string())
    } else {
        Err("Gist created but no ID returned".into())
    }
}

async fn fetch_and_update_gist(
    github_repo: &str,
    token: &str,
    gist_id: &str,
    new_version: &str,
    new_notes: &str,
    new_pub_date: &str,
    platform_key: &str,
    new_platform_detail: PlatformDetail,
) -> Result<ManifestContent, Box<dyn Error>> {
    let client = reqwest::Client::new();
    let gist_url = format!("https://api.github.com/gists/{}", gist_id);

    let response = client
        .get(&gist_url)
        .header(USER_AGENT, "javelin-v2")
        .bearer_auth(token)
        .send()
        .await?;

    if !response.status().is_success() {
        return Err(format!("Failed to fetch gist: HTTP {}", response.status()).into());
    }

    let mut gist: HashMap<String, Value> = response.json().await?;
    let filename = format!("{}-javelin-{}-manifest.json", github_repo, platform_key);

    if let Some(file) = gist
        .get_mut("files")
        .and_then(|f| f.as_object_mut())
        .and_then(|files| files.get_mut(&filename))
    {
        if let Some(content) = file.get("content").and_then(|c| c.as_str()) {
            let mut existing_content: ManifestContent = serde_json::from_str(content)?;

            existing_content.version = new_version.to_string();
            existing_content.notes = new_notes.to_string();
            existing_content.pub_date = new_pub_date.to_string();
            existing_content
                .platforms
                .insert(platform_key.to_string(), new_platform_detail);

            let updated_content = serde_json::to_string_pretty(&existing_content)?;

            let update_payload = json!({
                "files": {
                    filename: {
                        "content": updated_content
                    }
                }
            });

            let update_response = client
                .patch(&gist_url)
                .header(USER_AGENT, "javelin-v2")
                .bearer_auth(token)
                .json(&update_payload)
                .send()
                .await?;

            if !update_response.status().is_success() {
                return Err(
                    format!("Failed to update gist: HTTP {}", update_response.status()).into(),
                );
            }

            println!("  Gist updated successfully");
            Ok(existing_content)
        } else {
            Err("File content not found in gist".into())
        }
    } else {
        Err(format!("File '{}' not found in gist", filename).into())
    }
}

// --- Custom endpoint implementation ---

/// Publishes the manifest to a custom HTTP endpoint.
///
/// Behavior:
/// - First tries GET to fetch existing manifest and merge platform data
/// - Then PUTs the full manifest JSON
/// - The URL can contain `{platform}` which gets replaced with the platform key
///
/// The endpoint should accept:
/// - GET: returns the current manifest JSON (or 404 if none exists)
/// - PUT: accepts the full manifest JSON body
///
/// If the endpoint doesn't support GET (returns error), a fresh manifest is created.
async fn publish_to_custom_endpoint(
    endpoint: &str,
    auth_header: &str,
    platform_key: &str,
    new_version: &str,
    new_notes: &str,
    new_pub_date: &str,
    new_platform_detail: PlatformDetail,
) -> Result<ManifestContent, Box<dyn Error>> {
    let client = reqwest::Client::new();
    let url = endpoint.replace("{platform}", platform_key);

    println!("  Publishing manifest to: {}", url);

    // Try to fetch existing manifest to preserve other platforms' data
    let mut get_request = client
        .get(&url)
        .header(USER_AGENT, "javelin-v2");
    if !auth_header.is_empty() {
        get_request = get_request.header("Authorization", auth_header);
    }

    let existing_manifest = match get_request.send().await {
        Ok(resp) if resp.status().is_success() => {
            resp.json::<ManifestContent>().await.ok()
        }
        _ => None,
    };

    // Build the manifest, merging existing platform data if available
    let mut platforms = existing_manifest
        .map(|m| m.platforms)
        .unwrap_or_default();
    platforms.insert(platform_key.to_string(), new_platform_detail);

    let manifest = ManifestContent {
        version: new_version.to_string(),
        notes: new_notes.to_string(),
        pub_date: new_pub_date.to_string(),
        platforms,
    };

    let manifest_json = serde_json::to_string_pretty(&manifest)?;

    // PUT the manifest
    let mut put_request = client
        .put(&url)
        .header(USER_AGENT, "javelin-v2")
        .header("Content-Type", "application/json")
        .body(manifest_json);
    if !auth_header.is_empty() {
        put_request = put_request.header("Authorization", auth_header);
    }

    let response = put_request.send().await?;

    if !response.status().is_success() {
        // Fallback: try POST if PUT isn't supported
        let manifest_json = serde_json::to_string_pretty(&manifest)?;
        let mut post_request = client
            .post(&url)
            .header(USER_AGENT, "javelin-v2")
            .header("Content-Type", "application/json")
            .body(manifest_json);
        if !auth_header.is_empty() {
            post_request = post_request.header("Authorization", auth_header);
        }

        let post_response = post_request.send().await?;

        if !post_response.status().is_success() {
            return Err(format!(
                "Failed to publish manifest: PUT returned HTTP {}, POST returned HTTP {}",
                response.status(),
                post_response.status()
            )
            .into());
        }
    }

    println!("  Manifest published successfully");
    Ok(manifest)
}
