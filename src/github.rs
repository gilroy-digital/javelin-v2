use reqwest::header::USER_AGENT;
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::error::Error;
use std::fs::File;
use std::io::Read;
use std::path::Path;

#[derive(Debug, Serialize, Deserialize)]
pub struct Asset {
    pub id: u64,
    pub name: String,
    url: String,
    browser_download_url: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Release {
    pub id: u64,
    pub name: String,
    pub upload_url: String,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

pub async fn get_or_create_release(
    github_user_repo: &str,
    new_version: &str,
    release_notes: &str,
    github_pat: &str,
    force: bool,
) -> Result<Release, Box<dyn Error>> {
    let client = reqwest::Client::new();
    let url = format!(
        "https://api.github.com/repos/{}/releases/tags/{}",
        github_user_repo, new_version
    );

    println!("  Checking for existing release at tag: {}", new_version);

    let response = client
        .get(&url)
        .header(USER_AGENT, "javelin-v2")
        .bearer_auth(github_pat)
        .send()
        .await;

    match response {
        Ok(resp) => match resp.status() {
            StatusCode::OK => {
                let release = resp.json::<Release>().await?;
                println!(
                    "  Found existing release '{}' with {} asset(s)",
                    release.name,
                    release.assets.len()
                );

                if force && !release.assets.is_empty() {
                    println!("  Force mode: removing {} existing asset(s)...", release.assets.len());
                    for asset in &release.assets {
                        println!("    Deleting asset: {} (id: {})", asset.name, asset.id);
                        delete_release_asset(github_user_repo, asset.id, github_pat).await?;
                    }
                    println!("  All existing assets removed");
                }

                Ok(release)
            }
            StatusCode::NOT_FOUND => {
                println!("  No existing release found. Creating new release...");
                create_github_release(github_user_repo, new_version, release_notes, github_pat)
                    .await
            }
            _ => Err(format!("  Error fetching release: HTTP {}", resp.status()).into()),
        },
        Err(e) => {
            println!("  Error fetching release ({}). Creating new...", e);
            create_github_release(github_user_repo, new_version, release_notes, github_pat).await
        }
    }
}

pub async fn create_github_release(
    repo: &str,
    tag: &str,
    release_notes: &str,
    token: &str,
) -> Result<Release, Box<dyn Error>> {
    let client = reqwest::Client::new();
    let url = format!("https://api.github.com/repos/{}/releases", repo);

    println!("  Creating release: {}", tag);

    let response = client
        .post(&url)
        .header(USER_AGENT, "javelin-v2")
        .bearer_auth(token)
        .json(&json!({
            "tag_name": tag,
            "name": tag,
            "body": release_notes,
            "draft": false,
            "prerelease": false,
        }))
        .send()
        .await?;

    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(format!(
            "Failed to create release (HTTP {}): {}\nURL: {}",
            status, body, url
        )
        .into());
    }

    let release = response.json::<Release>().await?;
    Ok(release)
}

pub async fn delete_release_asset(
    repo: &str,
    asset_id: u64,
    token: &str,
) -> Result<(), Box<dyn Error>> {
    let client = reqwest::Client::new();
    let url = format!(
        "https://api.github.com/repos/{}/releases/assets/{}",
        repo, asset_id
    );

    let response = client
        .delete(&url)
        .header(USER_AGENT, "javelin-v2")
        .bearer_auth(token)
        .send()
        .await?;

    if !response.status().is_success() && response.status() != StatusCode::NO_CONTENT {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(format!(
            "Failed to delete asset {} (HTTP {}): {}",
            asset_id, status, body
        )
        .into());
    }

    Ok(())
}

/// Force-aware release creation. If the release/tag already exists,
/// delete the existing release and tag, then retry.
pub async fn force_create_release(
    github_user_repo: &str,
    new_version: &str,
    release_notes: &str,
    github_pat: &str,
) -> Result<Release, Box<dyn Error>> {
    let client = reqwest::Client::new();

    // First try to get the existing release
    let url = format!(
        "https://api.github.com/repos/{}/releases/tags/{}",
        github_user_repo, new_version
    );

    let response = client
        .get(&url)
        .header(USER_AGENT, "javelin-v2")
        .bearer_auth(github_pat)
        .send()
        .await;

    if let Ok(resp) = response {
        if resp.status() == StatusCode::OK {
            let existing: Release = resp.json().await?;
            println!("  Force mode: deleting existing release '{}'...", existing.name);

            // Delete all assets first
            for asset in &existing.assets {
                println!("    Deleting asset: {}", asset.name);
                delete_release_asset(github_user_repo, asset.id, github_pat).await?;
            }

            // Delete the release
            let del_url = format!(
                "https://api.github.com/repos/{}/releases/{}",
                github_user_repo, existing.id
            );
            client
                .delete(&del_url)
                .header(USER_AGENT, "javelin-v2")
                .bearer_auth(github_pat)
                .send()
                .await?;
            println!("  Existing release deleted");

            // Delete the git tag
            let tag_url = format!(
                "https://api.github.com/repos/{}/git/refs/tags/{}",
                github_user_repo, new_version
            );
            let tag_resp = client
                .delete(&tag_url)
                .header(USER_AGENT, "javelin-v2")
                .bearer_auth(github_pat)
                .send()
                .await;
            match tag_resp {
                Ok(r) if r.status().is_success() || r.status() == StatusCode::NO_CONTENT => {
                    println!("  Git tag '{}' deleted", new_version);
                }
                _ => {
                    println!("  Git tag '{}' not found or already deleted", new_version);
                }
            }
        }
    }

    // Now create fresh
    create_github_release(github_user_repo, new_version, release_notes, github_pat).await
}

pub async fn upload_release_asset(
    upload_url: &str,
    filename: &Path,
    token: &str,
) -> Result<String, Box<dyn Error>> {
    let client = reqwest::Client::new();
    let url = upload_url.replace(
        "{?name,label}",
        &format!("?name={}", filename.file_name().unwrap().to_str().unwrap()),
    );

    let mut file = File::open(filename)?;
    let mut contents = Vec::new();
    file.read_to_end(&mut contents)?;

    println!(
        "  Uploading: {} ({} bytes)",
        filename.display(),
        contents.len()
    );

    let response = client
        .post(url)
        .header("Content-Type", "application/octet-stream")
        .header("Authorization", format!("token {}", token))
        .body(contents)
        .send()
        .await?;

    if response.status().is_success() {
        let asset: Asset = response.json().await?;
        println!("  Asset uploaded: {}", asset.browser_download_url);
        Ok(asset.browser_download_url)
    } else {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        Err(format!(
            "Failed to upload asset (HTTP {}): {}",
            status, body
        )
        .into())
    }
}
