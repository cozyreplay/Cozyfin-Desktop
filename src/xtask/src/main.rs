use anyhow::Result;
use clap::{Parser, Subcommand};
use std::path::PathBuf;

mod build;
#[cfg(target_os = "macos")]
mod bundle_macos;
mod cef;
mod fs;
mod install;
mod manifest;
mod mpv;
mod package;
mod paths;
#[cfg_attr(target_os = "macos", path = "platform_macos.rs")]
#[cfg_attr(target_os = "windows", path = "platform_windows.rs")]
#[cfg_attr(
    all(not(target_os = "macos"), not(target_os = "windows")),
    path = "platform_linux.rs"
)]
mod platform;
mod signing;
#[cfg(target_os = "macos")]
mod template;
mod version;

#[derive(Parser)]
#[command(name = "xtask")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    Build(BuildArgs),
    Install(InstallArgs),
    Package(PackageArgs),
    FetchCef,
    /// Write the `latest.json` installed apps find a release by.
    Manifest(ManifestArgs),
    /// Sign a release's `latest.json`; apps accept no other.
    Sign(SignArgs),
    /// Create the key releases are signed with. Done once.
    SigningKey(SigningKeyArgs),
    /// Print the full version string (`<semver>+<short-sha>[-dirty]`).
    Version,
}

#[derive(clap::Args, Clone)]
pub struct BuildArgs {
    /// download-cef root; staged next to the binary.
    #[arg(long)]
    pub external_cef: Option<PathBuf>,
    /// rpath an installed CEF in place.
    #[arg(long)]
    pub cef_path: Option<PathBuf>,
    /// Use the named external libmpv directory (must contain include/ and lib/).
    /// Without it, macOS and Windows build the mpv submodule; elsewhere the
    /// system libmpv found via pkg-config is linked.
    #[arg(long, env = "EXTERNAL_MPV_DIR")]
    pub external_mpv: Option<PathBuf>,
    /// Also build the standalone mpv CLI binary from the submodule (macOS and Windows only).
    #[arg(long)]
    pub mpv_cli: bool,
    /// Disable the `KWin` per-window titlebar color feature (drops the default cargo feature).
    #[arg(long)]
    pub no_kde_palette: bool,
    /// Build directory (staged binary + runtime resources land here).
    #[arg(long, default_value = "build")]
    pub out: PathBuf,
}

#[derive(clap::Args)]
pub struct InstallArgs {
    #[command(flatten)]
    pub build: BuildArgs,
    /// Destination prefix.
    #[arg(long)]
    pub prefix: PathBuf,
    /// Skip the build step; install from an existing `--out` directory.
    #[arg(long)]
    pub skip_build: bool,
}

#[derive(clap::Args)]
pub struct PackageArgs {
    #[command(flatten)]
    pub install: InstallArgs,
    /// Output directory for the produced archive.
    #[arg(long, default_value = "dist")]
    pub dist: PathBuf,
}

#[derive(clap::Args)]
pub struct ManifestArgs {
    /// Directory holding the release's downloads; `latest.json` goes there too.
    #[arg(long, default_value = "dist")]
    pub dist: PathBuf,
    /// Accept a release that lacks some systems' downloads.
    #[arg(long)]
    pub partial: bool,
}

#[derive(clap::Args)]
pub struct SignArgs {
    /// The release's `latest.json`; the signature is written beside it.
    #[arg(default_value = "dist/latest.json")]
    pub manifest: PathBuf,
    /// The private key, `.cozyfin-signing-key` in the home directory by default.
    #[arg(long)]
    pub key: Option<PathBuf>,
}

#[derive(clap::Args)]
pub struct SigningKeyArgs {
    /// Where to put it, `.cozyfin-signing-key` in the home directory by default.
    #[arg(long)]
    pub key: Option<PathBuf>,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Build(a) => build::run(&a),
        Cmd::Install(a) => install::run(&a).map(|_| ()),
        Cmd::Package(a) => package::run(&a),
        Cmd::FetchCef => cef::ensure(&paths::cef_cache_dir()?)
            .map(|dir| println!("CEF ready: {}", dir.display())),
        Cmd::Manifest(a) => manifest::run(&a),
        Cmd::Sign(a) => signing::sign(&a),
        Cmd::SigningKey(a) => signing::create(&a),
        Cmd::Version => {
            println!("{}", version::read()?.full);
            Ok(())
        }
    }
}
