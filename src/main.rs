use chrono::Utc;
use std::io::{self};
use std::process::Command;
use std::time::Instant;
use std::{env, fs, path::Path};

mod config;
mod github;
mod manifest;
mod notarize;
mod platform;
mod upload_url;

use config::{
    bump_version, create_default_config_if_not_exists, ensure_tauri_bundle_targets,
    get_product_name, get_version_from_tauri_config, read_config, read_value, read_value_optional,
    reset_version_in_cargo_toml, reset_version_in_config, reset_version_in_package_json,
    update_entry_in_config, update_version_in_cargo_toml, update_version_in_package_json,
    update_version_in_tauri_config, UpdateType,
};
use upload_url::UrlStore;
use github::{force_create_release, get_or_create_release, upload_release_asset};
use manifest::{ManifestBackend, PlatformDetail};
use notarize::{notarize_macos, set_apple_env_vars, NotarizeConfig};
use platform::PlatformInfo;

/// Where a release's files are uploaded; returns the link the manifest carries.
enum ReleaseStore {
    GitHub { upload_url: String, token: String },
    Url(UrlStore),
}

impl ReleaseStore {
    async fn upload(&self, path: &Path, version: &str) -> Result<String, Box<dyn std::error::Error>> {
        match self {
            ReleaseStore::GitHub { upload_url, token } => upload_release_asset(upload_url, path, token).await,
            ReleaseStore::Url(store) => store.upload(path, version).await,
        }
    }
}

macro_rules! exit_with_error {
    ($config_path:expr, $cargo_toml_path:expr, $current_version:expr) => {{
        exit_with_error!($config_path, $cargo_toml_path, "package.json", $current_version)
    }};
    ($config_path:expr, $cargo_toml_path:expr, $package_json_path:expr, $current_version:expr) => {{
        eprintln!("Error at {}:{}", file!(), line!());
        let _ = reset_version_in_config($config_path, $current_version);
        let _ = reset_version_in_cargo_toml($cargo_toml_path, $current_version);
        let _ = reset_version_in_package_json($package_json_path, $current_version);
        std::process::exit(1);
    }};
}

fn step(num: u32, label: &str) {
    println!("\n[{}/9] {}", num, label);
    println!("{}", "-".repeat(40));
}

fn elapsed_str(start: &Instant) -> String {
    let secs = start.elapsed().as_secs_f64();
    if secs < 60.0 {
        format!("{:.1}s", secs)
    } else {
        format!("{}m {:.0}s", (secs / 60.0) as u32, secs % 60.0)
    }
}

/// `javelin-v2 uninstall`, runnable from anywhere: hands off to cargo, which
/// owns the install and its bookkeeping. Removing the binary by hand would
/// leave cargo still believing the crate is installed.
fn uninstall() -> Result<(), Box<dyn std::error::Error>> {
    println!("\n  This removes the javelin-v2 command (~/.cargo/bin/javelin-v2).");
    println!("  The source folder and your javelin.conf.json files are left alone.");
    print!("  Continue? [y/N]: ");
    io::Write::flush(&mut io::stdout())?;

    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    if !matches!(answer.trim().to_lowercase().as_str(), "y" | "yes") {
        println!("  Cancelled.");
        return Ok(());
    }

    let status = Command::new("cargo")
        .args(["uninstall", "javelin-v2"])
        .status()?;
    if status.success() {
        println!("  Uninstalled. Reinstall any time with: cargo install --path .");
        Ok(())
    } else {
        Err("cargo uninstall failed. Is cargo on your PATH?".into())
    }
}

fn print_help() {
    println!("\n  javelin-v2 — build and release a Tauri v2 app\n");
    println!("  Usage:");
    println!("    javelin-v2              Run a release from a Tauri project root");
    println!("    javelin-v2 uninstall    Remove the javelin-v2 command");
    println!("    javelin-v2 --version    Print the version");
    println!("    javelin-v2 --help       Show this\n");
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    match env::args().nth(1).as_deref() {
        Some("uninstall") => return uninstall(),
        Some("--help" | "-h" | "help") => {
            print_help();
            return Ok(());
        }
        Some("--version" | "-V") => {
            println!("javelin-v2 {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        Some(other) => {
            eprintln!("  Unknown argument: {other}");
            print_help();
            std::process::exit(1);
        }
        None => {}
    }

    let total_start = Instant::now();
    let base_dir = if cfg!(debug_assertions) { ".." } else { "." };

    println!("\n  ╔═══════════════════════════════╗");
    println!("  ║        JAVELIN v2              ║");
    println!("  ║   Auto Updater for Tauri v2    ║");
    println!("  ╚═══════════════════════════════╝\n");

    // --- Step 1: Platform detection ---
    step(1, "Detecting platform");
    let platform = PlatformInfo::detect();
    println!("  OS       : {}", platform.os);
    println!("  Arch     : {}", platform.arch);
    println!("  Platform : {}", platform.key);

    // --- Step 2: Read Tauri config ---
    step(2, "Reading Tauri config");
    let tauri_config_path = format!("{}/src-tauri/tauri.conf.json", base_dir);
    let cargo_toml_path = format!("{}/src-tauri/Cargo.toml", base_dir);
    // Only some projects have one; a Rust-CLI-only project doesn't.
    let package_json_path = format!("{}/package.json", base_dir);
    if !Path::new(&tauri_config_path).exists() {
        eprintln!("  ERROR: Tauri config not found at {}", &tauri_config_path);
        eprintln!("  Are you in the project root?");
        std::process::exit(1);
    }
    println!("  Config   : {}", tauri_config_path);

    let current_version = get_version_from_tauri_config(&tauri_config_path)?;
    let product_name = get_product_name(&tauri_config_path)?;

    println!("  Product  : {}", product_name);
    println!("  Version  : {}", current_version);

    // Ensure bundle targets are correct (skip DMG/NSIS - javelin handles these)
    match ensure_tauri_bundle_targets(&tauri_config_path) {
        Ok(changes) if !changes.is_empty() => {
            println!("\n  Updated tauri.conf.json:");
            for change in &changes {
                println!("    {}", change);
            }
        }
        Ok(_) => println!("  Bundle   : targets OK"),
        Err(e) => println!("  WARNING  : Could not update bundle targets: {}", e),
    }

    // --- Step 3: Javelin config ---
    step(3, "Loading javelin config");
    let config_path = "javelin.conf.json";
    create_default_config_if_not_exists(config_path)?;
    let config = read_config(config_path)?;
    println!("  Config   : {}", config_path);

    let mut github_username = config.github_username;
    let mut github_repo = config.github_repo;
    let mut release_repo = config.release_repo;
    let mut github_pat = config.github_pat;
    let mut gist_id = config.gist_id;
    let mut secret_key_location = config.secret_key_location;
    let mut secret_key_password = config.secret_key_password;
    let mut manifest_mode = config.manifest_mode;
    let mut manifest_endpoint = config.manifest_endpoint;
    let mut manifest_auth_header = config.manifest_auth_header;
    let mut apple_signing_identity = config.apple_signing_identity;
    let mut apple_id = config.apple_id;
    let mut apple_password = config.apple_password;
    let mut apple_team_id = config.apple_team_id;
    let storage_mode = if config.storage_mode.trim() == "url" { "url" } else { "github" };
    let mut upload_base_url = config.upload_base_url;

    // Required fields. In url mode GitHub is not needed for hosting; a Gist manifest
    // still asks for it below.
    if storage_mode == "github" {
        read_value("GitHub Username", &mut github_username);
        read_value("GitHub Repo (source code)", &mut github_repo);
        read_value_optional("Release Repo (blank = same as source repo)", &mut release_repo);
        read_value("GitHub PAT", &mut github_pat);
    } else {
        println!("\n  Build storage: upload URL");
        read_value(
            "Upload base URL (e.g. https://backend.gilroy.digital/api/apps/<slug>/file)",
            &mut upload_base_url,
        );
    }
    read_value("Signing Secret Key file path", &mut secret_key_location);
    read_value("Signing Key Password", &mut secret_key_password);

    // --- Manifest mode selection ---
    if manifest_mode.trim().is_empty() {
        manifest_mode = "gist".to_string();
    }

    println!("\n  Manifest backend: {}", manifest_mode);
    println!("  Change? [1] Gist  [2] Custom endpoint  [Enter] Keep current");

    let mut mode_input = String::new();
    io::stdin()
        .read_line(&mut mode_input)
        .expect("Failed to read line");
    match mode_input.trim() {
        "1" => manifest_mode = "gist".to_string(),
        "2" => manifest_mode = "custom".to_string(),
        _ => {}
    }

    let mut manifest_backend = if manifest_mode == "custom" {
        read_value("Manifest endpoint URL", &mut manifest_endpoint);
        read_value_optional(
            "Manifest auth header (e.g. Bearer <token>)",
            &mut manifest_auth_header,
        );
        ManifestBackend::Custom {
            endpoint: manifest_endpoint.clone(),
            auth_header: manifest_auth_header.clone(),
        }
    } else {
        if storage_mode == "url" {
            read_value("GitHub Username", &mut github_username);
            read_value("GitHub Repo (source code)", &mut github_repo);
            read_value("GitHub PAT", &mut github_pat);
        }
        read_value("GitHub Gist ID", &mut gist_id);
        ManifestBackend::Gist {
            gist_id: gist_id.clone(),
            github_username: github_username.clone(),
            github_pat: github_pat.clone(),
        }
    };

    // Apple notarization (optional, macOS only)
    if platform.os == "macos" {
        println!("\n  Apple Notarization (optional):");
        read_value_optional("Apple Signing Identity", &mut apple_signing_identity);
        if !apple_signing_identity.is_empty() {
            read_value_optional("Apple ID", &mut apple_id);
            read_value_optional("Apple Password (app-specific)", &mut apple_password);
            read_value_optional("Apple Team ID", &mut apple_team_id);
        }
    }

    // Persist config
    println!("  Saving config...");
    let config_entries = [
        ("github_username", github_username.as_str()),
        ("github_repo", github_repo.as_str()),
        ("release_repo", release_repo.as_str()),
        ("gist_id", gist_id.as_str()),
        ("github_pat", github_pat.as_str()),
        ("secret_key_location", secret_key_location.as_str()),
        ("secret_key_password", secret_key_password.as_str()),
        ("manifest_mode", manifest_mode.as_str()),
        ("manifest_endpoint", manifest_endpoint.as_str()),
        ("manifest_auth_header", manifest_auth_header.as_str()),
        ("apple_signing_identity", apple_signing_identity.as_str()),
        ("apple_id", apple_id.as_str()),
        ("apple_password", apple_password.as_str()),
        ("apple_team_id", apple_team_id.as_str()),
        ("storage_mode", storage_mode),
        ("upload_base_url", upload_base_url.as_str()),
    ];

    for (key, value) in &config_entries {
        if let Err(e) = update_entry_in_config(config_path, key, value) {
            eprintln!("  ERROR: Failed to save config key '{}': {}", key, e);
            exit_with_error!(&tauri_config_path, &cargo_toml_path, &package_json_path, &current_version);
        }
    }
    println!("  Config saved");

    // Init manifest backend
    println!("  Initializing manifest backend...");
    if let Err(e) = manifest_backend
        .init_if_needed(
            &github_repo,
            platform.key,
            &current_version,
            &tauri_config_path,
        )
        .await
    {
        eprintln!("  ERROR: Failed to initialize manifest backend: {}", e);
        exit_with_error!(&tauri_config_path, &cargo_toml_path, &package_json_path, &current_version);
    }

    if let Some(new_gist_id) = manifest_backend.gist_id() {
        if new_gist_id != gist_id {
            gist_id = new_gist_id.to_string();
            if let Err(e) = update_entry_in_config(config_path, "gist_id", &gist_id) {
                eprintln!("  ERROR: Failed to save gist_id: {}", e);
                exit_with_error!(&tauri_config_path, &cargo_toml_path, &package_json_path, &current_version);
            }
        }
    }

    // --- Summary ---
    println!("\n  ┌─────────────────────────────────┐");
    println!("  │         Release Summary          │");
    println!("  ├─────────────────────────────────┤");
    // Resolve effective release repo
    let effective_release_repo = if release_repo.trim().is_empty() {
        github_repo.clone()
    } else {
        release_repo.clone()
    };

    if storage_mode == "url" {
        println!("  │ Storage  : {:<20} │", "Upload URL");
    } else {
        println!("  │ Username : {:<20} │", github_username);
        println!("  │ Repo     : {:<20} │", github_repo);
        if effective_release_repo != github_repo {
            println!("  │ Releases : {:<20} │", effective_release_repo);
        }
    }
    println!(
        "  │ Manifest : {:<20} │",
        if manifest_mode == "gist" {
            "GitHub Gist"
        } else {
            "Custom endpoint"
        }
    );
    if !github_pat.is_empty() {
        println!(
            "  │ PAT      : {}...{:<14} │",
            &github_pat[..5.min(github_pat.len())],
            ""
        );
    }
    println!("  │ Product  : {:<20} │", product_name);
    println!("  │ Version  : {:<20} │", current_version);
    if !apple_signing_identity.is_empty() {
        println!("  │ Notarize : Yes{:<18} │", "");
    }
    println!("  └─────────────────────────────────┘");

    // --- Step 4: Version bump ---
    step(4, "Version bump");
    println!(
        "  Select update type:\n  [1] Major\n  [2] Minor\n  [3] Patch\n  [4] Current (no bump)\n  [q] Quit"
    );
    let mut update_type_str = String::new();
    io::stdin()
        .read_line(&mut update_type_str)
        .expect("Failed to read line");

    let update_type = match update_type_str.trim() {
        "1" => UpdateType::Major,
        "2" => UpdateType::Minor,
        "3" => UpdateType::Patch,
        "4" => UpdateType::Current,
        "q" | "Q" => std::process::exit(0),
        _ => {
            eprintln!("  Invalid selection.");
            return Ok(());
        }
    };

    println!("  Enter release notes (or press Enter for default):");
    let mut update_notes = String::new();
    io::stdin()
        .read_line(&mut update_notes)
        .expect("Failed to read line");
    let update_notes = update_notes.trim();
    let update_notes = if update_notes.is_empty() {
        "Routine bug fixes and performance updates"
    } else {
        update_notes
    };

    let new_version = bump_version(&current_version, &update_type)?;
    update_version_in_tauri_config(&tauri_config_path, &new_version)?;
    if Path::new(&cargo_toml_path).exists() {
        update_version_in_cargo_toml(&cargo_toml_path, &new_version)?;
    }
    if Path::new(&package_json_path).exists() {
        match update_version_in_package_json(&package_json_path, &new_version) {
            Ok(()) => println!("  package.json updated"),
            Err(e) => println!("  WARNING  : Could not update package.json: {}", e),
        }
    }
    println!("  Version  : {} -> {}", current_version, new_version);
    println!("  Notes    : {}", update_notes);

    println!("\n  Force update? (deletes existing release/assets for this version)");
    println!("  [y] Yes  [Enter] No");
    let mut force_input = String::new();
    io::stdin()
        .read_line(&mut force_input)
        .expect("Failed to read line");
    let force = matches!(force_input.trim().to_lowercase().as_str(), "y" | "yes");
    if force {
        println!("  Force mode ENABLED");
    }

    // --- Step 5: Signing ---
    step(5, "Setting up signing");
    let secret_key_path = match platform.os {
        "macos" | "linux" => shellexpand::tilde(&secret_key_location).into_owned(),
        "windows" => secret_key_location.clone(),
        _ => panic!("Unsupported platform"),
    };
    println!("  Key file : {}", secret_key_path);

    let secret_key_content =
        fs::read_to_string(&secret_key_path).expect("Failed to read secret key file");

    env::set_var("TAURI_SIGNING_PRIVATE_KEY", secret_key_content.trim());
    env::set_var("TAURI_SIGNING_PRIVATE_KEY_PASSWORD", &secret_key_password);
    env::set_var("TAURI_PRIVATE_KEY", secret_key_content.trim());
    env::set_var("TAURI_KEY_PASSWORD", &secret_key_password);

    match env::var("TAURI_SIGNING_PRIVATE_KEY") {
        Ok(value) => {
            let preview: String = value.chars().take(5).collect();
            println!("  TAURI_SIGNING_PRIVATE_KEY : {}...", preview);
        }
        Err(e) => eprintln!("  WARNING: TAURI_SIGNING_PRIVATE_KEY not set: {}", e),
    }

    let notarize_config = NotarizeConfig {
        signing_identity: apple_signing_identity.clone(),
        apple_id: apple_id.clone(),
        apple_password: apple_password.clone(),
        team_id: apple_team_id.clone(),
    };

    if platform.os == "macos" && notarize_config.is_configured() {
        set_apple_env_vars(&notarize_config);
        println!("  Apple env vars set");
    }
    println!("  Signing ready");

    // --- Step 6: Build ---
    step(6, "Building Tauri application");
    println!("  Output is streamed live below:\n");
    let build_start = Instant::now();
    let current_dir = env::current_dir()?;

    // Use .status() instead of .output() so stdout/stderr stream in real-time
    let build_success = if cfg!(target_os = "windows") {
        println!("  Build tool : npx (Windows)");
        Command::new("cmd")
            .args(["/C", "npx tauri build"])
            .current_dir(base_dir)
            .status()?
            .success()
    } else {
        println!("  Trying cargo tauri build...");
        let cargo_status = Command::new("cargo")
            .args(["tauri", "build"])
            .current_dir(base_dir)
            .status();

        // Fall back to npx only when cargo has no `tauri` subcommand (cargo exits 101 with
        // "no such command") or cargo itself is missing. A build that ran and failed (a compile
        // error, codesigning, notarization) is reported as that failure, not retried with npx.
        match cargo_status {
            Ok(s) if s.success() => true,
            Ok(s) if s.code() != Some(101) => {
                println!("\n  cargo tauri build failed (exit {:?}): see the error above", s.code());
                false
            }
            _ => {
                println!("\n  cargo tauri not available, falling back to npx...");
                Command::new("npx")
                    .args(["tauri", "build"])
                    .current_dir(base_dir)
                    .status()?
                    .success()
            }
        }
    };

    if !build_success {
        eprintln!("\n  BUILD FAILED after {}", elapsed_str(&build_start));
        exit_with_error!(&tauri_config_path, &cargo_toml_path, &package_json_path, &current_version);
    }
    println!("\n  Build successful! ({})", elapsed_str(&build_start));

    // --- Read signature ---
    let (bundle_type, sig_filename) = platform.sig_filename(&product_name, &new_version);
    let sig_file_path = format!(
        "{}/src-tauri/target/release/bundle/{}/{}",
        base_dir, bundle_type, sig_filename
    );
    println!("  Signature file : {}", sig_file_path);
    let sig_content = fs::read_to_string(&sig_file_path).expect("Failed to read signature file");
    println!(
        "  Signature      : {}...",
        &sig_content[..20.min(sig_content.len())]
    );

    // --- Step 7: Notarization & DMG (macOS) ---
    let (bundle_type_asset, bundle_filename) = platform.bundle_info(&product_name, &new_version);
    let bundle_filepath = format!(
        "{}/src-tauri/target/release/bundle/{}/{}",
        base_dir, bundle_type_asset, bundle_filename
    );

    if platform.os == "macos" {
        let app_path = format!(
            "{}/src-tauri/target/release/bundle/macos/{}.app",
            base_dir, product_name
        );

        if notarize_config.is_configured() {
            step(7, "Apple notarization & DMG");
            let notarize_start = Instant::now();

            if Path::new(&app_path).exists() {
                println!("  App bundle : {}", app_path);
                notarize_macos(Path::new(&app_path), &notarize_config)?;
                println!("  Notarization complete ({})", elapsed_str(&notarize_start));
            } else {
                println!(
                    "  WARNING: .app not found at {}, skipping notarization",
                    app_path
                );
            }
        } else {
            step(7, "DMG creation (notarization skipped)");
            println!("  Apple credentials not configured, skipping notarization");
        }

        // Create DMG from the .app using hdiutil (replaces Tauri's bundle_dmg.sh)
        if Path::new(&app_path).exists() {
            let dmg_dir = format!("{}/src-tauri/target/release/bundle/dmg", base_dir);
            fs::create_dir_all(&dmg_dir)?;

            let dmg_filename = format!("{}_{}_aarch64.dmg", product_name, new_version);
            let dmg_path = format!("{}/{}", dmg_dir, dmg_filename);

            // Remove existing DMG if present
            if Path::new(&dmg_path).exists() {
                fs::remove_file(&dmg_path)?;
            }

            println!("  Creating DMG...");
            println!("    Source : {}", app_path);
            println!("    Output : {}", dmg_path);

            let dmg_start = Instant::now();

            // Create a temporary rw DMG, copy the .app and /Applications symlink, then convert
            let temp_dir = format!("{}/src-tauri/target/release/bundle/dmg/_javelin_tmp", base_dir);
            let _ = fs::remove_dir_all(&temp_dir);
            fs::create_dir_all(&temp_dir)?;

            // Copy .app into temp dir
            let copy_status = Command::new("cp")
                .args(["-R", &app_path, &format!("{}/", temp_dir)])
                .status()?;
            if !copy_status.success() {
                eprintln!("  WARNING: Failed to copy .app for DMG");
            }

            // Create /Applications symlink
            let _ = std::os::unix::fs::symlink("/Applications", format!("{}/Applications", temp_dir));

            // Create DMG directly with hdiutil
            let dmg_status = Command::new("hdiutil")
                .args([
                    "create",
                    &dmg_path,
                    "-volname", &product_name,
                    "-srcfolder", &temp_dir,
                    "-ov",
                    "-format", "UDZO",
                ])
                .status()?;

            // Clean up temp dir
            let _ = fs::remove_dir_all(&temp_dir);

            if dmg_status.success() {
                let dmg_size = fs::metadata(&dmg_path).map(|m| m.len()).unwrap_or(0);
                println!(
                    "  DMG created: {} ({:.1} MB, {})",
                    dmg_filename,
                    dmg_size as f64 / 1_048_576.0,
                    elapsed_str(&dmg_start)
                );
            } else {
                println!("  WARNING: DMG creation failed, installer upload will be skipped");
            }
        }
    } else {
        step(7, "Apple notarization (skipped)");
        println!("  Not on macOS, skipping");
    }

    // --- Rename bundle ---
    let asset_name = platform.asset_name(&product_name, &new_version);
    let new_filepath = format!(
        "{}/src-tauri/target/release/bundle/{}/{}",
        base_dir, bundle_type_asset, asset_name
    );

    println!("  Renaming artifact:");
    println!("    from : {}", bundle_filepath);
    println!("    to   : {}", new_filepath);
    fs::rename(&bundle_filepath, &new_filepath).expect("Failed to rename bundle artifact");

    env::set_current_dir(current_dir)?;

    // --- Step 8: Host the builds (GitHub release or release server URL) ---
    let upload_start = Instant::now();
    let store = if storage_mode == "url" {
        step(8, "Upload to release server");
        println!("  Server   : {}", upload_base_url);
        // The release server takes the same token as the manifest endpoint.
        ReleaseStore::Url(UrlStore {
            base_url: upload_base_url.clone(),
            auth_header: manifest_auth_header.clone(),
        })
    } else {
        step(8, "GitHub release & upload");
        let github_user_repo = format!("{}/{}", github_username, effective_release_repo);
        let release_notes = update_notes.trim().to_string();

        println!("  Repo     : {}", github_user_repo);
        println!("  Tag      : {}", new_version);
        if force {
            println!("  Mode     : FORCE (will remove existing release/assets)");
        }

        let release = if force {
            force_create_release(&github_user_repo, &new_version, &release_notes, &github_pat).await?
        } else {
            get_or_create_release(&github_user_repo, &new_version, &release_notes, &github_pat, false)
                .await?
        };
        println!("  Release  : ready");
        ReleaseStore::GitHub { upload_url: release.upload_url, token: github_pat.clone() }
    };
    println!("  Uploading asset...");

    let file_size = fs::metadata(&new_filepath)
        .map(|m| m.len())
        .unwrap_or(0);
    println!(
        "  Asset    : {} ({:.1} MB)",
        asset_name,
        file_size as f64 / 1_048_576.0
    );

    let release_asset_url = store.upload(Path::new(&new_filepath), &new_version).await?;
    println!("  Upload   : complete ({})", elapsed_str(&upload_start));
    println!("  URL      : {}", release_asset_url);

    // Upload installer bundles (DMG, MSI exe, deb, etc.) as additional release assets
    let mut installer_url: Option<String> = None;
    let installer_bundles = platform.installer_bundles(&product_name, &new_version);
    if !installer_bundles.is_empty() {
        println!("\n  Checking for installer bundles...");
        for (subdir, original_name, tagged_name) in &installer_bundles {
            let original_path = format!(
                "{}/src-tauri/target/release/bundle/{}/{}",
                base_dir, subdir, original_name
            );
            if Path::new(&original_path).exists() {
                let tagged_path = format!(
                    "{}/src-tauri/target/release/bundle/{}/{}",
                    base_dir, subdir, tagged_name
                );
                // Rename with platform tag
                fs::rename(&original_path, &tagged_path)?;

                let installer_size = fs::metadata(&tagged_path)
                    .map(|m| m.len())
                    .unwrap_or(0);
                println!(
                    "  Installer: {} ({:.1} MB)",
                    tagged_name,
                    installer_size as f64 / 1_048_576.0
                );

                match store.upload(Path::new(&tagged_path), &new_version).await {
                    Ok(url) => {
                        println!("  URL      : {}", url);
                        // Use the first successfully uploaded installer as the installer_url
                        if installer_url.is_none() {
                            installer_url = Some(url);
                        }
                    }
                    Err(e) => println!("  WARNING  : Failed to upload installer: {}", e),
                }
            } else {
                println!("  Skipping : {} (not found)", original_name);
            }
        }
    }

    // --- Step 9: Publish manifest ---
    step(9, "Publishing update manifest");
    let manifest_start = Instant::now();
    let current_time = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    println!("  Backend  : {}", manifest_backend.summary());
    println!("  Platform : {}", platform.key);

    let new_platform_detail = PlatformDetail {
        signature: sig_content,
        url: release_asset_url,
        installer_url,
    };

    let published_manifest = match manifest_backend
        .publish(
            &github_repo,
            platform.key,
            &new_version,
            update_notes,
            &current_time,
            new_platform_detail,
        )
        .await
    {
        Ok(m) => m,
        Err(e) => {
            eprintln!("  ERROR: Failed to publish manifest: {}", e);
            exit_with_error!(&tauri_config_path, &cargo_toml_path, &package_json_path, &current_version);
        }
    };
    println!("  Manifest : published ({})", elapsed_str(&manifest_start));

    // Save manifest locally
    let manifest_filename = format!("javelin-manifest-{}.json", platform.key);
    let manifest_json = serde_json::to_string_pretty(&published_manifest)?;
    fs::write(&manifest_filename, &manifest_json)?;
    println!("  Saved    : {}", manifest_filename);

    // --- Done ---
    println!("\n  ╔═══════════════════════════════════╗");
    println!("  ║       RELEASE COMPLETE!            ║");
    println!("  ╠═══════════════════════════════════╣");
    println!("  ║ Product  : {:<22} ║", product_name);
    println!("  ║ Version  : {:<22} ║", new_version);
    println!("  ║ Platform : {:<22} ║", platform.key);
    println!(
        "  ║ Manifest : {:<22} ║",
        if manifest_mode == "gist" {
            "GitHub Gist"
        } else {
            "Custom endpoint"
        }
    );
    println!("  ║ Time     : {:<22} ║", elapsed_str(&total_start));
    println!("  ╚═══════════════════════════════════╝\n");

    Ok(())
}
