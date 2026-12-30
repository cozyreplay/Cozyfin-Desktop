use cozyfin_paths::Directories;
use cozyfin_platform_abi::{
    LogicalSize, PhysicalSize, ScreenName, WindowDecorations, WindowPlacement, WindowPos,
};
use serde::{Deserialize, Deserializer, Serialize};
use std::fs;
use std::path::PathBuf;
use std::thread::JoinHandle;
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::watch;

mod hardware_decode;
pub use hardware_decode::{Hwdec, UnknownHwdec, hwdec_options};

const DEVICE_NAME_MAX: usize = 64;

/// How long a connection attempt may take, in whole seconds; see
/// `dev/requirements/startup-and-caching.md`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ConnectTimeout(u64);

impl ConnectTimeout {
    const MIN: u64 = 1;
    const MAX: u64 = 60;

    fn clamped(seconds: u64) -> Self {
        Self(seconds.clamp(Self::MIN, Self::MAX))
    }
}

impl Default for ConnectTimeout {
    fn default() -> Self {
        Self(30)
    }
}

#[derive(Clone, Debug, Default)]
pub struct CozyfinWindowGeometry {
    pub logical: Option<LogicalSize>,
    pub physical: Option<PhysicalSize>,
    pub placement: Option<WindowPlacement>,
    pub maximized: bool,
    pub fullscreen: bool,
}

#[derive(Clone, Debug, Default)]
struct SettingsData {
    server_url: String,
    hwdec: Hwdec,
    audio_passthrough: String,
    audio_channels: String,
    log_level: String,
    device_name: String,
    window: CozyfinWindowGeometry,
    chrome: Chrome,
    audio_exclusive: bool,
    disable_gpu_compositing: bool,
    force_transcoding: bool,
    episode_click: EpisodeClick,
    page_theme: PageTheme,
    profile_click: ProfileClick,
    show_tracks: ShowTracks,
    first_run_setup: FirstRunSetup,
    connect_timeout: ConnectTimeout,
    clock: Clock,
    clock_side: ClockSide,
    updates: Updates,
}

/// Whether the choices offered on the first start have been made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum FirstRunSetup {
    Pending,
    /// A settings file that says nothing of it is from an install already in
    /// use.
    #[default]
    Done,
}

/// What clicking an episode does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum EpisodeClick {
    Details,
    #[default]
    Play,
}

impl EpisodeClick {
    const fn switched(on: bool) -> Self {
        if on { Self::Play } else { Self::Details }
    }
}

/// What clicking a profile on the sign-in page does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum ProfileClick {
    /// Whatever jellyfin-web does.
    Standard,
    /// Signs in at once when the profile has no password.
    #[default]
    Passwordless,
}

impl ProfileClick {
    const fn switched(on: bool) -> Self {
        if on {
            Self::Passwordless
        } else {
            Self::Standard
        }
    }
}

/// What becomes of the audio and subtitle tracks chosen for a show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum ShowTracks {
    Forget,
    /// The show's other episodes play with them.
    #[default]
    Remember,
}

impl ShowTracks {
    const fn switched(on: bool) -> Self {
        if on { Self::Remember } else { Self::Forget }
    }
}

/// Whose styles the web page is drawn with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum PageTheme {
    /// The server's theme, with the server's and the user's custom CSS.
    #[default]
    Server,
    /// `CozyTheme` alone; custom CSS is kept but not applied.
    Cozy,
}

impl PageTheme {
    const fn switched(on: bool) -> Self {
        if on { Self::Cozy } else { Self::Server }
    }
}

/// The corner of the page `CozyTheme`'s clock is drawn in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClockSide {
    Left,
    #[default]
    Right,
}

/// Whether `CozyTheme` draws a clock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Clock {
    Hidden,
    #[default]
    Shown,
}

impl Clock {
    const fn switched(on: bool) -> Self {
        if on { Self::Shown } else { Self::Hidden }
    }
}

/// The clock as the web page is told of it.
#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
enum PageClock {
    Off,
    Left,
    Right,
}

/// Whether new versions are looked for and installed without being asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Updates {
    OnRequest,
    #[default]
    Automatic,
}

impl Updates {
    const fn switched(on: bool) -> Self {
        if on { Self::Automatic } else { Self::OnRequest }
    }
}

/// How the window's frame and the page's scrollbar are drawn.
#[derive(Clone, Debug)]
struct Chrome {
    transparent_titlebar: bool,
    decorations: Option<WindowDecorations>,
    hide_scrollbar: bool,
}

impl Default for Chrome {
    fn default() -> Self {
        Self {
            transparent_titlebar: true,
            decorations: None,
            hide_scrollbar: true,
        }
    }
}

impl Chrome {
    const fn overlay(&mut self, file: &SettingsFile) {
        if let Some(v) = file.transparent_titlebar {
            self.transparent_titlebar = v;
        }
        if let Some(v) = file.window_decorations {
            self.decorations = Some(v);
        }
        if let Some(v) = file.hide_scrollbar {
            self.hide_scrollbar = v;
        }
    }
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
struct SettingsFile {
    #[serde(skip_serializing_if = "Option::is_none")]
    server_url: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none")]
    window_width: Option<i32>,

    #[serde(skip_serializing_if = "Option::is_none")]
    window_height: Option<i32>,

    #[serde(skip_serializing_if = "Option::is_none")]
    window_logical_width: Option<i32>,

    #[serde(skip_serializing_if = "Option::is_none")]
    window_logical_height: Option<i32>,

    #[serde(skip_serializing_if = "Option::is_none")]
    window_x: Option<i32>,

    #[serde(skip_serializing_if = "Option::is_none")]
    window_y: Option<i32>,

    #[serde(skip_serializing_if = "Option::is_none")]
    window_screen: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none")]
    window_maximized: Option<bool>,

    #[serde(skip_serializing_if = "Option::is_none")]
    window_fullscreen: Option<bool>,

    /// Written while the first start's choices are still to be made, so that
    /// closing the app before making them asks again.
    #[serde(skip_serializing_if = "Option::is_none")]
    first_run_setup_pending: Option<bool>,

    #[serde(skip_serializing_if = "Option::is_none")]
    click_to_play_episodes: Option<bool>,

    #[serde(skip_serializing_if = "Option::is_none")]
    cozy_theme: Option<bool>,

    #[serde(skip_serializing_if = "Option::is_none")]
    passwordless_sign_in: Option<bool>,

    #[serde(skip_serializing_if = "Option::is_none")]
    remember_show_tracks: Option<bool>,

    #[serde(skip_serializing_if = "Option::is_none")]
    hwdec: Option<Hwdec>,

    #[serde(skip_serializing_if = "Option::is_none")]
    audio_passthrough: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none")]
    audio_exclusive: Option<bool>,

    #[serde(skip_serializing_if = "Option::is_none")]
    audio_channels: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none")]
    disable_gpu_compositing: Option<bool>,

    #[serde(skip_serializing_if = "Option::is_none")]
    transparent_titlebar: Option<bool>,

    #[serde(skip_serializing_if = "Option::is_none")]
    log_level: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none")]
    force_transcoding: Option<bool>,

    #[serde(
        deserialize_with = "window_decorations",
        skip_serializing_if = "Option::is_none"
    )]
    window_decorations: Option<WindowDecorations>,

    #[serde(skip_serializing_if = "Option::is_none")]
    hide_scrollbar: Option<bool>,

    #[serde(skip_serializing_if = "Option::is_none")]
    device_name: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none")]
    connect_timeout_seconds: Option<u64>,

    #[serde(skip_serializing_if = "Option::is_none")]
    cozy_clock: Option<bool>,

    #[serde(skip_serializing_if = "Option::is_none")]
    cozy_clock_side: Option<ClockSide>,

    #[serde(skip_serializing_if = "Option::is_none")]
    automatic_updates: Option<bool>,
}

fn window_decorations<'de, D>(deserializer: D) -> Result<Option<WindowDecorations>, D::Error>
where
    D: Deserializer<'de>,
{
    let name = Option::<String>::deserialize(deserializer)?;
    name.map(|name| {
        WindowDecorations::parse(&name).ok_or_else(|| {
            serde::de::Error::unknown_variant(&name, &["csd", "server", "serverThemed"])
        })
    })
    .transpose()
}

/// The settings blob the web UI parses. `windowDecorations` is absent:
/// resolving its effective value needs the Platform default, unavailable in
/// the CEF renderer where this is built.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CliSettings<'a> {
    hwdec: Hwdec,
    episode_click: EpisodeClick,
    page_theme: PageTheme,
    profile_click: ProfileClick,
    show_tracks: ShowTracks,
    window_fullscreen: bool,

    #[serde(skip_serializing_if = "Option::is_none")]
    audio_passthrough: Option<&'a str>,

    #[serde(skip_serializing_if = "Option::is_none")]
    audio_exclusive: Option<bool>,

    #[serde(skip_serializing_if = "Option::is_none")]
    audio_channels: Option<&'a str>,

    #[serde(skip_serializing_if = "Option::is_none")]
    disable_gpu_compositing: Option<bool>,

    #[serde(skip_serializing_if = "Option::is_none")]
    transparent_titlebar: Option<bool>,

    #[serde(skip_serializing_if = "Option::is_none")]
    log_level: Option<&'a str>,

    force_transcoding: bool,

    hide_scrollbar: bool,

    #[serde(skip_serializing_if = "Option::is_none")]
    device_name: Option<&'a str>,

    device_name_default: String,

    connect_timeout_seconds: u64,

    cozy_clock: PageClock,

    hwdec_options: &'static [&'static str],
}

impl SettingsData {
    fn overlay(&mut self, file: SettingsFile) -> Result<(), UnusableGeometry> {
        self.chrome.overlay(&file);
        if let Some(v) = file.server_url {
            self.server_url = v;
        }
        if let Some(v) = file.hwdec {
            self.hwdec = v;
        }
        if let Some(v) = file.audio_passthrough {
            self.audio_passthrough = v;
        }
        if let Some(v) = file.audio_channels {
            self.audio_channels = v;
        }
        if let Some(v) = file.log_level {
            self.log_level = v;
        }
        if let Some(mut v) = file.device_name {
            truncate_device_name(&mut v);
            self.device_name = v;
        }
        if let Some(v) = file.connect_timeout_seconds {
            self.connect_timeout = ConnectTimeout::clamped(v);
        }
        if let Some(v) = file.cozy_clock {
            self.clock = Clock::switched(v);
        }
        if let Some(v) = file.cozy_clock_side {
            self.clock_side = v;
        }
        match (file.window_width, file.window_height) {
            (None, None) => {}
            (Some(w), Some(h)) if w > 0 && h > 0 => {
                self.window.physical = Some(PhysicalSize { w, h });
            }
            _ => return Err(UnusableGeometry::PhysicalSize),
        }
        match (file.window_logical_width, file.window_logical_height) {
            (None, None) => {}
            (Some(w), Some(h)) if w > 0 && h > 0 => {
                self.window.logical = Some(LogicalSize { w, h });
            }
            _ => return Err(UnusableGeometry::LogicalSize),
        }
        let screen = file
            .window_screen
            .map(|name| ScreenName::new(name).ok_or(UnusableGeometry::Screen))
            .transpose()?;
        match (file.window_x, file.window_y) {
            (None, None) if screen.is_some() => return Err(UnusableGeometry::Screen),
            (None, None) => {}
            (Some(x), Some(y)) => {
                self.window.placement = Some(WindowPlacement::new(screen, WindowPos { x, y }));
            }
            (Some(_), None) | (None, Some(_)) => return Err(UnusableGeometry::Position),
        }
        if let Some(v) = file.window_maximized {
            self.window.maximized = v;
        }
        if let Some(v) = file.window_fullscreen {
            self.window.fullscreen = v;
        }
        if let Some(v) = file.first_run_setup_pending {
            self.first_run_setup = if v {
                FirstRunSetup::Pending
            } else {
                FirstRunSetup::Done
            };
        }
        if let Some(v) = file.click_to_play_episodes {
            self.episode_click = EpisodeClick::switched(v);
        }
        if let Some(v) = file.cozy_theme {
            self.page_theme = PageTheme::switched(v);
        }
        if let Some(v) = file.passwordless_sign_in {
            self.profile_click = ProfileClick::switched(v);
        }
        if let Some(v) = file.remember_show_tracks {
            self.show_tracks = ShowTracks::switched(v);
        }
        if let Some(v) = file.automatic_updates {
            self.updates = Updates::switched(v);
        }
        if let Some(v) = file.audio_exclusive {
            self.audio_exclusive = v;
        }
        if let Some(v) = file.disable_gpu_compositing {
            self.disable_gpu_compositing = v;
        }
        if let Some(v) = file.force_transcoding {
            self.force_transcoding = v;
        }
        Ok(())
    }

    fn to_file(&self) -> SettingsFile {
        SettingsFile {
            server_url: Some(self.server_url.clone()),
            window_width: self.window.physical.map(|s| s.w),
            window_height: self.window.physical.map(|s| s.h),
            window_logical_width: self.window.logical.map(|s| s.w),
            window_logical_height: self.window.logical.map(|s| s.h),
            window_x: self.window.placement.as_ref().map(|p| p.position().x),
            window_y: self.window.placement.as_ref().map(|p| p.position().y),
            window_screen: self
                .window
                .placement
                .as_ref()
                .and_then(WindowPlacement::screen)
                .map(|s| s.as_str().to_owned()),
            window_maximized: Some(self.window.maximized),
            window_fullscreen: self.window.fullscreen.then_some(true),
            first_run_setup_pending: (self.first_run_setup == FirstRunSetup::Pending)
                .then_some(true),
            click_to_play_episodes: (self.episode_click != EpisodeClick::default())
                .then_some(false),
            cozy_theme: (self.page_theme == PageTheme::Cozy).then_some(true),
            passwordless_sign_in: (self.profile_click != ProfileClick::default()).then_some(false),
            remember_show_tracks: (self.show_tracks != ShowTracks::default()).then_some(false),
            hwdec: (self.hwdec != Hwdec::default()).then_some(self.hwdec),
            audio_passthrough: (!self.audio_passthrough.is_empty())
                .then(|| self.audio_passthrough.clone()),
            audio_exclusive: self.audio_exclusive.then_some(true),
            audio_channels: (!self.audio_channels.is_empty()).then(|| self.audio_channels.clone()),
            disable_gpu_compositing: self.disable_gpu_compositing.then_some(true),
            transparent_titlebar: (!self.chrome.transparent_titlebar).then_some(false),
            log_level: (!self.log_level.is_empty()).then(|| self.log_level.clone()),
            force_transcoding: self.force_transcoding.then_some(true),
            window_decorations: self.chrome.decorations,
            hide_scrollbar: (!self.chrome.hide_scrollbar).then_some(false),
            device_name: (!self.device_name.is_empty()).then(|| self.device_name.clone()),
            connect_timeout_seconds: (self.connect_timeout != ConnectTimeout::default())
                .then_some(self.connect_timeout.0),
            cozy_clock: (self.clock != Clock::default()).then_some(false),
            cozy_clock_side: (self.clock_side != ClockSide::default()).then_some(self.clock_side),
            automatic_updates: (self.updates != Updates::default()).then_some(false),
        }
    }

    fn cli_json(&self) -> Result<String, SettingsError> {
        let view = CliSettings {
            hwdec: self.hwdec,
            episode_click: self.episode_click,
            page_theme: self.page_theme,
            profile_click: self.profile_click,
            show_tracks: self.show_tracks,
            window_fullscreen: self.window.fullscreen,
            audio_passthrough: (!self.audio_passthrough.is_empty())
                .then_some(self.audio_passthrough.as_str()),
            audio_exclusive: self.audio_exclusive.then_some(true),
            audio_channels: (!self.audio_channels.is_empty())
                .then_some(self.audio_channels.as_str()),
            disable_gpu_compositing: self.disable_gpu_compositing.then_some(true),
            transparent_titlebar: (!self.chrome.transparent_titlebar).then_some(false),
            log_level: (!self.log_level.is_empty()).then_some(self.log_level.as_str()),
            force_transcoding: self.force_transcoding,
            hide_scrollbar: self.chrome.hide_scrollbar,
            device_name: (!self.device_name.is_empty()).then_some(self.device_name.as_str()),
            device_name_default: default_device_name()?,
            connect_timeout_seconds: self.connect_timeout.0,
            cozy_clock: match (self.clock, self.clock_side) {
                (Clock::Hidden, _) => PageClock::Off,
                (Clock::Shown, ClockSide::Left) => PageClock::Left,
                (Clock::Shown, ClockSide::Right) => PageClock::Right,
            },
            hwdec_options: hwdec_options(),
        };
        serde_json::to_string(&view).map_err(SettingsError::Encode)
    }
}

/// The settings read from their file, with every change made since.
pub struct Settings {
    data: SettingsData,
    /// The file they were read from and are saved to.
    path: PathBuf,
}

/// The settings as they are now, shared by everything that reads or changes
/// them. Every clone names the same settings.
#[derive(Clone)]
pub struct CurrentSettings {
    values: watch::Sender<Settings>,
    saves: UnboundedSender<SaveRequest>,
}

impl CurrentSettings {
    /// Reads the settings as they are now. They cannot change until `read`
    /// returns, and nothing it returns can hold them.
    pub fn read<T>(&self, read: impl FnOnce(&Settings) -> T) -> T {
        read(&self.values.borrow())
    }

    /// Follows every change made to the settings from now on.
    #[must_use]
    pub fn subscribe(&self) -> watch::Receiver<Settings> {
        self.values.subscribe()
    }

    /// Changes the settings and saves them.
    ///
    /// # Errors
    /// Fails once the writer has ended.
    pub fn change(&self, change: impl FnOnce(&mut Settings)) -> Result<(), SettingsError> {
        self.values.send_modify(change);
        self.save()
    }

    /// Saves the settings as they are now.
    ///
    /// # Errors
    /// Fails once the writer has ended.
    pub fn save(&self) -> Result<(), SettingsError> {
        self.saves
            .send(SaveRequest::Save)
            .map_err(|_ended| SettingsError::WorkerStopped)
    }
}

enum SaveRequest {
    Save,
    Stop,
}

/// Owns the settings file: the only writer of it, on a thread of its own. Saves
/// requested while a write runs are written as one, the newest.
pub struct SettingsWriter {
    current: CurrentSettings,
    worker: JoinHandle<()>,
}

impl SettingsWriter {
    /// `on_failure` takes each failed save, on the writer's thread. The writer
    /// goes on to the saves requested after it.
    ///
    /// # Errors
    /// Fails when the writer's runtime or thread cannot be created.
    pub fn start(
        settings: Settings,
        on_failure: impl Fn(SettingsError) + Send + 'static,
    ) -> Result<Self, SettingsError> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .map_err(SettingsError::WorkerRuntime)?;
        let (values, newest) = watch::channel(settings);
        let (saves, requested) = unbounded_channel();
        let worker = std::thread::Builder::new()
            .name("settings-writer".into())
            .spawn(move || runtime.block_on(write_requested(requested, newest, on_failure)))
            .map_err(SettingsError::WorkerThread)?;
        Ok(Self {
            current: CurrentSettings { values, saves },
            worker,
        })
    }

    #[must_use]
    pub fn current(&self) -> CurrentSettings {
        self.current.clone()
    }

    /// Writes the saves requested so far, then ends the writer. Later requests
    /// fail.
    ///
    /// # Errors
    /// Fails when the writer's thread panicked.
    pub fn stop(self) -> Result<(), SettingsError> {
        let stopping = self.current.saves.send(SaveRequest::Stop);
        self.worker
            .join()
            .map_err(|_panic| SettingsError::WorkerPanicked)?;
        stopping.map_err(|_ended| SettingsError::WorkerStopped)
    }
}

async fn write_requested(
    mut requested: UnboundedReceiver<SaveRequest>,
    newest: watch::Receiver<Settings>,
    on_failure: impl Fn(SettingsError),
) {
    let mut unsaved = false;
    loop {
        // Waits only with nothing left to write.
        let request = if unsaved {
            requested.try_recv().ok()
        } else {
            match requested.recv().await {
                Some(request) => Some(request),
                None => return,
            }
        };
        match request {
            Some(SaveRequest::Save) => unsaved = true,
            // What was requested before the close is still received.
            Some(SaveRequest::Stop) => requested.close(),
            None => {
                unsaved = false;
                if let Err(error) = write_newest(&newest) {
                    on_failure(error);
                }
            }
        }
    }
}

fn write_newest(newest: &watch::Receiver<Settings>) -> Result<(), SettingsError> {
    // Released before the write, so no change waits for the disk.
    let (path, file) = {
        let settings = newest.borrow();
        (settings.path.clone(), settings.data.to_file())
    };
    let mut text = serde_json::to_string_pretty(&file).map_err(SettingsError::Encode)?;
    text.push('\n');
    cozyfin_paths::write_atomic(&path, text.as_bytes())
        .map_err(|source| SettingsError::Write { path, source })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum UnusableGeometry {
    #[error("windowWidth and windowHeight are not one positive size")]
    PhysicalSize,
    #[error("windowLogicalWidth and windowLogicalHeight are not one positive size")]
    LogicalSize,
    #[error("windowScreen names no screen that windowX and windowY are on")]
    Screen,
    #[error("only one of windowX and windowY is saved")]
    Position,
}

#[derive(Debug, thiserror::Error)]
#[error("this machine's name: {0}")]
pub struct DeviceNameError(#[from] std::env::VarError);

#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error("config directory: {0}")]
    Directory(#[source] std::io::Error),
    #[error("settings read from {}: {source}", path.display())]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("settings in {}: {source}", path.display())]
    Malformed {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error("settings in {}: {source}", path.display())]
    Geometry {
        path: PathBuf,
        source: UnusableGeometry,
    },
    #[error(transparent)]
    DeviceName(#[from] DeviceNameError),
    #[error("settings encoding: {0}")]
    Encode(#[source] serde_json::Error),
    #[error("settings write to {}: {source}", path.display())]
    Write {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("settings writer runtime: {0}")]
    WorkerRuntime(#[source] std::io::Error),
    #[error("settings writer thread: {0}")]
    WorkerThread(#[source] std::io::Error),
    #[error("the settings writer has stopped")]
    WorkerStopped,
    #[error("the settings writer panicked")]
    WorkerPanicked,
}

macro_rules! string_accessors {
    ($getter:ident, $setter:ident) => {
        #[must_use]
        pub fn $getter(&self) -> &str {
            &self.data.$getter
        }
        pub fn $setter(&mut self, v: &str) {
            self.data.$getter = v.to_string();
        }
    };
}

macro_rules! bool_accessors {
    ($getter:ident, $setter:ident, $($field:ident).+) => {
        #[must_use]
        pub const fn $getter(&self) -> bool {
            self.data.$($field).+
        }
        pub const fn $setter(&mut self, v: bool) {
            self.data.$($field).+ = v;
        }
    };
}

impl Settings {
    /// Reads the settings file in the config directory. Missing keys keep their
    /// defaults, and so does every key when the file does not exist yet; the
    /// first-run setup is then pending.
    ///
    /// # Errors
    /// Fails when there is no config directory, or when the file cannot be read,
    /// contains invalid JSON, or holds a key whose value is not one the setting
    /// takes.
    pub fn load(directories: &Directories) -> Result<Self, SettingsError> {
        let path = directories
            .config_dir()
            .map_err(SettingsError::Directory)?
            .join("settings.json");
        let mut data = SettingsData::default();
        let contents = match fs::read_to_string(&path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                data.first_run_setup = FirstRunSetup::Pending;
                return Ok(Self { data, path });
            }
            Err(source) => return Err(SettingsError::Read { path, source }),
        };
        let file = match serde_json::from_str::<SettingsFile>(&contents) {
            Ok(file) => file,
            Err(source) => return Err(SettingsError::Malformed { path, source }),
        };
        match data.overlay(file) {
            Ok(()) => Ok(Self { data, path }),
            Err(source) => Err(SettingsError::Geometry { path, source }),
        }
    }

    string_accessors!(server_url, set_server_url);

    #[must_use]
    pub const fn hwdec(&self) -> Hwdec {
        self.data.hwdec
    }

    pub const fn set_hwdec(&mut self, v: Hwdec) {
        self.data.hwdec = v;
    }

    string_accessors!(audio_passthrough, set_audio_passthrough);
    string_accessors!(audio_channels, set_audio_channels);
    string_accessors!(log_level, set_log_level);

    #[must_use]
    pub fn device_name(&self) -> &str {
        &self.data.device_name
    }

    /// Setter for `device_name`.
    ///
    /// Trims and collapses whitespace, truncates to the
    /// server's 64-char `DeviceName` column limit, and clears the override when the
    /// result matches `platform_default` (so hostname changes propagate
    /// automatically on the next launch).
    pub fn set_device_name(&mut self, raw: &str, platform_default: &str) {
        self.data.device_name = normalize_device_name(raw, platform_default);
    }

    /// How long a connection attempt may take before it is called failed.
    #[must_use]
    pub const fn connect_timeout(&self) -> Duration {
        Duration::from_secs(self.data.connect_timeout.0)
    }

    /// Held to the range the setting takes.
    pub fn set_connect_timeout_seconds(&mut self, seconds: u64) {
        self.data.connect_timeout = ConnectTimeout::clamped(seconds);
    }

    bool_accessors!(audio_exclusive, set_audio_exclusive, audio_exclusive);
    bool_accessors!(
        transparent_titlebar,
        set_transparent_titlebar,
        chrome.transparent_titlebar
    );
    bool_accessors!(force_transcoding, set_force_transcoding, force_transcoding);

    /// The user's explicit decoration choice, unresolved; `None` when unset.
    #[must_use]
    pub const fn configured_window_decorations(&self) -> Option<WindowDecorations> {
        self.data.chrome.decorations
    }

    pub const fn set_window_decorations(&mut self, v: Option<WindowDecorations>) {
        self.data.chrome.decorations = v;
    }

    bool_accessors!(hide_scrollbar, set_hide_scrollbar, chrome.hide_scrollbar);
    #[must_use]
    pub fn click_to_play_episodes(&self) -> bool {
        self.data.episode_click == EpisodeClick::Play
    }

    pub const fn set_click_to_play_episodes(&mut self, v: bool) {
        self.data.episode_click = EpisodeClick::switched(v);
    }

    #[must_use]
    pub fn passwordless_sign_in(&self) -> bool {
        self.data.profile_click == ProfileClick::Passwordless
    }

    pub const fn set_passwordless_sign_in(&mut self, v: bool) {
        self.data.profile_click = ProfileClick::switched(v);
    }

    #[must_use]
    pub fn remember_show_tracks(&self) -> bool {
        self.data.show_tracks == ShowTracks::Remember
    }

    pub const fn set_remember_show_tracks(&mut self, v: bool) {
        self.data.show_tracks = ShowTracks::switched(v);
    }

    #[must_use]
    pub fn automatic_updates(&self) -> bool {
        self.data.updates == Updates::Automatic
    }

    pub const fn set_automatic_updates(&mut self, v: bool) {
        self.data.updates = Updates::switched(v);
    }

    #[must_use]
    pub fn cozy_theme(&self) -> bool {
        self.data.page_theme == PageTheme::Cozy
    }

    pub const fn set_cozy_theme(&mut self, v: bool) {
        self.data.page_theme = PageTheme::switched(v);
    }

    #[must_use]
    pub fn cozy_clock(&self) -> bool {
        self.data.clock == Clock::Shown
    }

    pub const fn set_cozy_clock(&mut self, v: bool) {
        self.data.clock = Clock::switched(v);
    }

    #[must_use]
    pub const fn cozy_clock_side(&self) -> ClockSide {
        self.data.clock_side
    }

    pub const fn set_cozy_clock_side(&mut self, v: ClockSide) {
        self.data.clock_side = v;
    }

    /// Whether the first start's choices are still to be made.
    #[must_use]
    pub fn first_run_setup_pending(&self) -> bool {
        self.data.first_run_setup == FirstRunSetup::Pending
    }

    pub const fn finish_first_run_setup(&mut self) {
        self.data.first_run_setup = FirstRunSetup::Done;
    }

    #[must_use]
    pub const fn window_geometry(&self) -> &CozyfinWindowGeometry {
        &self.data.window
    }

    pub fn set_window_geometry(&mut self, g: CozyfinWindowGeometry) {
        self.data.window = g;
    }

    /// # Errors
    /// Fails when this machine's name cannot be read or the settings cannot be
    /// encoded.
    pub fn cli_json(&self) -> Result<String, SettingsError> {
        self.data.cli_json()
    }
}

/// Clamp to the server's 64-byte `DeviceName` column, never splitting a
/// character.
fn truncate_device_name(s: &mut String) {
    if s.len() <= DEVICE_NAME_MAX {
        return;
    }
    let mut end = DEVICE_NAME_MAX;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s.truncate(end);
}

/// # Errors
/// Fails when the hostname is not Unicode.
#[cfg(unix)]
pub fn default_device_name() -> Result<String, DeviceNameError> {
    let mut s = gethostname::gethostname()
        .into_string()
        .map_err(std::env::VarError::NotUnicode)?;
    truncate_device_name(&mut s);
    Ok(s)
}

#[cfg(windows)]
pub fn default_device_name() -> Result<String, DeviceNameError> {
    let mut s = std::env::var("COMPUTERNAME")?;
    truncate_device_name(&mut s);
    Ok(s)
}

fn normalize_device_name(raw: &str, platform_default: &str) -> String {
    // Server's auth header parser preserves whitespace verbatim, so " foo "
    // would round-trip into the Devices table.
    let mut trimmed = String::with_capacity(raw.len());
    let mut in_space = true;
    for c in raw.chars() {
        let ws = matches!(c, ' ' | '\t' | '\r' | '\n' | '\u{0b}' | '\u{0c}');
        if ws {
            if !in_space {
                trimmed.push(' ');
            }
            in_space = true;
        } else {
            trimmed.push(c);
            in_space = false;
        }
    }
    if trimmed.ends_with(' ') {
        trimmed.pop();
    }
    truncate_device_name(&mut trimmed);
    if trimmed == platform_default {
        trimmed.clear();
    }
    trimmed
}

#[cfg(test)]
mod tests {
    use super::{
        LogicalSize, PhysicalSize, ScreenName, SettingsData, SettingsFile, UnusableGeometry,
        WindowDecorations, WindowPlacement, WindowPos, default_device_name, normalize_device_name,
    };

    const PLATFORM: &str = "platform-host";

    /// Top-level keys in the order they appear in the text; `serde_json::Value`
    /// would reorder them.
    fn keys(json: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut depth = 0usize;
        let mut chars = json.chars();
        let mut current = String::new();
        let mut in_string = false;
        while let Some(c) = chars.next() {
            if in_string {
                match c {
                    '\\' => {
                        chars.next();
                    }
                    '"' => in_string = false,
                    _ => current.push(c),
                }
                continue;
            }
            match c {
                '"' => {
                    in_string = true;
                    current.clear();
                }
                ':' if depth == 1 => out.push(std::mem::take(&mut current)),
                '{' | '[' => depth += 1,
                '}' | ']' => depth -= 1,
                _ => {}
            }
        }
        out
    }

    fn loaded(json: &str) -> SettingsData {
        let file: SettingsFile = serde_json::from_str(json).expect("valid json");
        let mut data = SettingsData::default();
        data.overlay(file).expect("usable geometry");
        data
    }

    #[test]
    fn default_settings_write_only_server_url_and_maximized() {
        let text = serde_json::to_string(&SettingsData::default().to_file()).expect("serializes");
        assert_eq!(text, r#"{"serverUrl":"","windowMaximized":false}"#);
    }

    #[test]
    fn every_key_writes_in_schema_order() {
        let data = SettingsData {
            server_url: "http://host".into(),
            hwdec: "auto".parse().expect("auto is offered everywhere"),
            audio_passthrough: "eac3".into(),
            audio_channels: "stereo".into(),
            log_level: "debug".into(),
            device_name: "box".into(),
            window: super::CozyfinWindowGeometry {
                logical: Some(LogicalSize { w: 5, h: 6 }),
                physical: Some(PhysicalSize { w: 3, h: 4 }),
                placement: Some(WindowPlacement::new(
                    ScreenName::new("DISPLAY2".into()),
                    WindowPos { x: 1, y: 2 },
                )),
                maximized: true,
                fullscreen: false,
            },
            chrome: super::Chrome {
                transparent_titlebar: false,
                decorations: Some(WindowDecorations::ServerThemed),
                hide_scrollbar: false,
            },
            audio_exclusive: true,
            disable_gpu_compositing: true,
            force_transcoding: true,
            episode_click: super::EpisodeClick::Play,
            page_theme: super::PageTheme::Cozy,
            profile_click: super::ProfileClick::Standard,
            show_tracks: super::ShowTracks::Forget,
            first_run_setup: super::FirstRunSetup::Pending,
            connect_timeout: super::ConnectTimeout(45),
            clock: super::Clock::Hidden,
            clock_side: super::ClockSide::Left,
            updates: super::Updates::OnRequest,
        };
        let text = serde_json::to_string(&data.to_file()).expect("serializes");
        assert_eq!(
            keys(&text),
            [
                "serverUrl",
                "windowWidth",
                "windowHeight",
                "windowLogicalWidth",
                "windowLogicalHeight",
                "windowX",
                "windowY",
                "windowScreen",
                "windowMaximized",
                "firstRunSetupPending",
                "cozyTheme",
                "passwordlessSignIn",
                "rememberShowTracks",
                "hwdec",
                "audioPassthrough",
                "audioExclusive",
                "audioChannels",
                "disableGpuCompositing",
                "transparentTitlebar",
                "logLevel",
                "forceTranscoding",
                "windowDecorations",
                "hideScrollbar",
                "deviceName",
                "connectTimeoutSeconds",
                "cozyClock",
                "cozyClockSide",
                "automaticUpdates",
            ]
        );
        assert!(text.contains(r#""windowDecorations":"serverThemed""#));
    }

    #[test]
    fn absent_keys_leave_defaults() {
        let data = loaded(r#"{"serverUrl":"http://host"}"#);
        assert_eq!(data.server_url, "http://host");
        assert!(data.chrome.transparent_titlebar);
        assert!(data.chrome.hide_scrollbar);
        assert_eq!(data.window.placement, None);
    }

    #[test]
    fn transparent_titlebar_false_round_trips_and_true_is_omitted() {
        let false_data = loaded(r#"{"transparentTitlebar":false}"#);
        assert!(!false_data.chrome.transparent_titlebar);
        let false_json = serde_json::to_string(&false_data.to_file()).expect("serializes");
        assert!(false_json.contains(r#""transparentTitlebar":false"#));
        assert!(!loaded(&false_json).chrome.transparent_titlebar);

        let true_json =
            serde_json::to_string(&SettingsData::default().to_file()).expect("serializes");
        assert!(!true_json.contains("transparentTitlebar"));
        assert!(loaded(&true_json).chrome.transparent_titlebar);
    }

    #[test]
    fn cozy_theme_round_trips_and_is_off_and_omitted_by_default() {
        let on = loaded(r#"{"cozyTheme":true}"#);
        assert_eq!(on.page_theme, super::PageTheme::Cozy);
        let json = serde_json::to_string(&on.to_file()).expect("serializes");
        assert!(json.contains(r#""cozyTheme":true"#));
        assert!(
            on.cli_json()
                .expect("serializes")
                .contains(r#""pageTheme":"cozy""#)
        );

        let off = SettingsData::default();
        assert_eq!(off.page_theme, super::PageTheme::Server);
        let json = serde_json::to_string(&off.to_file()).expect("serializes");
        assert!(!json.contains("cozyTheme"));
    }

    #[test]
    fn sign_in_and_track_choices_round_trip_and_are_on_and_omitted_by_default() {
        let off = loaded(r#"{"passwordlessSignIn":false,"rememberShowTracks":false}"#);
        let json = serde_json::to_string(&off.to_file()).expect("serializes");
        assert!(json.contains(r#""passwordlessSignIn":false,"rememberShowTracks":false"#));
        let page = off.cli_json().expect("serializes");
        assert!(page.contains(r#""profileClick":"standard","showTracks":"forget""#));

        let on = SettingsData::default();
        let json = serde_json::to_string(&on.to_file()).expect("serializes");
        assert!(!json.contains("passwordlessSignIn") && !json.contains("rememberShowTracks"));
        let page = on.cli_json().expect("serializes");
        assert!(page.contains(r#""profileClick":"passwordless","showTracks":"remember""#));
    }

    #[test]
    fn automatic_updates_round_trip_and_are_on_and_omitted_by_default() {
        let off = loaded(r#"{"automaticUpdates":false}"#);
        assert_eq!(off.updates, super::Updates::OnRequest);
        let json = serde_json::to_string(&off.to_file()).expect("serializes");
        assert!(json.contains(r#""automaticUpdates":false"#));

        let on = SettingsData::default();
        assert_eq!(on.updates, super::Updates::Automatic);
        let json = serde_json::to_string(&on.to_file()).expect("serializes");
        assert!(!json.contains("automaticUpdates"));
    }

    #[test]
    fn setup_is_pending_without_a_file_and_stays_so_until_finished() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let directories =
            cozyfin_paths::Directories::new(Some(dir.path().into()), Some(dir.path().into()));
        let mut settings = super::Settings::load(&directories).expect("defaults");
        assert!(settings.first_run_setup_pending());

        // Closing the app saves the window's geometry before a choice is made.
        let unfinished = serde_json::to_string(&settings.data.to_file()).expect("serializes");
        assert_eq!(
            loaded(&unfinished).first_run_setup,
            super::FirstRunSetup::Pending
        );

        settings.finish_first_run_setup();
        let finished = serde_json::to_string(&settings.data.to_file()).expect("serializes");
        assert_eq!(
            loaded(&finished).first_run_setup,
            super::FirstRunSetup::Done
        );
    }

    #[test]
    fn a_settings_file_from_before_the_setup_does_not_ask() {
        assert_eq!(
            loaded(r#"{"serverUrl":"http://host"}"#).first_run_setup,
            super::FirstRunSetup::Done
        );
    }

    #[test]
    fn a_wrong_typed_key_fails_the_load() {
        for (json, reason) in [
            (
                r#"{"windowWidth":"wide","windowHeight":900,"serverUrl":"http://host"}"#,
                r#"invalid type: string "wide", expected i32"#,
            ),
            (
                r#"{"serverUrl":"http://host","hideScrollbar":7}"#,
                "invalid type: integer `7`, expected a boolean",
            ),
        ] {
            let error = serde_json::from_str::<SettingsFile>(json).expect_err(json);
            assert!(error.to_string().starts_with(reason), "{json}: {error}");
        }
    }

    #[test]
    fn window_sizes_load_only_with_both_axes_positive() {
        let data = loaded(concat!(
            r#"{"windowWidth":1600,"windowHeight":900,"#,
            r#""windowLogicalWidth":1280,"windowLogicalHeight":720}"#,
        ));
        assert_eq!(data.window.physical, Some(PhysicalSize { w: 1600, h: 900 }));
        assert_eq!(data.window.logical, Some(LogicalSize { w: 1280, h: 720 }));

        for (json, unusable) in [
            (r#"{"windowWidth":1600}"#, UnusableGeometry::PhysicalSize),
            (
                r#"{"windowLogicalWidth":1280}"#,
                UnusableGeometry::LogicalSize,
            ),
            (
                r#"{"windowWidth":0,"windowHeight":900}"#,
                UnusableGeometry::PhysicalSize,
            ),
            (
                r#"{"windowLogicalWidth":1280,"windowLogicalHeight":0}"#,
                UnusableGeometry::LogicalSize,
            ),
            (
                r#"{"windowWidth":-1600,"windowHeight":900}"#,
                UnusableGeometry::PhysicalSize,
            ),
            (
                r#"{"windowLogicalWidth":1280,"windowLogicalHeight":-720}"#,
                UnusableGeometry::LogicalSize,
            ),
        ] {
            let file: SettingsFile = serde_json::from_str(json).expect("valid json");
            let mut data = SettingsData::default();
            assert_eq!(data.overlay(file), Err(unusable), "{json}");
            assert_eq!(data.window.physical, None, "{json}");
            assert_eq!(data.window.logical, None, "{json}");
            let text = serde_json::to_string(&data.to_file()).expect("serializes");
            assert!(!text.contains("windowWidth"), "{json}");
            assert!(!text.contains("windowLogicalWidth"), "{json}");
        }
    }

    #[test]
    fn a_negative_window_position_round_trips() {
        let data = loaded(r#"{"windowX":-1920,"windowY":-40}"#);
        assert_eq!(
            data.window.placement,
            Some(WindowPlacement::new(None, WindowPos { x: -1920, y: -40 }))
        );
        let text = serde_json::to_string(&data.to_file()).expect("serializes");
        assert!(text.contains(r#""windowX":-1920,"windowY":-40"#));
        assert!(!text.contains("windowScreen"));
    }

    #[test]
    fn a_window_screen_round_trips_with_its_position() {
        let data = loaded(r#"{"windowX":100,"windowY":50,"windowScreen":"\\\\.\\DISPLAY2"}"#);
        let expected = Some(WindowPlacement::new(
            ScreenName::new(r"\\.\DISPLAY2".into()),
            WindowPos { x: 100, y: 50 },
        ));
        assert_eq!(data.window.placement, expected);
        let text = serde_json::to_string(&data.to_file()).expect("serializes");
        assert!(text.contains(r#""windowX":100,"windowY":50,"windowScreen":"\\\\.\\DISPLAY2""#));
        assert_eq!(loaded(&text).window.placement, expected);
    }

    #[test]
    fn an_absent_window_screen_names_the_primary_and_an_unnamed_one_fails_the_load() {
        let data = loaded(r#"{"windowX":100,"windowY":50}"#);
        assert_eq!(
            data.window.placement,
            Some(WindowPlacement::new(None, WindowPos { x: 100, y: 50 }))
        );
        let text = serde_json::to_string(&data.to_file()).expect("serializes");
        assert!(!text.contains("windowScreen"));

        let file: SettingsFile =
            serde_json::from_str(r#"{"windowX":100,"windowY":50,"windowScreen":""}"#)
                .expect("valid json");
        let mut data = SettingsData::default();
        assert_eq!(data.overlay(file), Err(UnusableGeometry::Screen));
        assert_eq!(data.window.placement, None);

        let error = serde_json::from_str::<SettingsFile>(
            r#"{"windowX":100,"windowY":50,"windowScreen":7}"#,
        )
        .expect_err("a screen name is a string");
        assert!(
            error
                .to_string()
                .starts_with("invalid type: integer `7`, expected a string"),
            "{error}"
        );
    }

    #[test]
    fn a_window_screen_without_a_position_fails_the_load() {
        for (json, unusable) in [
            (r#"{"windowScreen":"DISPLAY2"}"#, UnusableGeometry::Screen),
            (
                r#"{"windowX":100,"windowScreen":"DISPLAY2"}"#,
                UnusableGeometry::Position,
            ),
        ] {
            let file: SettingsFile = serde_json::from_str(json).expect("valid json");
            let mut data = SettingsData::default();
            assert_eq!(data.overlay(file), Err(unusable), "{json}");
            assert_eq!(data.window.placement, None, "{json}");
            let text = serde_json::to_string(&data.to_file()).expect("serializes");
            assert!(!text.contains("windowScreen"), "{json}");
        }
    }

    #[test]
    fn unknown_keys_are_ignored_and_unknown_decorations_fail_the_load() {
        let data = loaded(r#"{"nope":1,"serverUrl":"u"}"#);
        assert_eq!(data.chrome.decorations, None);
        assert_eq!(data.server_url, "u");

        let error = serde_json::from_str::<SettingsFile>(
            r#"{"windowDecorations":"fancy","serverUrl":"u"}"#,
        )
        .expect_err("no such decorations");
        assert!(
            error.to_string().starts_with("unknown variant `fancy`"),
            "{error}"
        );
    }

    #[test]
    fn overlong_device_name_loads_truncated_on_char_boundary() {
        let ascii = "x".repeat(100);
        let data = loaded(&format!(r#"{{"deviceName":"{ascii}"}}"#));
        assert_eq!(data.device_name, "x".repeat(64));

        let multibyte = "é".repeat(40);
        let data = loaded(&format!(r#"{{"deviceName":"{multibyte}"}}"#));
        assert!(data.device_name.len() <= 64);
        assert_eq!(data.device_name, "é".repeat(32));
    }

    #[test]
    fn the_connect_timeout_defaults_to_30_seconds_and_stops_at_60() {
        assert_eq!(loaded("{}").connect_timeout.0, 30);
        for (saved, held) in [(0, 1), (1, 1), (45, 45), (60, 60), (600, 60)] {
            let data = loaded(&format!(r#"{{"connectTimeoutSeconds":{saved}}}"#));
            assert_eq!(data.connect_timeout.0, held, "{saved}");
        }
    }

    #[test]
    fn the_page_is_told_where_the_clock_goes() {
        for (json, told) in [
            ("{}", "right"),
            (r#"{"cozyClockSide":"left"}"#, "left"),
            (r#"{"cozyClock":false,"cozyClockSide":"left"}"#, "off"),
        ] {
            let text = loaded(json).cli_json().expect("serializes");
            assert!(text.contains(&format!(r#""cozyClock":"{told}""#)), "{json}");
        }
    }

    #[test]
    fn cli_json_emits_the_web_ui_contract() {
        let data = SettingsData {
            chrome: super::Chrome {
                transparent_titlebar: false,
                ..super::Chrome::default()
            },
            device_name: "box".into(),
            ..SettingsData::default()
        };
        let text = data.cli_json().expect("serializes");
        assert_eq!(
            keys(&text),
            [
                "hwdec",
                "episodeClick",
                "pageTheme",
                "profileClick",
                "showTracks",
                "windowFullscreen",
                "transparentTitlebar",
                "forceTranscoding",
                "hideScrollbar",
                "deviceName",
                "deviceNameDefault",
                "connectTimeoutSeconds",
                "cozyClock",
                "hwdecOptions",
            ]
        );
        let options = serde_json::to_string(super::hwdec_options()).expect("serializes");
        assert!(text.contains(&format!(r#""hwdecOptions":{options}"#)));
        assert!(text.contains(&format!(
            r#""deviceNameDefault":"{}""#,
            default_device_name().expect("the hostname is Unicode")
        )));
    }

    #[test]
    fn trims_leading_and_trailing_whitespace() {
        assert_eq!(normalize_device_name("  foo  ", PLATFORM), "foo");
        assert_eq!(normalize_device_name("\t\nfoo\r\n", PLATFORM), "foo");
    }

    #[test]
    fn collapses_internal_whitespace_runs() {
        assert_eq!(normalize_device_name("foo  bar", PLATFORM), "foo bar");
        assert_eq!(normalize_device_name("foo\t\tbar", PLATFORM), "foo bar");
        assert_eq!(
            normalize_device_name("foo \t\nbar   baz", PLATFORM),
            "foo bar baz"
        );
    }

    #[test]
    fn whitespace_only_is_empty() {
        assert_eq!(normalize_device_name("   \t\n  ", PLATFORM), "");
    }

    #[test]
    fn preserves_single_internal_spaces() {
        assert_eq!(
            normalize_device_name("Andrew's MacBook Pro", PLATFORM),
            "Andrew's MacBook Pro"
        );
    }

    #[test]
    fn clamps_to_64_chars() {
        let long_name = "x".repeat(100);
        assert_eq!(normalize_device_name(&long_name, PLATFORM), "x".repeat(64));
    }

    #[test]
    fn clamps_after_whitespace_normalization() {
        let padded = format!("  {}  ", "x".repeat(70));
        assert_eq!(normalize_device_name(&padded, PLATFORM).len(), 64);
    }

    #[test]
    fn clears_override_when_value_equals_platform_default() {
        assert_eq!(normalize_device_name(PLATFORM, PLATFORM), "");
    }

    #[test]
    fn clears_override_when_whitespace_padded_default() {
        let padded = format!("  {PLATFORM}  ");
        assert_eq!(normalize_device_name(&padded, PLATFORM), "");
    }
}
