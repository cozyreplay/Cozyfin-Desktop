//! `latest.json`: what the newest release is, and its download for each system.
//!
//! `cargo xtask manifest` writes it, and it is published with the release it
//! describes.

use std::collections::BTreeMap;

use semver::Version;
use serde::Deserialize;

use super::UpdateError;

#[derive(Debug, Deserialize)]
pub struct Manifest {
    pub version: Version,
    /// Keyed by [`system`].
    files: BTreeMap<String, Asset>,
}

/// One download, named relative to the manifest.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Asset {
    pub name: String,
    pub size: u64,
    /// Lowercase hexadecimal.
    pub sha256: String,
}

/// The system this build is for, as the manifest names it.
pub fn system() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

impl Manifest {
    pub fn parse(json: &[u8]) -> Result<Self, UpdateError> {
        let manifest: Self = serde_json::from_slice(json)?;
        // A name reaches a URL and must stay beside the manifest.
        let plain = |name: &str| {
            name.starts_with(|c: char| c.is_ascii_alphanumeric())
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        };
        if let Some(asset) = manifest.files.values().find(|asset| !plain(&asset.name)) {
            return Err(UpdateError::AssetName(asset.name.clone()));
        }
        Ok(manifest)
    }

    pub fn asset(&self, system: &str) -> Option<&Asset> {
        self.files.get(system)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The file `cargo xtask manifest` is tested to write.
    const WRITTEN: &str = include_str!("../../../xtask/testdata/latest.json");

    #[test]
    fn what_xtask_writes_is_read_for_every_released_system() {
        let manifest = Manifest::parse(WRITTEN.as_bytes()).unwrap();
        assert_eq!(manifest.version, Version::new(1, 2, 3));
        for (system, name) in [
            ("linux-x86_64", "CozyfinDesktop-1.2.3-x86_64.AppImage"),
            ("linux-aarch64", "CozyfinDesktop-1.2.3-aarch64.AppImage"),
            ("macos-aarch64", "CozyfinDesktop-1.2.3-macos-arm64.zip"),
            ("windows-x86_64", "CozyfinDesktop-1.2.3-windows-x64.zip"),
            ("windows-aarch64", "CozyfinDesktop-1.2.3-windows-arm64.zip"),
        ] {
            assert_eq!(manifest.asset(system).unwrap().name, name);
        }
        assert_eq!(manifest.asset("plan9-mips"), None);
    }

    #[test]
    fn a_name_that_leaves_the_release_is_refused() {
        for name in ["../x", "a/b", "https://example.com/x", "", "..", "a?b"] {
            let json = format!(
                r#"{{"version":"1.0.0","files":{{"x":{{"name":"{name}","size":1,"sha256":""}}}}}}"#
            );
            assert!(
                matches!(
                    Manifest::parse(json.as_bytes()),
                    Err(UpdateError::AssetName(_))
                ),
                "{name}"
            );
        }
    }
}
