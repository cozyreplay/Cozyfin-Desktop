use std::sync::Weak;

use cozyfin_config::{CurrentSettings, Settings};
use cozyfin_platform_abi::PlatformError;
use tokio::sync::watch;

use crate::web_overlay::{Overlay, WebOverlay};

/// Creates the browser once the first-run setup is finished. The page is given
/// its settings when its browser is created, so one created earlier would be
/// drawn without the choices the setup is there to make.
pub struct WebSetup {
    overlay: Weak<Overlay>,
    settings: watch::Receiver<Settings>,
}

impl WebSetup {
    pub(crate) fn new(overlay: Weak<Overlay>, settings: &CurrentSettings) -> Self {
        Self {
            overlay,
            settings: settings.subscribe(),
        }
    }

    pub(crate) async fn run(mut self) {
        let finished = self
            .settings
            .wait_for(|settings| !settings.first_run_setup_pending())
            .await
            .is_ok();
        if !finished {
            return;
        }
        let Some(overlay) = self.overlay.upgrade() else {
            return;
        };
        let Some(platform) = overlay.platform() else {
            return;
        };
        if let Err(error) = WebOverlay::from(overlay).sync(&platform) {
            platform.failed(PlatformError::new("web overlay sync", error));
        }
    }
}
