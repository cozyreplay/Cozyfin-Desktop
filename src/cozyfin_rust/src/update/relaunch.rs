//! Starting the app again as it was started.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Command;

/// The command line and environment this run began with. Startup changes the
/// environment for CEF and mpv, and the next run must not inherit that.
#[derive(Debug)]
pub struct Relaunch {
    program: std::io::Result<PathBuf>,
    args: Vec<OsString>,
    env: Vec<(OsString, OsString)>,
}

impl Relaunch {
    /// Must run before anything changes the environment.
    #[must_use]
    pub fn capture() -> Self {
        Self {
            program: std::env::current_exe(),
            args: std::env::args_os().skip(1).collect(),
            env: std::env::vars_os().collect(),
        }
    }

    /// Starts the app once this one has let go of what only one may hold.
    ///
    /// # Errors
    ///
    /// Fails when the program cannot be named or started.
    pub fn start(self, install: Option<&super::Install>) -> std::io::Result<()> {
        let (program, env) = match install {
            #[cfg(target_os = "linux")]
            Some(super::Install::AppImage(image)) => (
                image.clone(),
                without_mount(self.env, std::env::var_os("APPDIR")),
            ),
            _ => (self.program?, self.env),
        };
        Command::new(program)
            .args(self.args)
            .env_clear()
            .envs(env)
            .spawn()
            .map(drop)
    }
}

/// `env` without the library directories `AppRun` put in front: they are in the
/// mount that ends with this process.
#[cfg(target_os = "linux")]
fn without_mount(
    mut env: Vec<(OsString, OsString)>,
    mount: Option<OsString>,
) -> Vec<(OsString, OsString)> {
    let Some(mount) = mount else {
        return env;
    };
    for (_, value) in env.iter_mut().filter(|(name, _)| name == "LD_LIBRARY_PATH") {
        let kept: Vec<_> = std::env::split_paths(&*value)
            .filter(|path| !path.starts_with(&mount))
            .collect();
        *value = std::env::join_paths(kept).unwrap_or_default();
    }
    env.retain(|(name, value)| name != "LD_LIBRARY_PATH" || !value.is_empty());
    env
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn only_the_mounts_libraries_are_left_out() {
        let env = |libraries: &str| vec![("LD_LIBRARY_PATH".into(), libraries.into())];
        let mount = || Some("/tmp/.mount_a".into());
        assert_eq!(
            without_mount(
                env("/tmp/.mount_a/usr/lib:/tmp/.mount_a/usr/bin:/opt/x"),
                mount()
            ),
            env("/opt/x")
        );
        assert_eq!(without_mount(env("/tmp/.mount_a/usr/lib"), mount()), []);
        assert_eq!(without_mount(env("/opt/x"), None), env("/opt/x"));
    }
}
