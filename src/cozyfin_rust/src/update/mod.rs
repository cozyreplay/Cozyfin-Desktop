//! Keeps the app up to date from the releases published on GitHub.
//!
//! A release carries a `latest.json` ([`manifest`]) that GitHub serves as a
//! plain download, so nothing here uses the GitHub API or its request limit.
//! The work blocks, so it has a thread of its own: commands reach it over a
//! channel and its [`Status`] is published on a watch.

mod install;
mod manifest;
mod relaunch;
#[cfg(any(windows, target_os = "macos", test))]
mod staging;

use std::fs::File;
use std::io::{self, Write};
use std::path::Path;

use cozyfin_config::{CurrentSettings, Settings};
use cozyfin_playback::Shutdown;
use ring::signature::{ED25519, UnparsedPublicKey};
use semver::Version;
use sha2::{Digest as _, Sha256};
use tokio::sync::{mpsc, watch};
use url::Url;

pub use install::Install;
use manifest::{Asset, Manifest};
pub use relaunch::Relaunch;
#[cfg(any(windows, target_os = "macos"))]
pub use staging::Applied;

/// The newest release's manifest. A build may name another one, to try the
/// updater out before a release or to serve a fork.
const MANIFEST_URL: &str = match option_env!("COZYFIN_UPDATE_MANIFEST_URL") {
    Some(url) => url,
    None => "https://github.com/cozyreplay/Cozyfin-Desktop/releases/latest/download/latest.json",
};
/// Verifies the manifest's signature. The other half is with the project's
/// owner, not at GitHub, so access to the repository is not enough to have an
/// update installed. `cargo xtask signing-key` made it.
const SIGNING_KEY: &[u8] = include_bytes!("signing-key.pub");
/// Where someone whose copy cannot replace itself finds the newest release.
pub const RELEASE_PAGE: &str = "https://github.com/cozyreplay/Cozyfin-Desktop/releases/latest";

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("no release has been published yet")]
    NoRelease,
    #[error("the update server could not be reached: {0}")]
    Request(#[from] ureq::Error),
    #[error("the new version is not signed yet")]
    Unsigned,
    #[error("the update's signature is not Cozyfin's, so it was refused")]
    Signature,
    #[error("the update information cannot be read: {0}")]
    Manifest(#[from] serde_json::Error),
    #[error("the update information names an unusable file: {0:?}")]
    AssetName(String),
    #[error("address: {0}")]
    Url(#[from] url::ParseError),
    #[error("the download failed: {0}")]
    Download(#[source] io::Error),
    #[error("the download is damaged and was not installed")]
    Damaged,
    #[error("the update could not be installed: {0}")]
    Install(#[source] io::Error),
}

/// How a found update gets onto this machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    /// The app downloads and installs it.
    InApp,
    /// The user takes it from the release page.
    ByHand,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Unchecked,
    Checking,
    /// This is the newest version.
    Current,
    Available(Version, Delivery),
    Downloading {
        version: Version,
        percent: u64,
    },
    Installing(Version),
    /// The next start is this version.
    Ready(Version),
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Command {
    Check,
    Install,
}

/// What pressing the update button led to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pressed {
    Handled,
    OpenReleasePage,
}

/// The updater as the settings panel sees it.
#[derive(Clone)]
pub struct Updates {
    commands: mpsc::UnboundedSender<Command>,
    status: watch::Receiver<Status>,
    restart: watch::Sender<bool>,
    shutdown: Shutdown,
}

impl Updates {
    /// Starts the updater. It looks for a new version at once when automatic
    /// updates are on.
    ///
    /// Its thread is not joined: a download may be waiting on the network when
    /// the app closes, and one that is cut off is never installed.
    ///
    /// # Errors
    ///
    /// Fails when the thread or its runtime cannot be created.
    pub fn start(
        settings: CurrentSettings,
        install: Option<Install>,
        restart: watch::Sender<bool>,
        shutdown: Shutdown,
    ) -> io::Result<Self> {
        let (commands, received) = mpsc::unbounded_channel();
        let (publish, status) = watch::channel(Status::Unchecked);
        let runtime = tokio::runtime::Builder::new_current_thread().build()?;
        let worker = Worker {
            manifest_url: MANIFEST_URL,
            signing_key: SIGNING_KEY,
            running: cozyfin_cef::APP_VERSION,
            settings,
            install,
            status: publish,
            found: None,
        };
        std::thread::Builder::new()
            .name("cozyfin-updater".to_owned())
            .spawn(move || runtime.block_on(worker.serve(received)))?;
        Ok(Self {
            commands,
            status,
            restart,
            shutdown,
        })
    }

    #[must_use]
    pub fn status(&self) -> Status {
        self.status.borrow().clone()
    }

    #[must_use]
    pub fn changes(&self) -> watch::Receiver<Status> {
        self.status.clone()
    }

    /// Does what the button offers in the present status, which is nothing
    /// while the updater is at work.
    #[must_use]
    pub fn press(&self) -> Pressed {
        let command = match self.status() {
            Status::Unchecked | Status::Current | Status::Failed(_) => Command::Check,
            Status::Available(_, Delivery::InApp) => Command::Install,
            Status::Available(_, Delivery::ByHand) => return Pressed::OpenReleasePage,
            Status::Ready(_) => {
                self.restart.send_replace(true);
                self.shutdown.request();
                return Pressed::Handled;
            }
            Status::Checking | Status::Downloading { .. } | Status::Installing(_) => {
                return Pressed::Handled;
            }
        };
        if self.commands.send(command).is_err() {
            tracing::error!(target: "Main", "updater: its thread has ended");
        }
        Pressed::Handled
    }

    /// An updater that stays in `status` and does nothing.
    #[cfg(test)]
    pub(crate) fn testing(status: Status) -> Self {
        Self {
            commands: mpsc::unbounded_channel().0,
            status: watch::channel(status).1,
            restart: watch::Sender::new(false),
            shutdown: Shutdown::new().0,
        }
    }
}

/// The updater's thread.
struct Worker {
    manifest_url: &'static str,
    signing_key: &'static [u8],
    running: &'static str,
    settings: CurrentSettings,
    install: Option<Install>,
    status: watch::Sender<Status>,
    /// The update last offered, for the press that installs it.
    found: Option<(Version, Asset)>,
}

impl Worker {
    async fn serve(mut self, mut commands: mpsc::UnboundedReceiver<Command>) {
        if self.settings.read(Settings::automatic_updates) {
            self.run(Command::Check);
        }
        while let Some(command) = commands.recv().await {
            self.run(command);
        }
    }

    fn run(&mut self, command: Command) {
        // Presses made before the status they led to was seen.
        if matches!(*self.status.borrow(), Status::Ready(_)) {
            return;
        }
        let outcome = match command {
            Command::Check => self.check(),
            Command::Install => self.install(),
        };
        let status = outcome.unwrap_or_else(|error| {
            tracing::warn!(target: "Main", "update: {error}");
            Status::Failed(error.to_string())
        });
        self.status.send_replace(status);
    }

    /// Each wait on the network is held to the connection timeout the user set.
    fn agent(&self) -> ureq::Agent {
        let wait = Some(self.settings.read(Settings::connect_timeout));
        ureq::Agent::config_builder()
            .https_only(self.manifest_url.starts_with("https://"))
            .timeout_resolve(wait)
            .timeout_connect(wait)
            .timeout_recv_response(wait)
            .timeout_per_read(wait)
            .build()
            .into()
    }

    /// The file at `url`, or `None` when the release has no such file.
    fn read(&self, url: &str) -> Result<Option<Vec<u8>>, UpdateError> {
        match self.agent().get(url).call() {
            Err(ureq::Error::StatusCode(404)) => Ok(None),
            response => Ok(Some(response?.body_mut().read_to_vec()?)),
        }
    }

    fn check(&mut self) -> Result<Status, UpdateError> {
        self.status.send_replace(Status::Checking);
        let json = self
            .read(self.manifest_url)?
            .ok_or(UpdateError::NoRelease)?;
        let signature = self
            .read(&format!("{}.sig", self.manifest_url))?
            .ok_or(UpdateError::Unsigned)?;
        // It covers the downloads as well: the manifest holds their checksums.
        UnparsedPublicKey::new(&ED25519, self.signing_key)
            .verify(&json, &signature)
            .map_err(|_| UpdateError::Signature)?;
        let manifest = Manifest::parse(&json)?;
        // The build script takes it from the crate version, which is one.
        if Version::parse(self.running).is_ok_and(|running| manifest.version <= running) {
            tracing::info!(target: "Main", "update: {} is the newest version", self.running);
            return Ok(Status::Current);
        }
        tracing::info!(target: "Main", "update: {} is available", manifest.version);
        let asset = manifest.asset(&manifest::system()).cloned();
        let (Some(asset), Some(_)) = (asset, &self.install) else {
            return Ok(Status::Available(manifest.version, Delivery::ByHand));
        };
        self.found = Some((manifest.version.clone(), asset));
        if self.settings.read(Settings::automatic_updates) {
            self.install()
        } else {
            Ok(Status::Available(manifest.version, Delivery::InApp))
        }
    }

    fn install(&self) -> Result<Status, UpdateError> {
        let (Some((version, asset)), Some(install)) = (&self.found, &self.install) else {
            return Ok(Status::Unchecked);
        };
        let file = install.prepare()?;
        let taken = self.download(version, asset, &file).and_then(|()| {
            self.status
                .send_replace(Status::Installing(version.clone()));
            install.finish(&file)
        });
        if taken.is_err()
            && let Err(error) = std::fs::remove_file(&file)
            && error.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(target: "Main", "update: removing the download: {error}");
        }
        taken?;
        tracing::info!(target: "Main", "update: {version} is installed for the next start");
        Ok(Status::Ready(version.clone()))
    }

    fn download(&self, version: &Version, asset: &Asset, to: &Path) -> Result<(), UpdateError> {
        let progress = |percent| {
            let next = Status::Downloading {
                version: version.clone(),
                percent,
            };
            self.status.send_if_modified(|status| {
                let changed = *status != next;
                *status = next;
                changed
            });
        };
        progress(0);
        let url = Url::parse(self.manifest_url)?.join(&asset.name)?;
        let mut response = self.agent().get(url.as_str()).call()?;
        let mut checked = Checked {
            file: File::create(to).map_err(UpdateError::Install)?,
            hash: Sha256::new(),
            size: 0,
            expected: asset.size,
            progress,
        };
        io::copy(&mut response.body_mut().as_reader(), &mut checked)
            .map_err(UpdateError::Download)?;
        checked.file.sync_all().map_err(UpdateError::Install)?;
        if checked.size == asset.size && hex(&checked.hash.finalize()) == asset.sha256 {
            Ok(())
        } else {
            Err(UpdateError::Damaged)
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<Vec<_>>()
        .concat()
}

/// A download on its way to its file, hashed and measured as it passes.
struct Checked<P> {
    file: File,
    hash: Sha256,
    size: u64,
    expected: u64,
    progress: P,
}

impl<P: FnMut(u64)> Write for Checked<P> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let written = self.file.write(bytes)?;
        self.hash.update(&bytes[..written]);
        self.size += written as u64;
        if self.size > self.expected {
            return Err(io::Error::other("it is larger than the release says"));
        }
        (self.progress)(self.size * 100 / self.expected);
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

#[cfg(test)]
mod tests;
