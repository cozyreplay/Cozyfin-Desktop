//! Wayland backend impl of [`cozyfin_platform_abi::Platform`].
//!
//! This is the crate's ABI adapter: raw pointers, `c_int` dimensions, and
//! opaque `SurfaceHandle`s from the Platform trait are converted here into
//! the crate's domain types before reaching any internal module. The factory
//! returns the concrete type; `cozyfin_app_main` boxes it as `Box<dyn Platform>`
//! before handing it to `cozyfin_platform_abi::PreparedPlatform::claim`.

#![allow(non_snake_case)]
// The Platform trait carries raw pointers for non-paint entry points;
// trait impls forward them unchanged to unsafe FFI fns.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::ffi::{c_int, c_void};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::paint_override::WlPaintOverride;
use crate::runtime::WlRuntime;
use crate::wl_ops;

use cozyfin_platform_abi::LocalBoxFuture;
use cozyfin_platform_abi::cursor::CursorShape;
pub use cozyfin_platform_abi::{
    CozyfinRect, DisplayBackend, IdleInhibitLevel, OnText, PaintFrame, Platform, PlatformError,
    PlatformInitError, Presented, ResizeGate, SurfaceHandle, SurfaceSize, TitlebarControls,
    Visibility, VisibilityCommit, WindowDecorations, WindowOwner,
};

// =====================================================================
// Backend
// =====================================================================

/// The compositor-driven window controls the app-drawn titlebar reaches.
pub struct WaylandTitlebar {
    rt: &'static WlRuntime,
}

impl TitlebarControls for WaylandTitlebar {
    fn minimize(&self) {
        self.rt.root().set_minimized();
    }

    fn toggle_maximize(&self) {
        self.rt.root().toggle_maximize();
    }

    fn start_move(&self) {
        self.rt.root().start_move(self.rt.seat());
    }

    fn start_resize(&self, edge: c_int) {
        self.rt
            .root()
            .start_resize(self.rt.seat(), edge.cast_unsigned());
    }
}

use cozyfin_linux_util::open_url::WaylandDisplay;

pub struct WaylandPlatform {
    runtime: &'static WlRuntime,
    mpv_host: crate::mpv_host::WaylandMpvHost,
    media_sink: cozyfin_linux_util::mpris::MprisSink,
    dbus: std::sync::Arc<cozyfin_linux_util::dbus::Dbus>,
    xdg_open: cozyfin_linux_util::open_url::XdgOpen,
    window_source: crate::window_source::WaylandWindowSource,
    titlebar: WaylandTitlebar,
    shared_texture: AtomicBool,
    primary: crate::selection::WlPrimary,
    main_thread: cozyfin_platform_abi::MainThreadPark,
}

impl WaylandPlatform {
    #[must_use]
    pub fn new(
        rt: &tokio::runtime::Handle,
        paint_request: Option<WlPaintOverride>,
        playback: cozyfin_playback::CoordinatorHandle,
        router: std::sync::Arc<cozyfin_input::Router>,
        refresh: cozyfin_gpu_paint::DisplayRefresh,
    ) -> Self {
        let runtime = WlRuntime::install(paint_request, router, playback.clone(), refresh);
        let dbus = std::sync::Arc::new(cozyfin_linux_util::dbus::Dbus::default());
        Self {
            runtime,
            mpv_host: crate::mpv_host::WaylandMpvHost::new(runtime),
            xdg_open: cozyfin_linux_util::open_url::XdgOpen::new(rt.clone()),
            media_sink: cozyfin_linux_util::mpris::MprisSink::new(
                playback,
                std::sync::Arc::clone(&dbus),
            ),
            dbus,
            window_source: crate::window_source::WaylandWindowSource::new(runtime),
            titlebar: WaylandTitlebar { rt: runtime },
            shared_texture: AtomicBool::new(true),
            primary: crate::selection::WlPrimary { rt: runtime },
            main_thread: cozyfin_platform_abi::MainThreadPark::default(),
        }
    }

    const fn rt(&self) -> &'static WlRuntime {
        self.runtime
    }
}

impl Platform for WaylandPlatform {
    fn display(&self) -> DisplayBackend {
        DisplayBackend::Wayland
    }

    /// A preference among the available options only — availability itself is
    /// protocol-derived in [`Self::window_decoration_options`].
    fn default_window_decorations(&self) -> WindowDecorations {
        cozyfin_linux_util::default_window_decorations()
    }

    fn window_decoration_options(&self) -> cozyfin_platform_abi::DecorationOptions {
        cozyfin_platform_abi::DecorationOptions::with_server(
            cfg!(feature = "kde-palette") && self.rt().titlebar_palette_advertised(),
        )
    }

    fn early_init(&self) -> Result<(), PlatformInitError> {
        self.rt()
            .probe_decorations()
            .map_err(|e| PlatformInitError::backend("Wayland decoration probe", e))
    }

    fn init<'a>(
        &'a self,
        _access: &'a cozyfin_platform_abi::LifecycleAccess,
        rt: &'a tokio::runtime::Handle,
        gpu: std::sync::Arc<cozyfin_gpu_paint::Surfaces>,
        _mpv: *mut c_void,
    ) -> LocalBoxFuture<'a, Result<(), cozyfin_platform_abi::PlatformInitError>> {
        Box::pin(async move {
            if crate::lifecycle::init(self.rt(), gpu)? != WlPaintOverride::Dmabuf {
                self.set_shared_texture_unsupported();
            }
            self.dbus
                .start(rt)
                .map_err(|e| PlatformInitError::backend("D-Bus start", e))
        })
    }

    fn cleanup<'a>(
        &'a self,
        _access: &'a cozyfin_platform_abi::LifecycleAccess,
    ) -> LocalBoxFuture<'a, Result<(), cozyfin_platform_abi::DetachError>> {
        Box::pin(async move {
            let dbus = self.dbus.stop().await;
            let released = crate::lifecycle::cleanup(self.rt());
            cozyfin_platform_abi::DetachError::first([dbus, released])
        })
    }

    fn post_window_cleanup(
        &self,
        _access: &cozyfin_platform_abi::LifecycleAccess,
    ) -> Result<(), cozyfin_platform_abi::HostReleaseError> {
        // Every release runs, and the error carries every one that failed.
        cozyfin_platform_abi::DetachError::first([
            self.rt()
                .proxy()
                .stop()
                .map_err(|e| cozyfin_platform_abi::DetachError::new("mpv proxy socket removal", e)),
            #[cfg(feature = "kde-palette")]
            crate::kde_palette::post_window_cleanup(self.rt()).map_err(|e| {
                cozyfin_platform_abi::DetachError::new("titlebar color scheme removal", e)
            }),
        ])
        .map_err(|e| cozyfin_platform_abi::HostReleaseError::new("window host", e))
    }

    fn alloc_web_overlay(&self) -> Result<SurfaceHandle, cozyfin_platform_abi::AllocError> {
        wl_ops::alloc_surface(self.rt(), cozyfin_platform_abi::Overlay::Web)
            .map(|p| SurfaceHandle::from_ptr(p.cast::<c_void>()))
    }

    fn alloc_shell_overlay(&self) -> Result<SurfaceHandle, cozyfin_platform_abi::AllocError> {
        wl_ops::alloc_surface(self.rt(), cozyfin_platform_abi::Overlay::Shell)
            .map(|p| SurfaceHandle::from_ptr(p.cast::<c_void>()))
    }

    fn free_surface(&self, s: SurfaceHandle) -> Result<(), cozyfin_platform_abi::DetachError> {
        wl_ops::free_surface(
            self.rt(),
            s.as_ptr().cast::<crate::wl_state::PlatformSurface>(),
        )
    }

    fn surface_present<'a>(
        &self,
        s: SurfaceHandle,
        frame: PaintFrame<'a>,
    ) -> Result<Presented, PaintFrame<'a>> {
        wl_ops::present(
            self.rt(),
            s.as_ptr().cast::<crate::wl_state::PlatformSurface>(),
            frame,
        )
    }

    fn surface_resize(&self, _s: SurfaceHandle, _size: SurfaceSize) {}

    fn surface_window_target(
        &self,
        s: SurfaceHandle,
    ) -> Option<cozyfin_platform_abi::WindowTarget> {
        wl_ops::window_target(
            self.rt(),
            s.as_ptr().cast::<crate::wl_state::PlatformSurface>(),
        )
    }

    fn set_surface_visibility(&self, s: SurfaceHandle, visibility: Visibility) -> VisibilityCommit {
        wl_ops::set_visibility(
            self.rt(),
            s.as_ptr().cast::<crate::wl_state::PlatformSurface>(),
            visibility,
        )
    }

    fn menu_delivery(
        &self,
        _kind: cozyfin_platform_abi::MenuKind,
    ) -> cozyfin_platform_abi::MenuDelivery<'_> {
        cozyfin_platform_abi::MenuDelivery::Host(self.rt().menu_host())
    }

    fn mpv_host(&self) -> &dyn cozyfin_platform_abi::MpvHost {
        &self.mpv_host
    }

    fn media_session(&self) -> &dyn cozyfin_platform_abi::MediaSink {
        &self.media_sink
    }

    fn cef_paths(&self) -> std::io::Result<cozyfin_platform_abi::CefPaths> {
        cozyfin_linux_util::cef_paths()
    }

    // the compositor creates nothing; the app owns the app window
    fn window_owner(&self) -> WindowOwner<'_> {
        WindowOwner::App(&self.window_source)
    }

    // the compositor's configure is the one authority for the window's size
    fn resize_gate(&self) -> Option<&dyn ResizeGate> {
        None
    }

    fn titlebar_controls(&self) -> Option<&dyn TitlebarControls> {
        Some(&self.titlebar)
    }

    // the compositor places and sizes the window; nothing client-side
    // constrains saved geometry
    fn clamp_window_geometry(
        &self,
        g: &cozyfin_platform_abi::WindowGeometry,
    ) -> Result<cozyfin_platform_abi::PlacedGeometry, cozyfin_platform_abi::geometry::ClampError>
    {
        Ok(g.on_primary())
    }

    // the Wayland event loop runs on its own thread; the app main thread has
    // nothing to drain
    fn run_main_loop(&self) -> cozyfin_platform_abi::LocalBoxFuture<'_, ()> {
        Box::pin(self.main_thread.released())
    }

    fn wake_main_loop(&self) {
        self.main_thread.release();
    }

    fn pump(&self) {}

    // platform init, which resolves shared-texture support, has ended by then;
    // mpv's window needs nothing from the main thread
    fn cef_init_precedes_mpv_window(&self) -> bool {
        true
    }

    fn set_fullscreen(&self, v: bool) -> Result<(), PlatformError> {
        self.rt().root().set_fullscreen(v);
        Ok(())
    }

    fn toggle_fullscreen(&self) -> Result<(), PlatformError> {
        self.rt().root().toggle_fullscreen();
        Ok(())
    }

    fn scale(&self) -> Result<cozyfin_platform_abi::Scale, cozyfin_platform_abi::WindowStateError> {
        Ok(self.rt().window().scale())
    }

    fn display_scale(
        &self,
        at: Option<cozyfin_platform_abi::WindowPos>,
    ) -> Result<cozyfin_platform_abi::Scale, PlatformError> {
        crate::scale_probe::probe_scale(crate::scale_probe::ProbeTarget::at(at))
            .map(crate::scale::Scale120::scale)
            .map_err(|e| PlatformError::new("output scale probe", e))
    }

    // the compositor tells no client where its window is
    fn window_position(
        &self,
    ) -> Result<Option<cozyfin_platform_abi::WindowPlacement>, cozyfin_platform_abi::WindowStateError>
    {
        Ok(None)
    }

    fn set_cursor(&self, shape: CursorShape) -> Result<(), PlatformError> {
        self.rt()
            .input()
            .map(|input| input.set_cursor(shape))
            .ok_or_else(|| PlatformError::new("cursor", "the input thread is not running"))
    }

    fn set_idle_inhibit(&self, level: IdleInhibitLevel) -> Result<(), PlatformError> {
        self.dbus
            .inhibit(level)
            .map_err(|e| PlatformError::new("idle inhibit", e))
    }

    fn follow_theme_color(
        &self,
        _rt: &tokio::runtime::Handle,
        mut theme_color: tokio::sync::watch::Receiver<cozyfin_color::Rgb>,
    ) -> Result<(), PlatformError> {
        theme_color.mark_changed();
        self.rt().root().follow_theme_color(theme_color);
        Ok(())
    }

    fn window_decorations_supported(&self) -> bool {
        self.window_decoration_options().has_choice()
    }

    fn effective_decorations(&self) -> cozyfin_platform_abi::EffectiveDecorations {
        self.rt().root().effective_decorations()
    }

    fn set_titlebar_present(&self, present: bool) -> Result<(), PlatformError> {
        self.rt()
            .window()
            .set_titlebar_present(self.rt(), present)
            .map_err(|e| PlatformError::new("titlebar presence", e))
    }

    fn shared_texture_supported(&self) -> bool {
        self.shared_texture.load(Ordering::Acquire)
    }

    fn set_shared_texture_unsupported(&self) {
        self.shared_texture.store(false, Ordering::Release);
    }

    fn clipboard_read_text_async(&self, on_done: OnText) -> Result<(), PlatformError> {
        self.rt()
            .selections()
            .read_text_async(crate::selection::Kind::Clipboard, on_done)
            .map_err(|e| PlatformError::new("clipboard read", e))
    }

    fn clipboard_write_text(&self, text: &str) -> Result<(), PlatformError> {
        self.rt()
            .selections()
            .write_text(crate::selection::Kind::Clipboard, text)
            .map_err(|e| PlatformError::new("clipboard write", e))
    }

    fn primary_selection(&self) -> Option<&dyn cozyfin_platform_abi::PrimarySelection> {
        self.rt()
            .selections()
            .primary_available()
            .then_some(&self.primary as &dyn cozyfin_platform_abi::PrimarySelection)
    }

    /// jellyfin-web pastes by injection only where another client may read
    /// this seat's clipboard without focus; elsewhere `frame.Paste()` is the
    /// only path that reaches the page.
    fn web_paste_reads_clipboard(&self) -> bool {
        self.rt().selections().data_control_advertised()
    }

    fn open_external_url(&self, url: &url::Url) -> Result<(), PlatformError> {
        let display = self
            .rt()
            .proxy()
            .upstream_display_name()
            .map_or(WaylandDisplay::Unset, WaylandDisplay::Set);
        self.xdg_open.open(url.as_str(), display);
        Ok(())
    }

    fn open_path(&self, path: &std::path::Path) -> Result<(), PlatformError> {
        let display = self
            .rt()
            .proxy()
            .upstream_display_name()
            .map_or(WaylandDisplay::Unset, WaylandDisplay::Set);
        self.xdg_open.open(path, display);
        Ok(())
    }
}

/// Build a boxed Wayland platform. Called from `cozyfin_app_main` on Linux when
/// the selected backend is Wayland.
pub fn make_wayland_platform(
    rt: &tokio::runtime::Handle,
    paint_request: Option<WlPaintOverride>,
    playback: cozyfin_playback::CoordinatorHandle,
    router: std::sync::Arc<cozyfin_input::Router>,
    refresh: cozyfin_gpu_paint::DisplayRefresh,
) -> (
    Box<dyn Platform>,
    impl Future<Output = Result<(), PlatformInitError>>,
) {
    let platform = WaylandPlatform::new(rt, paint_request, playback, router, refresh);
    let runtime = platform.rt();
    let decorations_probed = async move {
        runtime
            .decorations_probed()
            .await
            .map_err(|e| PlatformInitError::backend("Wayland decoration probe", e))
    };
    (Box::new(platform), decorations_probed)
}
