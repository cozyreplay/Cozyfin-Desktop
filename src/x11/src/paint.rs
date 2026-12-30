//! The X11 paint tier: how overlay frames reach their windows.

use cozyfin_gpu_paint::Surfaces;

use crate::paint_override::X11PaintOverride;
use crate::x11_state::AlreadyInitialized;

#[derive(Debug, thiserror::Error)]
pub enum PaintTierError {
    #[error("dmabuf probe: {0}")]
    Probe(String),
    #[error("--platform-paint=dmabuf is not available on this display")]
    DmabufUnavailable,
    #[error("paint tier: {0}")]
    Stored(#[from] AlreadyInitialized),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaintTier {
    Dmabuf,
    Gpu,
    Shm,
}

impl PaintTier {
    /// The tier the display supports, or the one `--platform-paint` requests.
    ///
    /// Probes the EGL of the X display `DISPLAY` names, so it runs while that
    /// is still the real server.
    pub fn resolve(
        gpu: &Surfaces,
        requested: Option<X11PaintOverride>,
    ) -> Result<Self, PaintTierError> {
        // `can_import_shared` covers only our device; CEF's producer is
        // broken on NVIDIA proprietary X11.
        let tier = Self::choose(requested, || {
            Ok(gpu.can_import_shared() && cef_dmabuf_producer_ok()?)
        })?;
        match tier {
            Self::Dmabuf => tracing::info!("paint: dmabuf import"),
            Self::Gpu => tracing::info!("paint: GPU pixel-upload"),
            Self::Shm => tracing::info!("paint: using SHM"),
        }
        Ok(tier)
    }

    /// A probe that fails leaves dmabuf unconfirmed, which is no reason to end
    /// the app when nobody asked for dmabuf: gpu does not depend on it.
    fn choose(
        requested: Option<X11PaintOverride>,
        probe: impl FnOnce() -> Result<bool, PaintTierError>,
    ) -> Result<Self, PaintTierError> {
        match requested {
            Some(X11PaintOverride::Shm) => Ok(Self::Shm),
            Some(X11PaintOverride::Gpu) => Ok(Self::Gpu),
            Some(X11PaintOverride::Dmabuf) => {
                if probe()? {
                    Ok(Self::Dmabuf)
                } else {
                    Err(PaintTierError::DmabufUnavailable)
                }
            }
            None => Ok(match probe() {
                Ok(true) => Self::Dmabuf,
                Ok(false) => Self::Gpu,
                Err(e) => {
                    tracing::warn!("{e}; using gpu paint");
                    Self::Gpu
                }
            }),
        }
    }
}

fn cef_dmabuf_producer_ok() -> Result<bool, PaintTierError> {
    unsafe {
        cozyfin_linux_util::dmabuf_probe::cozyfin_wl_dmabuf_probe("x11", std::ptr::null_mut())
    }
    .map_err(PaintTierError::Probe)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failed() -> Result<bool, PaintTierError> {
        Err(PaintTierError::Probe("no libgbm".into()))
    }

    #[test]
    fn without_a_request_only_a_confirmed_probe_selects_dmabuf() {
        assert!(matches!(
            PaintTier::choose(None, || Ok(true)),
            Ok(PaintTier::Dmabuf)
        ));
        assert!(matches!(
            PaintTier::choose(None, || Ok(false)),
            Ok(PaintTier::Gpu)
        ));
        assert!(matches!(
            PaintTier::choose(None, failed),
            Ok(PaintTier::Gpu)
        ));
    }

    #[test]
    fn requested_dmabuf_reports_why_it_is_unavailable() {
        let requested = Some(X11PaintOverride::Dmabuf);
        assert!(matches!(
            PaintTier::choose(requested, failed),
            Err(PaintTierError::Probe(_))
        ));
        assert!(matches!(
            PaintTier::choose(requested, || Ok(false)),
            Err(PaintTierError::DmabufUnavailable)
        ));
    }

    #[test]
    fn requested_gpu_and_shm_do_not_probe() {
        assert!(matches!(
            PaintTier::choose(Some(X11PaintOverride::Gpu), failed),
            Ok(PaintTier::Gpu)
        ));
        assert!(matches!(
            PaintTier::choose(Some(X11PaintOverride::Shm), failed),
            Ok(PaintTier::Shm)
        ));
    }
}
