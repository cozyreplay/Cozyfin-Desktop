//! Wayland-backend `Platform::init` / `Platform::cleanup` body.

use std::ffi::c_void;

use cozyfin_linux_util::egl;

use crate::paint_override::WlPaintOverride;

// =====================================================================
// FFI declarations consumed during init/cleanup.
// =====================================================================

use cozyfin_linux_util::dmabuf_probe::cozyfin_wl_dmabuf_probe;

// =====================================================================
// Helpers
// =====================================================================

fn dmabuf_available(native_display: *mut c_void) -> Result<bool, String> {
    let egl = egl::load()?;
    let display = unsafe { egl.get_display(native_display.cast()) }
        .ok_or("EGL has no display for the Wayland connection")?;
    egl.initialize(display)
        .map_err(|e| format!("EGL initialization: {e}"))?;
    let available = unsafe { cozyfin_wl_dmabuf_probe("wayland", display.as_ptr()) };
    let terminated = egl
        .terminate(display)
        .map_err(|e| format!("EGL termination: {e}"));
    available.and_then(|available| terminated.map(|()| available))
}

/// The paint path to use: the one `--platform-paint` requests, otherwise
/// dmabuf where `probe` confirms it and gpu everywhere else.
///
/// A probe that fails leaves dmabuf unconfirmed, which is no reason to end the
/// app when nobody asked for dmabuf: gpu does not depend on it.
fn resolve_paint(
    requested: Option<WlPaintOverride>,
    probe: impl FnOnce() -> Result<bool, String>,
) -> Result<WlPaintOverride, String> {
    match requested {
        Some(WlPaintOverride::Dmabuf) => {
            if probe()? {
                Ok(WlPaintOverride::Dmabuf)
            } else {
                Err("--platform-paint=dmabuf is unavailable on this display".into())
            }
        }
        Some(requested) => Ok(requested),
        None => Ok(match probe() {
            Ok(true) => WlPaintOverride::Dmabuf,
            Ok(false) => WlPaintOverride::Gpu,
            Err(e) => {
                tracing::warn!("dmabuf probe failed, using gpu paint: {e}");
                WlPaintOverride::Gpu
            }
        }),
    }
}

// =====================================================================
// init / cleanup
// =====================================================================

pub fn init(
    rt: &'static crate::runtime::WlRuntime,
    gpu: std::sync::Arc<cozyfin_gpu_paint::Surfaces>,
) -> Result<WlPaintOverride, cozyfin_platform_abi::PlatformInitError> {
    use WlPaintOverride as Req;
    use cozyfin_platform_abi::PlatformInitError as Error;
    let display = crate::app_conn::app_display(rt)
        .map_err(|e| Error::backend("Wayland display acquisition", e))?
        .as_ptr();

    // Prepare the input layer first so its xkb context is ready before
    // any seat_caps wires up keyboard listeners that need xkb.
    crate::input_lifecycle::lifecycle_init(rt, display)
        .map_err(|e| Error::backend("Wayland input", e))?;

    let mut core = unsafe { crate::wl_state::init(rt, display) }
        .map_err(|e| Error::backend("Wayland core initialization", e))?;

    let compositor_takes_dmabuf = core.dmabuf.is_some();
    let resolved = resolve_paint(rt.paint_request(), || {
        if compositor_takes_dmabuf {
            dmabuf_available(display)
        } else {
            tracing::info!("paint: the compositor has no zwp_linux_dmabuf_v1");
            Ok(false)
        }
    })
    .map_err(|e| Error::backend("Wayland paint", e))?;
    match resolved {
        Req::Dmabuf => tracing::info!("paint: EGL/GBM dmabuf shared texture"),
        Req::Gpu => tracing::info!("paint: Vulkan WSI pixel-upload"),
        Req::Shm => tracing::info!("paint: using wl_shm"),
    }

    if resolved == Req::Gpu {
        core.install_gpu_paint(gpu);
    }

    rt.set_core(core)
        .map_err(|()| Error::backend("Wayland core installation", "already initialized"))?;

    let menu = rt
        .start_menu()
        .map_err(|e| Error::backend("Wayland menus", e))?;
    cozyfin_platform_abi::MenuHost::warm(menu);

    Ok(resolved)
}

pub fn cleanup(
    rt: &'static crate::runtime::WlRuntime,
) -> Result<(), cozyfin_platform_abi::DetachError> {
    use cozyfin_platform_abi::DetachError;
    // KDE palette: KWin atomically drops the palette object with the
    // window. The scheme file is unlinked separately via
    // kde_palette::post_window_cleanup after mpv tears down the surface.
    rt.selections().cleanup();
    // Must precede root_window::cleanup: the menu's teardown ops go through
    // the root thread's queue.
    let menu = rt
        .menu()
        .map_or(Ok(()), cozyfin_platform_abi::MenuHost::shutdown)
        .map_err(|e| DetachError::new("Wayland menu shutdown", e));
    // Stop the app-owned toplevel thread before mpv's VO-teardown roundtrip;
    // otherwise it holds a wl_display read barrier and the roundtrip hangs when
    // no video ever played (a quiet display never wakes its poll).
    let root = crate::root_window::cleanup(rt);
    let input = rt
        .input()
        .map_or(Ok(()), crate::input::InputThread::shutdown);
    // WlState lives until process exit.
    DetachError::first([menu, root, input])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_request_only_a_confirmed_probe_selects_dmabuf() {
        assert_eq!(
            resolve_paint(None, || Ok(true)),
            Ok(WlPaintOverride::Dmabuf)
        );
        assert_eq!(resolve_paint(None, || Ok(false)), Ok(WlPaintOverride::Gpu));
        assert_eq!(
            resolve_paint(None, || Err("no libgbm".into())),
            Ok(WlPaintOverride::Gpu)
        );
    }

    #[test]
    fn requested_dmabuf_reports_why_it_is_unavailable() {
        let requested = Some(WlPaintOverride::Dmabuf);
        assert_eq!(
            resolve_paint(requested, || Err("no libgbm".into())),
            Err("no libgbm".into())
        );
        assert!(resolve_paint(requested, || Ok(false)).is_err());
    }

    #[test]
    fn requested_gpu_and_shm_do_not_probe() {
        for requested in [WlPaintOverride::Gpu, WlPaintOverride::Shm] {
            assert_eq!(
                resolve_paint(Some(requested), || Err("probed".into())),
                Ok(requested)
            );
        }
    }
}
