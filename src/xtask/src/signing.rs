//! The signature that proves a `latest.json` came from the project's owner.
//!
//! Signing happens on the owner's computer and never in a workflow: a key kept
//! at GitHub would be within reach of whoever got into the account, which is
//! what the signature is there to survive.

use crate::{SignArgs, SigningKeyArgs, paths};
use anyhow::{Context, Result, anyhow};
use ring::rand::SystemRandom;
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair as _, UnparsedPublicKey};
use std::io::Write as _;
use std::path::{Path, PathBuf};

/// The half of the key that every build of the app carries.
const PUBLIC_KEY: &str = "src/cozyfin_rust/src/update/signing-key.pub";

fn key_path(given: Option<&Path>) -> Result<PathBuf> {
    given.map_or_else(
        || {
            std::env::home_dir()
                .map(|home| home.join(".cozyfin-signing-key"))
                .context("no home directory; name the key with --key")
        },
        |path| Ok(path.to_owned()),
    )
}

pub fn create(args: &SigningKeyArgs) -> Result<()> {
    let private = key_path(args.key.as_deref())?;
    let public = paths::repo_root()?.join(PUBLIC_KEY);
    create_at(&private, &public)?;
    println!(
        "Private key: {} (back it up, share it with nobody)",
        private.display()
    );
    println!("Public key:  {} (commit it)", public.display());
    Ok(())
}

/// Never replaces a key: apps already installed accept no other one.
fn create_at(private: &Path, public: &Path) -> Result<()> {
    let document = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
        .map_err(|_| anyhow!("the system gave no random numbers"))?;
    let pair = key_pair(document.as_ref())?;
    if public.try_exists()? {
        return Err(anyhow!("{} exists already", public.display()));
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(private)
        .and_then(|mut file| file.write_all(document.as_ref()))
        .with_context(|| format!("create {}", private.display()))?;
    std::fs::write(public, pair.public_key()).with_context(|| format!("write {}", public.display()))
}

fn key_pair(document: &[u8]) -> Result<Ed25519KeyPair> {
    Ed25519KeyPair::from_pkcs8(document).map_err(|error| anyhow!("unusable signing key: {error}"))
}

pub fn sign(args: &SignArgs) -> Result<()> {
    let public = paths::repo_root()?.join(PUBLIC_KEY);
    let (version, signature) = sign_file(&args.manifest, &key_path(args.key.as_deref())?, &public)?;
    println!("Signed version {version}: {}", signature.display());
    Ok(())
}

fn sign_file(manifest: &Path, private: &Path, public: &Path) -> Result<(String, PathBuf)> {
    let read =
        |path: &Path| std::fs::read(path).with_context(|| format!("read {}", path.display()));
    let json = read(manifest)?;
    let version = serde_json::from_slice::<serde_json::Value>(&json)?
        .get("version")
        .and_then(serde_json::Value::as_str)
        .with_context(|| format!("{} names no version", manifest.display()))?
        .to_owned();
    let signature = key_pair(&read(private)?)?.sign(&json);
    UnparsedPublicKey::new(&ED25519, read(public)?)
        .verify(&json, signature.as_ref())
        .map_err(|_| anyhow!("{} is not the key the app trusts", private.display()))?;
    let mut out = manifest.as_os_str().to_owned();
    out.push(".sig");
    let out = PathBuf::from(out);
    std::fs::write(&out, signature).with_context(|| format!("write {}", out.display()))?;
    Ok((version, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_manifest_is_signed_only_with_the_key_the_app_trusts() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let at = |name: &str| dir.path().join(name);
        create_at(&at("key"), &at("key.pub"))?;
        create_at(&at("other"), &at("other.pub"))?;
        let json = include_bytes!("../testdata/latest.json");
        std::fs::write(at("latest.json"), json)?;

        assert!(sign_file(&at("latest.json"), &at("other"), &at("key.pub")).is_err());
        assert!(!at("latest.json.sig").exists());

        let (version, signature) = sign_file(&at("latest.json"), &at("key"), &at("key.pub"))?;
        assert_eq!(version, "1.2.3");
        assert_eq!(signature, at("latest.json.sig"));
        let signature = std::fs::read(signature)?;
        assert!(
            UnparsedPublicKey::new(&ED25519, std::fs::read(at("key.pub"))?)
                .verify(json, &signature)
                .is_ok()
        );
        Ok(())
    }

    #[test]
    fn a_key_is_never_replaced() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let at = |name: &str| dir.path().join(name);
        create_at(&at("key"), &at("key.pub"))?;
        let before = (std::fs::read(at("key"))?, std::fs::read(at("key.pub"))?);
        assert!(create_at(&at("key"), &at("new.pub")).is_err());
        assert!(create_at(&at("new"), &at("key.pub")).is_err());
        assert!(!at("new").exists() && !at("new.pub").exists());
        assert_eq!(
            before,
            (std::fs::read(at("key"))?, std::fs::read(at("key.pub"))?)
        );
        Ok(())
    }
}
