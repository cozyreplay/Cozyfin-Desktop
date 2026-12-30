//! `latest.json`, which installed apps read to find a newer release.
//!
//! `src/cozyfin_rust/src/update/manifest.rs` reads it. `testdata/latest.json`
//! holds the two to one format.

use crate::{ManifestArgs, version};
use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};
use std::path::Path;

/// Each system that can update itself, as Rust names it, and how its download's
/// name ends.
const SYSTEMS: [(&str, &str); 5] = [
    ("linux-x86_64", "-x86_64.AppImage"),
    ("linux-aarch64", "-aarch64.AppImage"),
    ("macos-aarch64", "-macos-arm64.zip"),
    ("windows-x86_64", "-windows-x64.zip"),
    ("windows-aarch64", "-windows-arm64.zip"),
];

pub fn run(args: &ManifestArgs) -> Result<()> {
    let json = describe(&args.dist, &version::read()?.full, args.partial)?;
    let out = args.dist.join("latest.json");
    std::fs::write(&out, json).with_context(|| format!("write {}", out.display()))?;
    println!("Wrote {}", out.display());
    Ok(())
}

fn describe(dist: &Path, version: &str, partial: bool) -> Result<String> {
    if !semver::Version::parse(version)?.pre.is_empty() {
        bail!("{version} is a development version; set a release version in src/Cargo.toml");
    }
    let mut files = serde_json::Map::new();
    let mut missing = Vec::new();
    for (system, ending) in SYSTEMS {
        let name = format!("CozyfinDesktop-{version}{ending}");
        let path = dist.join(&name);
        if !path.try_exists()? {
            missing.push(name);
            continue;
        }
        let download = std::fs::read(&path).with_context(|| format!("read {}", path.display()))?;
        let sha256 = Sha256::digest(&download)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<Vec<_>>()
            .concat();
        files.insert(
            system.to_owned(),
            serde_json::json!({ "name": name, "size": download.len(), "sha256": sha256 }),
        );
    }
    if files.is_empty() || !(partial || missing.is_empty()) {
        bail!("{} lacks {}", dist.display(), missing.join(", "));
    }
    let manifest = serde_json::json!({ "version": version, "files": files });
    Ok(format!("{}\n", serde_json::to_string_pretty(&manifest)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(systems: &[(&str, &str)]) -> Result<tempfile::TempDir> {
        let dist = tempfile::tempdir()?;
        for (system, ending) in systems {
            let name = format!("CozyfinDesktop-1.2.3{ending}");
            std::fs::write(dist.path().join(name), system)?;
        }
        Ok(dist)
    }

    #[test]
    fn a_full_release_is_written_as_the_app_reads_it() -> Result<()> {
        let dist = release(&SYSTEMS)?;
        assert_eq!(
            describe(dist.path(), "1.2.3", false)?,
            include_str!("../testdata/latest.json")
        );
        Ok(())
    }

    #[test]
    fn a_missing_download_is_an_error_unless_allowed() -> Result<()> {
        let dist = release(&SYSTEMS[..1])?;
        assert!(describe(dist.path(), "1.2.3", false).is_err());
        assert!(describe(dist.path(), "1.2.3", true)?.contains("linux-x86_64"));
        assert!(describe(release(&[])?.path(), "1.2.3", true).is_err());
        Ok(())
    }

    #[test]
    fn a_development_version_is_not_released() -> Result<()> {
        let dist = release(&SYSTEMS)?;
        assert!(describe(dist.path(), "1.2.3-dev", false).is_err());
        Ok(())
    }
}
