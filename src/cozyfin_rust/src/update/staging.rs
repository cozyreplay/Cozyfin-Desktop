//! An update that waits beside the app until nothing runs from it.
//!
//! Windows keeps the files of a running program in place, and CEF starts its
//! helpers from the installed files throughout a run. So a download is unpacked
//! next to the app, and the next start swaps it in before CEF is initialized.

use std::io;
use std::path::{Path, PathBuf};

const DIRECTORY: &str = ".cozyfin-update";

/// The files of an update and the directory they belong in.
#[derive(Clone, Debug)]
pub struct Staging {
    root: PathBuf,
}

/// What a start found staged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Applied {
    Nothing,
    /// The app's files are now those of the update.
    Update,
}

impl Staging {
    pub const fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn directory(&self) -> PathBuf {
        self.root.join(DIRECTORY)
    }

    fn old(&self) -> PathBuf {
        self.directory().join("old")
    }

    /// Present only once everything in [`Self::unpacked`] is complete.
    fn marker(&self) -> PathBuf {
        self.directory().join("ready")
    }

    /// Where the download is unpacked, each entry as it is named in the root.
    pub fn unpacked(&self) -> PathBuf {
        self.directory().join("new")
    }

    pub fn archive(&self) -> PathBuf {
        self.directory().join("download.zip")
    }

    /// Makes room for a new update, dropping what an earlier one left.
    pub fn prepare(&self) -> io::Result<()> {
        remove(&self.directory())?;
        std::fs::create_dir_all(self.unpacked())
    }

    /// The unpacked files are complete: the next start takes them.
    pub fn finish(&self) -> io::Result<()> {
        std::fs::remove_file(self.archive())?;
        std::fs::write(self.marker(), [])
    }

    /// Swaps in a finished update. On an error every file is back where it was,
    /// and the update is given up so later starts do not repeat it.
    pub fn apply(&self) -> io::Result<Applied> {
        if !self.marker().try_exists()? {
            remove(&self.directory())?;
            return Ok(Applied::Nothing);
        }
        let mut moved = Vec::new();
        let swapped = self.swap(&mut moved);
        if swapped.is_err() {
            for (from, to) in moved.iter().rev() {
                std::fs::rename(to, from)?;
            }
        }
        std::fs::remove_file(self.marker())?;
        swapped.map(|()| Applied::Update)
    }

    /// Records each move it makes in `moved`.
    fn swap(&self, moved: &mut Vec<(PathBuf, PathBuf)>) -> io::Result<()> {
        let old = self.old();
        std::fs::create_dir_all(&old)?;
        let mut rename = |from: PathBuf, to: PathBuf| {
            std::fs::rename(&from, &to)?;
            moved.push((from, to));
            io::Result::Ok(())
        };
        for entry in std::fs::read_dir(self.unpacked())? {
            let entry = entry?;
            let installed = self.root.join(entry.file_name());
            if installed.try_exists()? {
                rename(installed.clone(), old.join(entry.file_name()))?;
            }
            rename(entry.path(), installed)?;
        }
        Ok(())
    }
}

fn remove(directory: &Path) -> io::Result<()> {
    match std::fs::remove_dir_all(directory) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Unpacks the zip of a Windows release.
#[cfg(any(windows, test))]
pub fn unzip(archive: &Path, into: &Path) -> io::Result<()> {
    zip::ZipArchive::new(std::fs::File::open(archive)?)
        .and_then(|mut zip| zip.extract(into))
        .map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    /// An installed app with an unpacked, unfinished update beside it.
    fn installed() -> (tempfile::TempDir, Staging) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("app.exe"), "old").unwrap();
        std::fs::write(root.join("mine.txt"), "mine").unwrap();
        std::fs::create_dir(root.join("locales")).unwrap();
        std::fs::write(root.join("locales/en.pak"), "old").unwrap();

        let staging = Staging::new(root.to_owned());
        staging.prepare().unwrap();
        let mut zip = zip::ZipWriter::new(std::fs::File::create(staging.archive()).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        for name in ["app.exe", "added.dll", "locales/en.pak"] {
            zip.start_file(name, options).unwrap();
            zip.write_all(b"new").unwrap();
        }
        zip.finish().unwrap();
        unzip(&staging.archive(), &staging.unpacked()).unwrap();
        (dir, staging)
    }

    fn read(root: &Path, name: &str) -> String {
        std::fs::read_to_string(root.join(name)).unwrap()
    }

    #[test]
    fn a_finished_update_replaces_its_files_and_leaves_the_rest() {
        let (dir, staging) = installed();
        staging.finish().unwrap();
        assert_eq!(staging.apply().unwrap(), Applied::Update);
        for name in ["app.exe", "added.dll", "locales/en.pak"] {
            assert_eq!(read(dir.path(), name), "new", "{name}");
        }
        assert_eq!(read(dir.path(), "mine.txt"), "mine");

        // The start after that clears the replaced files away.
        assert_eq!(staging.apply().unwrap(), Applied::Nothing);
        assert!(!staging.directory().exists());
    }

    #[test]
    fn an_unfinished_update_is_dropped() {
        let (dir, staging) = installed();
        assert_eq!(staging.apply().unwrap(), Applied::Nothing);
        assert_eq!(read(dir.path(), "app.exe"), "old");
        assert!(!staging.directory().exists());
    }

    #[test]
    fn a_swap_that_fails_puts_every_file_back() {
        let (dir, staging) = installed();
        staging.finish().unwrap();
        // A directory in the way of one replaced file makes its move fail.
        std::fs::create_dir_all(staging.old().join("app.exe/x")).unwrap();
        assert!(staging.apply().is_err());
        assert_eq!(read(dir.path(), "app.exe"), "old");
        assert_eq!(read(dir.path(), "locales/en.pak"), "old");
        assert!(!dir.path().join("added.dll").exists());
        assert_eq!(staging.apply().unwrap(), Applied::Nothing);
    }
}
