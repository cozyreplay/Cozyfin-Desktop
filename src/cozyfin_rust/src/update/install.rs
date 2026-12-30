//! How this copy of the app takes an update, for the ways it is shipped.

use std::path::{Path, PathBuf};

use super::UpdateError;
#[cfg(any(windows, target_os = "macos"))]
use super::staging::{Applied, Staging};

/// A copy of the app that can replace itself. A Flatpak and a copy built from
/// source are not among them: whatever installed those updates them.
#[derive(Clone, Debug)]
pub enum Install {
    /// The running app stays mounted from the file its name is taken from.
    #[cfg(target_os = "linux")]
    AppImage(PathBuf),
    /// The unzipped folder of a Windows release.
    #[cfg(windows)]
    Folder(Staging),
    #[cfg(target_os = "macos")]
    Bundle { staging: Staging, app: PathBuf },
}

impl Install {
    #[cfg(target_os = "linux")]
    pub fn detect() -> Option<Self> {
        // An AppImage passes these on to every program started from it, so
        // they are about this one only when it runs from that mount.
        let mount = std::env::var_os("APPDIR")?;
        let running = std::env::current_exe().ok()?;
        let mount = Path::new(&mount).canonicalize().ok()?;
        let image = PathBuf::from(std::env::var_os("APPIMAGE")?);
        running
            .starts_with(mount)
            .then(|| image.canonicalize().ok().map(Self::AppImage))?
    }

    #[cfg(windows)]
    pub fn detect() -> Option<Self> {
        if built_from_source() {
            return None;
        }
        let exe = std::env::current_exe().ok()?;
        Some(Self::Folder(Staging::new(exe.parent()?.to_owned())))
    }

    #[cfg(target_os = "macos")]
    pub fn detect() -> Option<Self> {
        if built_from_source() {
            return None;
        }
        let exe = std::env::current_exe().ok()?;
        let app = exe
            .ancestors()
            .find(|path| path.extension().is_some_and(|ext| ext == "app"))?;
        // Until a quarantined app is moved, macOS runs it from a read-only copy.
        if app
            .components()
            .any(|part| part.as_os_str() == "AppTranslocation")
        {
            return None;
        }
        Some(Self::Bundle {
            staging: Staging::new(app.parent()?.to_owned()),
            app: app.to_owned(),
        })
    }

    /// Makes room for the download and names the file it goes in. That is on
    /// the file system of the app, so taking it later is a rename.
    pub fn prepare(&self) -> Result<PathBuf, UpdateError> {
        match self {
            #[cfg(target_os = "linux")]
            Self::AppImage(image) => {
                let Some(file) = image.file_name() else {
                    return Err(UpdateError::Install(std::io::ErrorKind::NotFound.into()));
                };
                let mut name = std::ffi::OsString::from(".");
                name.push(file);
                name.push(".update");
                Ok(image.with_file_name(name))
            }
            #[cfg(windows)]
            Self::Folder(staging) => {
                staging.prepare().map_err(UpdateError::Install)?;
                Ok(staging.archive())
            }
            #[cfg(target_os = "macos")]
            Self::Bundle { staging, .. } => {
                staging.prepare().map_err(UpdateError::Install)?;
                Ok(staging.archive())
            }
        }
    }

    /// Takes the verified `download`: the next start is the new version.
    pub fn finish(&self, download: &Path) -> Result<(), UpdateError> {
        match self {
            #[cfg(target_os = "linux")]
            Self::AppImage(image) => std::fs::metadata(image)
                .and_then(|old| std::fs::set_permissions(download, old.permissions()))
                .and_then(|()| std::fs::rename(download, image)),
            #[cfg(windows)]
            Self::Folder(staging) => {
                super::staging::unzip(download, &staging.unpacked()).and_then(|()| staging.finish())
            }
            #[cfg(target_os = "macos")]
            Self::Bundle { staging, app } => {
                unpack_bundle(download, &staging.unpacked(), app).and_then(|()| staging.finish())
            }
        }
        .map_err(UpdateError::Install)
    }

    /// Swaps in what an earlier run staged. Runs before CEF is initialized,
    /// and only in the instance that then starts the app.
    #[cfg(any(windows, target_os = "macos"))]
    pub fn apply_staged(&self) -> std::io::Result<Applied> {
        match self {
            #[cfg(windows)]
            Self::Folder(staging) => staging.apply(),
            #[cfg(target_os = "macos")]
            Self::Bundle { staging, .. } => staging.apply(),
        }
    }
}

/// Releases carry no pre-release version. A developer's build tree must not be
/// overwritten with one.
#[cfg(any(windows, target_os = "macos"))]
fn built_from_source() -> bool {
    cozyfin_cef::APP_VERSION.contains('-')
}

/// `ditto` keeps the bundle's links, permissions and signature. The bundle
/// takes the name the installed one was given.
#[cfg(target_os = "macos")]
fn unpack_bundle(archive: &Path, into: &Path, app: &Path) -> std::io::Result<()> {
    use std::io::Error;
    let unpacked = std::process::Command::new("/usr/bin/ditto")
        .args(["-x", "-k"])
        .arg(archive)
        .arg(into)
        .status()?;
    if !unpacked.success() {
        return Err(Error::other(format!("ditto ended with {unpacked}")));
    }
    let bundle = std::fs::read_dir(into)?
        .find_map(|entry| {
            let path = entry.ok()?.path();
            path.extension()
                .is_some_and(|ext| ext == "app")
                .then_some(path)
        })
        .ok_or_else(|| Error::other("the download holds no app"))?;
    let name = app
        .file_name()
        .ok_or_else(|| Error::other("the app has no name"))?;
    std::fs::rename(bundle, into.join(name))
}
