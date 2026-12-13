use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::error::Error;
use std::io::{self, Write};
use std::{fs, path::Path};

// --- Javelin config (javelin.conf.json) ---

#[derive(Deserialize, Serialize, Debug, Clone)]
pub struct JavelinConfig {
    pub github_username: String,
    pub github_repo: String,
    /// Separate repo for releases. If empty, falls back to github_repo.
    #[serde(default)]
    pub release_repo: String,
    pub github_pat: String,
    pub secret_key_location: String,
    pub secret_key_password: String,
    pub gist_id: String,
    /// Manifest mode: "gist" (default) or "custom"
    #[serde(default = "default_manifest_mode")]
    pub manifest_mode: String,
    /// Custom manifest endpoint URL. Can contain `{platform}` placeholder.
    /// e.g. "https://releases.example.com/myapp/manifest.json"
    #[serde(default)]
    pub manifest_endpoint: String,
    /// Optional auth header for custom manifest endpoint (e.g. "Bearer <token>")
    #[serde(default)]
    pub manifest_auth_header: String,
    #[serde(default)]
    pub apple_signing_identity: String,
    #[serde(default)]
    pub apple_id: String,
    #[serde(default)]
    pub apple_password: String,
    #[serde(default)]
    pub apple_team_id: String,
    /// Where builds are hosted: "github" (default, a GitHub release) or "url" (uploaded to
    /// `upload_base_url`, e.g. the Gilroy Digital backend, which keeps them in its own bucket)
    #[serde(default = "default_storage_mode")]
    pub storage_mode: String,
    /// url mode: each file is PUT to <upload_base_url>/<version>/<file name>/ with
    /// manifest_auth_header, e.g. https://backend.gilroy.digital/api/apps/<slug>/file
    #[serde(default)]
    pub upload_base_url: String,
}

fn default_storage_mode() -> String {
    "github".to_string()
}

fn default_manifest_mode() -> String {
    "gist".to_string()
}

pub fn create_default_config_if_not_exists(config_path: &str) -> Result<(), io::Error> {
    if Path::new(config_path).exists() {
        println!("Config file found");
        return Ok(());
    }

    let default_config = serde_json::json!({
        "gist_id": "",
        "github_pat": "",
        "github_repo": "",
        "github_username": "",
        "release_repo": "",
        "secret_key_location": "",
        "secret_key_password": "",
        "manifest_mode": "gist",
        "manifest_endpoint": "",
        "manifest_auth_header": "",
        "apple_signing_identity": "",
        "apple_id": "",
        "apple_password": "",
        "apple_team_id": "",
        "storage_mode": "github",
        "upload_base_url": ""
    });

    let mut file = fs::File::create(config_path)?;
    file.write_all(serde_json::to_string_pretty(&default_config).unwrap().as_bytes())?;
    println!("Config file created at {}", config_path);

    // Offer to add config to .gitignore on first run
    ensure_gitignore(config_path)?;

    Ok(())
}

/// Check if the config file is listed in .gitignore and offer to add it.
fn ensure_gitignore(config_path: &str) -> Result<(), io::Error> {
    let gitignore_path = Path::new(".gitignore");
    let already_ignored = if gitignore_path.exists() {
        let contents = fs::read_to_string(gitignore_path)?;
        contents.lines().any(|line| line.trim() == config_path)
    } else {
        false
    };

    if already_ignored {
        return Ok(());
    }

    print!(
        "\n  javelin.conf.json contains secrets (GitHub PAT, signing keys).\n  \
         Add it to .gitignore? [Y/n]: "
    );
    io::stdout().flush()?;

    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    let answer = answer.trim().to_lowercase();

    if answer.is_empty() || answer == "y" || answer == "yes" {
        let mut gitignore = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(gitignore_path)?;

        // Add a newline before the entry if the file exists and doesn't end with one
        if gitignore_path.exists() {
            let contents = fs::read_to_string(gitignore_path)?;
            if !contents.is_empty() && !contents.ends_with('\n') {
                writeln!(gitignore)?;
            }
        }

        writeln!(gitignore, "{}", config_path)?;
        println!("  Added {} to .gitignore", config_path);
    }

    Ok(())
}

pub fn read_config(path: &str) -> Result<JavelinConfig, Box<dyn Error>> {
    let config_str = fs::read_to_string(path)?;
    let config: JavelinConfig = serde_json::from_str(&config_str)?;
    Ok(config)
}

pub fn update_entry_in_config(
    config_path: &str,
    key: &str,
    new_value: &str,
) -> Result<(), Box<dyn Error>> {
    let config_contents = fs::read_to_string(config_path)?;
    let mut config: Value = serde_json::from_str(&config_contents)?;

    if let Some(obj) = config.as_object_mut() {
        obj.insert(key.to_string(), Value::String(new_value.to_string()));
    } else {
        return Err("Config file is not a JSON object".into());
    }

    fs::write(config_path, serde_json::to_string_pretty(&config)?)?;
    Ok(())
}

/// Prompt the user for a value if it's empty. Returns the (possibly updated) value.
pub fn read_value(prompt: &str, value: &mut String) {
    if value.trim().is_empty() {
        print!("{} is empty, enter {}: ", prompt, prompt);
        io::stdout().flush().unwrap();
        io::stdin().read_line(value).expect("Failed to read input");
    }
    *value = value.trim().to_string();
}

/// Prompt the user for a value only if it's empty, but don't require it (optional field).
pub fn read_value_optional(prompt: &str, value: &mut String) {
    if value.trim().is_empty() {
        print!("{} (optional, press Enter to skip): ", prompt);
        io::stdout().flush().unwrap();
        io::stdin().read_line(value).expect("Failed to read input");
    }
    *value = value.trim().to_string();
}

// --- Tauri v2 config parsing (uses dynamic Value to support both v1 and v2) ---

/// Read the version from Tauri v2 config (top-level `version` field).
pub fn get_version_from_tauri_config(path: &str) -> Result<String, Box<dyn Error>> {
    let content = fs::read_to_string(path)?;
    let json: Value = serde_json::from_str(&content)?;

    // Tauri v2: version is top-level
    if let Some(version) = json.get("version").and_then(|v| v.as_str()) {
        return Ok(version.to_string());
    }

    // Fallback: Tauri v1 style (package.version)
    if let Some(version) = json
        .get("package")
        .and_then(|p| p.get("version"))
        .and_then(|v| v.as_str())
    {
        return Ok(version.to_string());
    }

    Err("Version not found in Tauri config (checked both v2 top-level and v1 package.version)".into())
}

/// Get the product name from Tauri config.
pub fn get_product_name(path: &str) -> Result<String, Box<dyn Error>> {
    let content = fs::read_to_string(path)?;
    let json: Value = serde_json::from_str(&content)?;

    // Tauri v2: productName at top-level
    if let Some(name) = json.get("productName").and_then(|v| v.as_str()) {
        return Ok(name.to_string());
    }

    // Fallback: Tauri v1 style
    if let Some(name) = json
        .get("package")
        .and_then(|p| p.get("productName"))
        .and_then(|v| v.as_str())
    {
        return Ok(name.to_string());
    }

    Err("productName not found in Tauri config".into())
}

/// Update the version in the Tauri config file.
pub fn update_version_in_tauri_config(
    path: &str,
    new_version: &str,
) -> Result<(), Box<dyn Error>> {
    let content = fs::read_to_string(path)?;
    let mut json: Value = serde_json::from_str(&content)?;

    // Tauri v2: top-level version
    if json.get("version").is_some() {
        json["version"] = Value::String(new_version.to_string());
    }
    // Fallback: Tauri v1 style
    else if json.get("package").and_then(|p| p.get("version")).is_some() {
        json["package"]["version"] = Value::String(new_version.to_string());
    } else {
        return Err("Cannot find version field to update".into());
    }

    fs::write(path, serde_json::to_string_pretty(&json)?)?;
    Ok(())
}

/// Reset the version back to the original on failure.
pub fn reset_version_in_config(path: &str, original_version: &str) -> Result<(), Box<dyn Error>> {
    update_version_in_tauri_config(path, original_version)
}

/// Update the version in a Cargo.toml file.
/// Replaces the first `version = "..."` line found under [package].
pub fn update_version_in_cargo_toml(
    path: &str,
    new_version: &str,
) -> Result<(), Box<dyn Error>> {
    let content = fs::read_to_string(path)?;
    let mut result = String::new();
    let mut replaced = false;
    let mut in_package = false;

    for line in content.lines() {
        if line.trim() == "[package]" {
            in_package = true;
        } else if line.trim().starts_with('[') {
            in_package = false;
        }

        if in_package && !replaced && line.trim().starts_with("version") {
            if let Some(eq_pos) = line.find('=') {
                let prefix = &line[..=eq_pos];
                result.push_str(&format!("{} \"{}\"", prefix, new_version));
                replaced = true;
                result.push('\n');
                continue;
            }
        }
        result.push_str(line);
        result.push('\n');
    }

    if !replaced {
        return Err(format!("No version field found in [package] section of {}", path).into());
    }

    // Preserve original file ending (no trailing newline if original didn't have one)
    if !content.ends_with('\n') {
        result.pop();
    }

    fs::write(path, result)?;
    Ok(())
}

/// Reset the version in Cargo.toml back to the original on failure.
pub fn reset_version_in_cargo_toml(path: &str, original_version: &str) -> Result<(), Box<dyn Error>> {
    update_version_in_cargo_toml(path, original_version)
}

// --- package.json ---

/// Update the top-level `version` in package.json, leaving the rest of the
/// file exactly as it was. Edited line by line rather than reserialized, so a
/// release diff stays one line instead of reformatting whatever npm wrote.
/// Only the outermost `version` is touched: dependencies have one too.
pub fn update_version_in_package_json(
    path: &str,
    new_version: &str,
) -> Result<(), Box<dyn Error>> {
    let content = fs::read_to_string(path)?;
    let mut result = String::new();
    let mut replaced = false;
    let mut depth = 0i32;

    for line in content.lines() {
        let at_top_level = depth == 1;
        for c in line.chars() {
            match c {
                '{' | '[' => depth += 1,
                '}' | ']' => depth -= 1,
                _ => {}
            }
        }

        if at_top_level && !replaced {
            let trimmed = line.trim_start();
            if trimmed.starts_with("\"version\"") {
                if let Some(colon) = line.find(':') {
                    let comma = if line.trim_end().ends_with(',') { "," } else { "" };
                    result.push_str(&format!(
                        "{} \"{}\"{}\n",
                        &line[..colon + 1].trim_end_matches(' '),
                        new_version,
                        comma
                    ));
                    replaced = true;
                    continue;
                }
            }
        }

        result.push_str(line);
        result.push('\n');
    }

    if !replaced {
        return Err(format!("No top-level version field in {}", path).into());
    }

    // package.json files end with a newline; `lines()` dropped it above.
    fs::write(path, result)?;
    Ok(())
}

/// Reset package.json back to the original version on failure.
pub fn reset_version_in_package_json(
    path: &str,
    original_version: &str,
) -> Result<(), Box<dyn Error>> {
    update_version_in_package_json(path, original_version)
}

/// Update the updater endpoint in the Tauri config.
/// Tauri v2: plugins.updater.endpoints
/// Tauri v1: tauri.updater.endpoints
pub fn update_tauri_config_endpoint(
    config_path: &str,
    new_endpoint: &str,
) -> Result<(), Box<dyn Error>> {
    let content = fs::read_to_string(config_path)?;
    let mut config: Value = serde_json::from_str(&content)?;

    // Try Tauri v2 plugin style first
    if config.get("plugins").is_some() {
        if config["plugins"].get("updater").is_none() {
            config["plugins"]["updater"] = serde_json::json!({});
        }
        config["plugins"]["updater"]["endpoints"] = serde_json::json!([new_endpoint]);
    }
    // Tauri v1 fallback
    else if let Some(updater) = config
        .get_mut("tauri")
        .and_then(|t| t.get_mut("updater"))
        .and_then(|u| u.as_object_mut())
    {
        updater.insert(
            "endpoints".to_string(),
            serde_json::json!([new_endpoint]),
        );
    } else {
        // Create the v2 structure
        if config.get("plugins").is_none() {
            config["plugins"] = serde_json::json!({});
        }
        config["plugins"]["updater"] = serde_json::json!({
            "endpoints": [new_endpoint]
        });
    }

    fs::write(config_path, serde_json::to_string_pretty(&config)?)?;
    Ok(())
}

/// Ensure the Tauri config has the correct bundle targets for javelin.
/// Sets `bundle.targets` to ["app", "updater"] so Tauri skips DMG/NSIS bundling
/// (javelin handles DMG creation separately to avoid bundle_dmg.sh hangs).
pub fn ensure_tauri_bundle_targets(config_path: &str) -> Result<Vec<String>, Box<dyn Error>> {
    let content = fs::read_to_string(config_path)?;
    let mut config: Value = serde_json::from_str(&content)?;
    let mut changes: Vec<String> = Vec::new();

    // Ensure bundle.targets = ["app"] — this builds the .app and the updater .tar.gz/.sig.
    // DMG is excluded because javelin creates it separately (Tauri's bundle_dmg.sh hangs).
    // Valid Tauri v2 targets: app, dmg, deb, rpm, appimage, msi, nsis, all
    let desired_targets = serde_json::json!(["app"]);

    if config.get("bundle").is_none() {
        config["bundle"] = serde_json::json!({});
    }

    let current_targets = config["bundle"].get("targets");
    let needs_update = match current_targets {
        Some(t) => *t != desired_targets,
        None => true,
    };

    if needs_update {
        let old = current_targets
            .map(|t| t.to_string())
            .unwrap_or_else(|| "not set".to_string());
        config["bundle"]["targets"] = desired_targets;
        changes.push(format!("bundle.targets: {} -> [\"app\"]", old));
    }

    if !changes.is_empty() {
        fs::write(config_path, serde_json::to_string_pretty(&config)?)?;
    }

    Ok(changes)
}

// --- Version management ---

#[derive(Debug)]
pub enum UpdateType {
    Major,
    Minor,
    Patch,
    Current,
}

pub fn bump_version(current_version: &str, update_type: &UpdateType) -> Result<String, &'static str> {
    let mut segments: Vec<u32> = current_version
        .split('.')
        .map(|s| s.parse::<u32>())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "Failed to parse version segments")?;

    if segments.len() != 3 {
        return Err("Version string does not have three segments");
    }

    match update_type {
        UpdateType::Major => {
            segments[0] += 1;
            segments[1] = 0;
            segments[2] = 0;
        }
        UpdateType::Minor => {
            segments[1] += 1;
            segments[2] = 0;
        }
        UpdateType::Patch => {
            segments[2] += 1;
        }
        UpdateType::Current => {}
    }

    Ok(format!("{}.{}.{}", segments[0], segments[1], segments[2]))
}


#[cfg(test)]
mod package_json_tests {
    use super::*;
    use std::fs;

    fn write_temp(name: &str, body: &str) -> String {
        let path = std::env::temp_dir().join(name);
        fs::write(&path, body).unwrap();
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn updates_only_the_top_level_version() {
        let path = write_temp(
            "javelin_pkg_top.json",
            "{\n  \"name\": \"app\",\n  \"version\": \"0.3.6\",\n  \"dependencies\": {\n    \"left-pad\": \"1.0.0\",\n    \"version\": \"9.9.9\"\n  }\n}\n",
        );
        update_version_in_package_json(&path, "0.4.0").unwrap();
        let out = fs::read_to_string(&path).unwrap();
        assert!(out.contains("\"version\": \"0.4.0\","));
        assert!(out.contains("\"version\": \"9.9.9\""), "nested version must be left alone");
        assert!(out.ends_with("}\n"), "trailing newline kept");
        assert!(out.contains("  \"name\": \"app\","), "indentation kept");
    }

    #[test]
    fn errors_when_there_is_no_version() {
        let path = write_temp("javelin_pkg_none.json", "{\n  \"name\": \"app\"\n}\n");
        assert!(update_version_in_package_json(&path, "0.4.0").is_err());
    }
}
