//! Profiles in `~/.config/<cli name>/config.toml` (written with `0600` permissions).

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// A saved panel connection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    /// The application's base URL, such as `https://app.example.com`.
    pub url: String,
    /// The raw `bkrm_…` token.
    pub token: String,
    /// The API base, when a browser login found it; `{url}/api/admin/v2` otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_base: Option<String>,
    /// The token came from a browser login, so `logout` revokes it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub oauth: bool,
}

/// The config file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    /// The active profile.
    pub current: Option<String>,
    /// Profiles by name.
    #[serde(default)]
    pub profiles: BTreeMap<String, Profile>,
    /// The directory it was loaded from and saves to: the CLI's own.
    #[serde(skip)]
    dir: PathBuf,
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// `$XDG_CONFIG_HOME/<cli name>` or `~/.config/<cli name>`: `backroom`'s, or a branded CLI's
/// own, never another's.
pub fn config_dir(brand: &crate::Brand) -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".config"))
        .join(brand.bin())
}

/// `$XDG_CACHE_HOME/<cli name>` or `~/.cache/<cli name>`.
pub fn cache_dir(brand: &crate::Brand) -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".cache"))
        .join(brand.bin())
}

impl Config {
    /// An empty config in `brand`'s directory, for a call that reads no profile.
    pub fn empty(brand: &crate::Brand) -> Self {
        Self {
            dir: config_dir(brand),
            ..Self::default()
        }
    }

    /// Loads `brand`'s config (empty when missing).
    pub fn load(brand: &crate::Brand) -> Result<Self, String> {
        let dir = config_dir(brand);
        let path = dir.join("config.toml");
        let config = match std::fs::read_to_string(&path) {
            Ok(text) => toml::from_str(&text)
                .map_err(|error: toml::de::Error| format!("invalid {}: {}", path.display(), error.message()))?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(error) => return Err(format!("can't read {}: {error}", path.display())),
        };
        Ok(Self { dir, ..config })
    }

    /// Saves the config where it was loaded from, readable only by the owner.
    pub fn save(&self) -> Result<(), String> {
        let dir = &self.dir;
        let path = dir.join("config.toml");
        std::fs::create_dir_all(dir).map_err(|error| format!("can't create {}: {error}", dir.display()))?;
        let text = toml::to_string(self).map_err(|error| error.to_string())?;
        write_private(&path, text.as_bytes()).map_err(|error| format!("can't write {}: {error}", path.display()))
    }

    /// The named or current profile.
    pub fn profile(&self, name: Option<&str>) -> Option<(&str, &Profile)> {
        let name = name.or(self.current.as_deref())?;
        self.profiles
            .get_key_value(name)
            .map(|(name, profile)| (name.as_str(), profile))
    }
}

#[cfg(unix)]
fn write_private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    file.write_all(bytes)
}

#[cfg(not(unix))]
fn write_private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::write(path, bytes)
}
