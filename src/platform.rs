use std::env;

pub struct PlatformInfo {
    pub os: &'static str,
    pub arch: &'static str,
    pub key: &'static str,
}

impl PlatformInfo {
    pub fn detect() -> Self {
        let os = env::consts::OS;
        let arch = env::consts::ARCH;

        let key = match (os, arch) {
            ("macos", "aarch64") => "darwin-aarch64",
            ("macos", _) => "darwin-x86_64",
            ("linux", "x86_64") => "linux-x86_64",
            ("linux", "aarch64") => "linux-aarch64",
            ("windows", "x86_64") => "windows-x86_64",
            ("windows", "aarch64") => "windows-aarch64",
            _ => panic!("Unsupported platform: {}-{}", os, arch),
        };

        PlatformInfo { os, arch, key }
    }

    /// Returns the bundle directory name and file extension for this platform.
    /// Tauri v2 bundle paths: src-tauri/target/release/bundle/{type}/
    pub fn bundle_info(&self, product_name: &str, version: &str) -> (String, String) {
        match self.os {
            "macos" => {
                // Tauri v2: bundle/macos/{ProductName}.app.tar.gz
                let filename = format!("{}.app.tar.gz", product_name);
                ("macos".to_string(), filename)
            }
            "windows" => {
                // Tauri v2: bundle/nsis/{ProductName}_{version}_x64-setup.nsis.zip
                let filename = format!("{}_{}_x64-setup.nsis.zip", product_name, version);
                ("nsis".to_string(), filename)
            }
            "linux" => {
                // Tauri v2: bundle/appimage/{product_name}_{version}_amd64.AppImage.tar.gz
                let filename = format!("{}_{}_amd64.AppImage.tar.gz", product_name, version);
                ("appimage".to_string(), filename)
            }
            _ => panic!("Unsupported OS: {}", self.os),
        }
    }

    /// Returns the signature file path relative to the bundle.
    pub fn sig_filename(&self, product_name: &str, version: &str) -> (String, String) {
        let (bundle_type, filename) = self.bundle_info(product_name, version);
        (bundle_type, format!("{}.sig", filename))
    }

    /// Returns the platform-tagged asset name for upload (updater bundle).
    pub fn asset_name(&self, product_name: &str, _version: &str) -> String {
        match self.os {
            "macos" => format!("{}-{}.app.tar.gz", product_name, self.key),
            "windows" => format!("{}-{}.nsis.zip", product_name, self.key),
            "linux" => format!("{}-{}.AppImage.tar.gz", product_name, self.key),
            _ => panic!("Unsupported OS: {}", self.os),
        }
    }

    /// Returns the installer bundle path and tagged name for direct download.
    /// These are the user-facing installers (DMG, MSI/NSIS exe, deb) — not used by the updater.
    /// Returns Vec of (bundle_subdir, original_filename, tagged_filename) for each installer found.
    pub fn installer_bundles(&self, product_name: &str, version: &str) -> Vec<(&str, String, String)> {
        match self.os {
            "macos" => vec![
                (
                    "dmg",
                    format!("{}_{}_aarch64.dmg", product_name, version),
                    format!("{}-{}.dmg", product_name, self.key),
                ),
            ],
            "windows" => vec![
                (
                    "nsis",
                    format!("{}_{}_x64-setup.exe", product_name, version),
                    format!("{}-{}-setup.exe", product_name, self.key),
                ),
            ],
            "linux" => vec![
                (
                    "deb",
                    format!("{}_{}_amd64.deb", product_name, version),
                    format!("{}-{}.deb", product_name, self.key),
                ),
                (
                    "appimage",
                    format!("{}_{}_amd64.AppImage", product_name, version),
                    format!("{}-{}.AppImage", product_name, self.key),
                ),
            ],
            _ => vec![],
        }
    }
}
