use std::error::Error;
use std::path::Path;
use std::process::Command;

/// Apple notarization support for macOS builds.
/// Requires: Apple Developer account, valid signing identity, and app-specific password.
///
/// Environment variables used:
///   APPLE_SIGNING_IDENTITY - e.g., "Developer ID Application: Your Name (TEAMID)"
///   APPLE_ID               - Apple ID email
///   APPLE_PASSWORD          - App-specific password (NOT your Apple ID password)
///   APPLE_TEAM_ID           - 10-character Team ID

pub struct NotarizeConfig {
    pub signing_identity: String,
    pub apple_id: String,
    pub apple_password: String,
    pub team_id: String,
}

impl NotarizeConfig {
    pub fn is_configured(&self) -> bool {
        !self.signing_identity.is_empty()
            && !self.apple_id.is_empty()
            && !self.apple_password.is_empty()
            && !self.team_id.is_empty()
    }
}

/// Notarize a macOS .app bundle using `xcrun notarytool`.
/// The .app is zipped into a temporary file for submission (Apple requires .zip, .pkg, or .dmg).
/// After notarization, the ticket is stapled to the original .app.
pub fn notarize_macos(
    artifact_path: &Path,
    config: &NotarizeConfig,
) -> Result<(), Box<dyn Error>> {
    if !config.is_configured() {
        println!("Apple notarization not configured, skipping.");
        return Ok(());
    }

    // Canonicalize to absolute path so ditto/notarytool can find it
    let artifact_abs = artifact_path.canonicalize().map_err(|e| {
        format!(
            "Cannot resolve .app path '{}': {}",
            artifact_path.display(),
            e
        )
    })?;
    let artifact_str = artifact_abs
        .to_str()
        .ok_or("Invalid artifact path for notarization")?;

    println!("  Preparing for Apple notarization: {}", artifact_str);

    // Apple notarytool requires .zip, .pkg, or .dmg — zip the .app for submission
    let zip_path = format!("{}.zip", artifact_str);
    let app_name = artifact_abs
        .file_name()
        .ok_or("Cannot determine .app filename")?
        .to_str()
        .ok_or("Invalid .app filename")?;

    println!("  Zipping {} for notarization...", app_name);
    let zip_output = Command::new("ditto")
        .args(["-c", "-k", "--keepParent", artifact_str, &zip_path])
        .output()?;

    if !zip_output.status.success() {
        let stderr = String::from_utf8_lossy(&zip_output.stderr);
        return Err(format!("Failed to zip .app for notarization: {}", stderr).into());
    }

    println!("  Submitting for notarization...");

    let output = Command::new("xcrun")
        .args([
            "notarytool",
            "submit",
            &zip_path,
            "--apple-id",
            &config.apple_id,
            "--password",
            &config.apple_password,
            "--team-id",
            &config.team_id,
            "--wait",
        ])
        .output()?;

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    if !stdout.is_empty() {
        println!("  {}", stdout.trim().replace('\n', "\n  "));
    }

    // Clean up the temporary zip
    if Path::new(&zip_path).exists() {
        let _ = std::fs::remove_file(&zip_path);
        println!("  Cleaned up temporary zip");
    }

    if !output.status.success() {
        return Err(format!(
            "Notarization failed:\n{}\n{}",
            stdout, stderr
        )
        .into());
    }

    if !stdout.contains("Accepted") && !stdout.contains("status: Accepted") {
        println!("  WARNING: Notarization may not have been accepted. Check output above.");
    } else {
        println!("  Notarization accepted!");
    }

    // Staple the ticket to the original .app
    println!("  Stapling notarization ticket to: {}", artifact_str);
    let staple_output = Command::new("xcrun")
        .args(["stapler", "staple", artifact_str])
        .output()?;

    if !staple_output.status.success() {
        let stderr = String::from_utf8_lossy(&staple_output.stderr);
        println!("  WARNING: Stapling failed (non-fatal): {}", stderr);
    } else {
        println!("  Stapling successful!");
    }

    Ok(())
}

/// Set Apple signing/notarization environment variables for the Tauri build process.
/// Tauri v2 reads these during `tauri build` to handle codesigning automatically.
pub fn set_apple_env_vars(config: &NotarizeConfig) {
    if !config.is_configured() {
        return;
    }

    std::env::set_var("APPLE_SIGNING_IDENTITY", &config.signing_identity);
    std::env::set_var("APPLE_ID", &config.apple_id);
    std::env::set_var("APPLE_PASSWORD", &config.apple_password);
    std::env::set_var("APPLE_TEAM_ID", &config.team_id);

    println!("Apple signing environment variables set");
}
