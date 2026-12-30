//! Composition root for the `Platform` backend: the only place that
//! decides which backend a build runs on, and when.
//!
//! Windows and macOS have exactly one backend, known at compile time;
//! Linux picks Wayland or X11 at runtime. That difference also dictates
//! ordering — see the two prepare functions.

use std::sync::Arc;

#[cfg(target_os = "linux")]
use cozyfin_platform_abi::{DisplayBackend, Platform};
use cozyfin_platform_abi::{PlatformInitError, PreparedPlatform};
use cozyfin_playback::CoordinatorHandle;

pub struct PreparedBackend {
    pub prepared: PreparedPlatform,
    #[cfg(target_os = "linux")]
    pub display: cozyfin_gpu_paint::DisplayServer,
}

/// Prepare the backend on OSes with a single compile-time backend
/// (Windows, macOS). Must run before CEF subprocess dispatch: CEF subprocesses
/// bail out of the browser-process flow but may still query the
/// platform. Linux has no early backend ([`prepare_from_cli`] runs there
/// instead).
#[cfg(not(target_os = "linux"))]
pub fn prepare_early(
    playback: CoordinatorHandle,
    router: Arc<cozyfin_input::Router>,
    #[cfg(target_os = "macos")] shell: crate::shell::ShellHandle,
) -> Result<PreparedBackend, PlatformInitError> {
    #[cfg(target_os = "windows")]
    let platform = cozyfin_windows::make_windows_platform(playback, router);
    #[cfg(target_os = "macos")]
    let platform =
        cozyfin_macos::make_macos_platform(playback, router, Arc::new(move || shell.open_about()));
    let prepared = PreparedPlatform::claim(platform)?;
    prepared.platform().early_init()?;
    Ok(PreparedBackend { prepared })
}

/// Prepare the backend on Linux, where Wayland vs X11 is chosen at
/// runtime from `--platform` / session env, with the display server
/// that choice names. Runs after logging init so the backend choice is
/// logged. `rt` is the shared runtime and `directories` where the process
/// keeps its files, which the X11 backend is constructed with. `playback` is the coordinator the backend reports to, `router`
/// takes the input it receives, and `display_refresh` the output's rate.
#[cfg(target_os = "linux")]
pub async fn prepare_from_cli(
    cli: &crate::cli::Cli,
    rt: &tokio::runtime::Handle,
    directories: &cozyfin_paths::Directories,
    playback: CoordinatorHandle,
    router: Arc<cozyfin_input::Router>,
    display_refresh: cozyfin_gpu_paint::DisplayRefresh,
) -> Result<PreparedBackend, PlatformInitError> {
    let backend = match cli.linux.platform {
        Some(cozyfin_linux_util::cli::PlatformArg::Wayland) => DisplayBackend::Wayland,
        Some(cozyfin_linux_util::cli::PlatformArg::X11) => DisplayBackend::X11,
        None => {
            let has_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
            let has_display = std::env::var_os("DISPLAY").is_some();
            if has_wayland || !has_display {
                DisplayBackend::Wayland
            } else {
                DisplayBackend::X11
            }
        }
    };

    // `early_started` is what the backend's `early_init` starts and
    // cannot itself wait for.
    let (p, early_started, display): (Box<dyn Platform>, _, _) = match backend {
        DisplayBackend::Wayland => {
            let paint = cli.linux.platform_paint.map(|p| match p {
                cozyfin_linux_util::cli::Paint::Dmabuf => cozyfin_wayland::WlPaintOverride::Dmabuf,
                cozyfin_linux_util::cli::Paint::Gpu => cozyfin_wayland::WlPaintOverride::Gpu,
                cozyfin_linux_util::cli::Paint::Shm => cozyfin_wayland::WlPaintOverride::Shm,
            });
            let (p, decorations_probed) = cozyfin_wayland::make_platform::make_wayland_platform(
                rt,
                paint,
                playback,
                router,
                display_refresh,
            );
            (
                p,
                Some(decorations_probed),
                cozyfin_gpu_paint::DisplayServer::Wayland,
            )
        }
        DisplayBackend::X11 => {
            let paint = cli.linux.platform_paint.map(|p| match p {
                cozyfin_linux_util::cli::Paint::Dmabuf => cozyfin_x11::X11PaintOverride::Dmabuf,
                cozyfin_linux_util::cli::Paint::Gpu => cozyfin_x11::X11PaintOverride::Gpu,
                cozyfin_linux_util::cli::Paint::Shm => cozyfin_x11::X11PaintOverride::Shm,
            });
            (
                cozyfin_x11::make_platform::make_x11_platform(
                    rt,
                    directories.clone(),
                    paint,
                    playback,
                    router,
                ),
                None,
                cozyfin_gpu_paint::DisplayServer::X11,
            )
        }
        _ => unreachable!(),
    };
    let prepared = PreparedPlatform::claim(p)?;
    prepared.platform().early_init()?;
    // Startup stays at this point until the probe has answered, as it did
    // inside `early_init` when that call could block.
    if let Some(early_started) = early_started {
        early_started.await?;
    }
    tracing::info!(target: "Main", "Display backend: {}",
        if backend == DisplayBackend::Wayland { "wayland" } else { "x11" });
    Ok(PreparedBackend { prepared, display })
}
