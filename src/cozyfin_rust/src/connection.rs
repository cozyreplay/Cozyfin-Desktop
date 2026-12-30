//! App connection state, owned and updated by the shell actor.
use crate::theme_color::ConnectScreen;
use cozyfin_cef::{Navigation, Question};
use cozyfin_jellyfin::parse_server_address;
use std::time::{Duration, Instant};
use tokio::sync::watch;
use url::Url;
pub const SPINNER_FLOOR: Duration = Duration::from_secs(1);
#[derive(Clone, Debug)]
enum Request {
    CancelProbe,
    /// Resolve `url` to a canonical base URL and confirm a Jellyfin server
    /// answers there, citing `cycle` in the answer.
    Probe {
        cycle: u64,
        url: Url,
        question: Question,
    },
    /// Load `url` in the web overlay as `navigation`, and stamp every frame
    /// produced afterwards with it.
    Navigate {
        navigation: Navigation,
        url: Url,
    },
    /// Drop `navigation`: the web overlay stops stamping frames with it and
    /// replaces the document it loaded with a blank one.
    Abandon {
        navigation: Navigation,
    },
}

#[derive(Clone, Debug)]
pub enum Screen {
    /// The form, seeded with the address connection knows.
    Form { address: String },
    /// The logo and spinner, up since `since`.
    Working { since: Instant },
    /// The failure view.
    Failed,
    /// The connection screen is no longer needed.
    Gone,
}

/// How far the page of a [`Phase::Opening`] has come.
enum Page {
    Loading,
    /// A frame of it was presented; the connect screen still covers it.
    Presented,
}

/// Connection phases and the data required by each phase.
enum Phase {
    /// No probe in flight; the form shows `address`.
    Editing { address: String },
    /// Probe `cycle` is resolving `address`. `unresolved` holds a failure the
    /// spinner floor has not yet let show.
    Probing {
        address: String,
        cycle: u64,
        since: Instant,
        unresolved: bool,
    },
    /// `navigation` is loading the server an earlier run reached while probe
    /// `cycle` confirms that it still answers at `base`.
    Opening {
        base: Url,
        cycle: u64,
        navigation: Navigation,
        since: Instant,
        page: Page,
    },
    /// `navigation` is loading and no frame produced after it has been
    /// presented.
    Loading {
        base: Url,
        navigation: Navigation,
        since: Instant,
    },
    /// The probe or the navigation failed; `address` is what the form returns to.
    Failed { address: String },
    /// jellyfin-web owns the screen.
    Connected { navigation: Navigation },
}

impl Phase {
    /// The navigation this state names; `None` where it names none.
    const fn navigation(&self) -> Option<Navigation> {
        match self {
            Self::Opening { navigation, .. }
            | Self::Loading { navigation, .. }
            | Self::Connected { navigation } => Some(*navigation),
            Self::Editing { .. } | Self::Probing { .. } | Self::Failed { .. } => None,
        }
    }

    /// The probe in flight; `None` where there is none.
    const fn probe(&self) -> Option<u64> {
        match self {
            Self::Probing { cycle, .. } | Self::Opening { cycle, .. } => Some(*cycle),
            Self::Editing { .. }
            | Self::Loading { .. }
            | Self::Failed { .. }
            | Self::Connected { .. } => None,
        }
    }
}

pub struct Connection {
    phase: Phase,
    cycles: u64,
    navigations: u64,
    requests: Vec<Request>,
    overlay: Option<cozyfin_cef::WebOverlay>,
    settings: cozyfin_config::CurrentSettings,
}

impl Connection {
    /// `address` is the one the last run reached, or empty. Its page starts
    /// loading beside the probe instead of after it.
    pub(crate) fn new(address: String, settings: cozyfin_config::CurrentSettings) -> Self {
        let mut connection = Self {
            phase: Phase::Editing { address },
            cycles: 0,
            navigations: 0,
            requests: Vec::new(),
            overlay: None,
            settings,
        };
        connection.probe(Question::Confirm);
        connection.open_probed();
        connection
    }

    /// Loads the page of the address being probed without waiting for the
    /// probe's answer.
    fn open_probed(&mut self) {
        let Phase::Probing {
            address,
            cycle,
            since,
            unresolved: false,
        } = &self.phase
        else {
            return;
        };
        let (cycle, since) = (*cycle, *since);
        let Ok(base) = parse_server_address(address) else {
            return;
        };
        let navigation = self.next_navigation();
        self.enter(Phase::Opening {
            base: base.clone(),
            cycle,
            navigation,
            since,
            page: Page::Loading,
        });
        self.requests.push(Request::Navigate {
            navigation,
            url: base,
        });
    }

    const fn next_navigation(&mut self) -> Navigation {
        self.navigations += 1;
        Navigation::new(self.navigations)
    }

    pub(crate) fn attach(&mut self, overlay: cozyfin_cef::WebOverlay) {
        self.overlay = Some(overlay);
    }

    pub(crate) fn flush_requests(&mut self) -> Result<(), cozyfin_cef::WebOperationError> {
        let Some(overlay) = self.overlay.clone() else {
            return Ok(());
        };
        for request in std::mem::take(&mut self.requests) {
            match request {
                Request::Probe {
                    cycle,
                    url,
                    question,
                } => overlay
                    .probe(cycle, url, question)
                    .inspect_err(|_refused| self.probe_failed(cycle))?,
                Request::Navigate { navigation, url } => overlay
                    .navigate(navigation, url)
                    .inspect_err(|_refused| self.navigation_failed(navigation))?,
                Request::Abandon { navigation } => overlay.abandon(navigation)?,
                Request::CancelProbe => overlay.cancel_probe()?,
            }
        }
        Ok(())
    }

    /// Cancel work belonging to the old phase before starting the next one.
    fn enter(&mut self, next: Phase) {
        // Invalidate results already queued by the canceled probe.
        if let Some(cycle) = self.phase.probe()
            && next.probe() != Some(cycle)
        {
            self.cycles += 1;
            self.requests.push(Request::CancelProbe);
        }
        if let Some(navigation) = self.phase.navigation()
            && next.navigation() != Some(navigation)
        {
            self.requests.push(Request::Abandon { navigation });
        }
        self.phase = next;
    }

    /// Starts a probe of the address connection holds. An empty address leaves
    /// the form where it is: there is nothing to resolve. One that is no URL
    /// fails as a probe does.
    pub(crate) fn connect(&mut self) {
        self.probe(Question::Resolve);
    }

    fn probe(&mut self, question: Question) {
        let address = match &self.phase {
            Phase::Opening { base, .. } | Phase::Loading { base, .. } => base.to_string(),
            Phase::Editing { address }
            | Phase::Probing { address, .. }
            | Phase::Failed { address } => address.clone(),
            Phase::Connected { .. } => self
                .settings
                .read(|settings| settings.server_url().to_owned()),
        };
        if address.trim().is_empty() {
            self.enter(Phase::Editing { address });
            return;
        }
        let parsed = parse_server_address(&address);
        self.cycles += 1;
        let cycle = self.cycles;
        self.enter(Phase::Probing {
            address,
            cycle,
            since: Instant::now(),
            unresolved: false,
        });
        match parsed {
            Ok(url) => self.requests.push(Request::Probe {
                cycle,
                url,
                question,
            }),
            Err(_not_a_url) => self.probe_failed(cycle),
        }
    }

    /// The resolved base URL is saved before the navigation is issued: the URL
    /// the next boot probes is the one this one reached.
    fn navigate(&mut self, base: Url) -> Result<(), cozyfin_config::SettingsError> {
        self.settings
            .change(|settings| settings.set_server_url(base.as_str()))?;
        let navigation = self.next_navigation();
        let since = match self.phase {
            Phase::Probing { since, .. } | Phase::Opening { since, .. } => since,
            _ => Instant::now(),
        };
        self.enter(Phase::Loading {
            base: base.clone(),
            navigation,
            since,
        });
        self.requests.push(Request::Navigate {
            navigation,
            url: base,
        });
        Ok(())
    }

    pub(crate) fn edit_address(&mut self, address: String) {
        // A navigation has begun; editing the field starts a fresh
        // connection rather than editing the one that is serving.
        let editing = matches!(
            self.phase,
            Phase::Editing { .. } | Phase::Loading { .. } | Phase::Connected { .. }
        );
        if editing {
            self.enter(Phase::Editing { address });
        }
    }
    pub(crate) fn cancel(&mut self) {
        let address = match &self.phase {
            Phase::Probing { address, .. } => Some(address.clone()),
            Phase::Opening { base, .. } | Phase::Loading { base, .. } => Some(base.to_string()),
            Phase::Editing { .. } | Phase::Failed { .. } | Phase::Connected { .. } => None,
        };
        if let Some(address) = address {
            self.enter(Phase::Editing { address });
        }
    }
    pub(crate) fn dismiss_failure(&mut self) {
        if let Phase::Failed { address } = &self.phase {
            let address = address.clone();
            self.enter(Phase::Editing { address });
        }
    }
    pub(crate) fn probe_resolved(
        &mut self,
        cycle: u64,
        base: Url,
        connect_screen: &watch::Sender<ConnectScreen>,
    ) -> Result<(), cozyfin_config::SettingsError> {
        if self.phase.probe() != Some(cycle) {
            return Ok(());
        }
        match &self.phase {
            // The page that is already loading is the server's.
            Phase::Opening {
                base: opened,
                navigation,
                since,
                page,
                ..
            } if *opened == base => {
                let (navigation, since) = (*navigation, *since);
                let presented = matches!(page, Page::Presented);
                // The probe has answered: nothing is left of it to cancel.
                self.phase = Phase::Loading {
                    base,
                    navigation,
                    since,
                };
                if presented && self.finish_navigation(navigation) {
                    connect_screen.send_replace(ConnectScreen::Dismissed);
                }
                Ok(())
            }
            _ => self.navigate(base),
        }
    }
    /// Drops the page loading beside a probe and leaves the probe running.
    fn close_opened(&mut self) {
        if let Phase::Opening {
            base, cycle, since, ..
        } = &self.phase
        {
            let next = Phase::Probing {
                address: base.to_string(),
                cycle: *cycle,
                since: *since,
                unresolved: false,
            };
            self.enter(next);
        }
    }
    pub(crate) fn probe_failed(&mut self, cycle: u64) {
        if self.phase.probe() == Some(cycle) {
            self.close_opened();
        }
        if let Phase::Probing {
            address,
            cycle: live,
            since,
            unresolved,
        } = &mut self.phase
            && *live == cycle
        {
            if Instant::now().saturating_duration_since(*since) < SPINNER_FLOOR {
                *unresolved = true;
            } else {
                let address = address.clone();
                self.enter(Phase::Failed { address });
            }
        }
    }
    pub(crate) fn navigation_failed(&mut self, navigation: Navigation) {
        // The probe decides: its answer loads the page again or fails.
        if matches!(self.phase, Phase::Opening { navigation: live, .. } if live == navigation) {
            self.close_opened();
        }
        if let Phase::Loading {
            base,
            navigation: live,
            ..
        } = &self.phase
            && *live == navigation
        {
            let address = base.to_string();
            self.enter(Phase::Failed { address });
        }
    }
    pub(crate) fn frame_presented(
        &mut self,
        presented: cozyfin_cef::NavigationPresented,
        connect_screen: &watch::Sender<ConnectScreen>,
    ) {
        if let Phase::Opening {
            navigation, page, ..
        } = &mut self.phase
            && *navigation == presented.navigation()
        {
            *page = Page::Presented;
        }
        if self.finish_navigation(presented.navigation()) {
            connect_screen.send_replace(ConnectScreen::Dismissed);
        }
    }

    fn finish_navigation(&mut self, navigation: Navigation) -> bool {
        if matches!(self.phase, Phase::Loading { navigation: live, .. } if live == navigation) {
            self.enter(Phase::Connected { navigation });
            true
        } else {
            false
        }
    }

    /// When the attempt under way is called failed, and the address the form
    /// returns to; `None` with no attempt under way.
    fn time_limit(&self) -> Option<(Instant, String)> {
        let (since, address) = match &self.phase {
            Phase::Probing { address, since, .. } => (*since, address.clone()),
            Phase::Opening { base, since, .. } | Phase::Loading { base, since, .. } => {
                (*since, base.to_string())
            }
            Phase::Editing { .. } | Phase::Failed { .. } | Phase::Connected { .. } => return None,
        };
        let timeout = self
            .settings
            .read(cozyfin_config::Settings::connect_timeout);
        Some((since + timeout, address))
    }

    pub(crate) fn tick(&mut self, now: Instant) {
        if let Some((limit, address)) = self.time_limit()
            && now >= limit
        {
            self.enter(Phase::Failed { address });
            return;
        }
        match &self.phase {
            Phase::Probing {
                address,
                since,
                unresolved: true,
                ..
            } if now.saturating_duration_since(*since) >= SPINNER_FLOOR => {
                let address = address.clone();
                self.enter(Phase::Failed { address });
            }
            _ => {}
        }
    }

    pub(crate) fn screen(&self) -> Screen {
        match &self.phase {
            Phase::Editing { address } => Screen::Form {
                address: address.clone(),
            },
            Phase::Probing { since, .. }
            | Phase::Opening { since, .. }
            | Phase::Loading { since, .. } => Screen::Working { since: *since },
            Phase::Failed { .. } => Screen::Failed,
            Phase::Connected { .. } => Screen::Gone,
        }
    }

    pub(crate) fn deadline(&self) -> Option<Instant> {
        match &self.phase {
            Phase::Probing {
                since,
                unresolved: true,
                ..
            } => Some(*since + SPINNER_FLOOR),
            _ => self.time_limit().map(|(limit, _)| limit),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probing() -> (Connection, u64, Instant) {
        let dir = tempfile::tempdir().unwrap();
        let directories =
            cozyfin_paths::Directories::new(Some(dir.path().into()), Some(dir.path().into()));
        let settings = cozyfin_config::Settings::load(&directories).unwrap();
        let writer = cozyfin_config::SettingsWriter::start(settings, |_| {}).unwrap();
        let mut connection = Connection::new(String::new(), writer.current());
        connection.edit_address("https://server/jellyfin".into());
        connection.connect();
        let Phase::Probing { cycle, since, .. } = connection.phase else {
            unreachable!()
        };
        (connection, cycle, since)
    }

    fn opening() -> (Connection, u64, Navigation) {
        let dir = tempfile::tempdir().unwrap();
        let directories =
            cozyfin_paths::Directories::new(Some(dir.path().into()), Some(dir.path().into()));
        let settings = cozyfin_config::Settings::load(&directories).unwrap();
        let writer = cozyfin_config::SettingsWriter::start(settings, |_| {}).unwrap();
        let connection = Connection::new("https://server/jellyfin".into(), writer.current());
        let Phase::Opening {
            cycle, navigation, ..
        } = connection.phase
        else {
            unreachable!()
        };
        (connection, cycle, navigation)
    }

    fn connect_screen() -> watch::Sender<ConnectScreen> {
        watch::Sender::new(ConnectScreen::Showing)
    }

    #[test]
    fn a_saved_server_loads_beside_its_probe() {
        let (mut connection, cycle, navigation) = opening();
        assert!(matches!(
            connection.requests.as_slice(),
            [Request::Probe { cycle: probed, .. }, Request::Navigate { navigation: opened, .. }]
                if *probed == cycle && *opened == navigation
        ));
        connection.requests.clear();
        let screen = connect_screen();
        let base = Url::parse("https://server/jellyfin").unwrap();
        connection.probe_resolved(cycle, base, &screen).unwrap();
        assert!(connection.requests.is_empty());
        assert!(
            matches!(connection.phase, Phase::Loading { navigation: live, .. } if live == navigation)
        );
        assert!(connection.finish_navigation(navigation));
    }

    #[test]
    fn a_page_presented_before_the_probe_answers_stays_covered_until_it_does() {
        let (mut connection, cycle, navigation) = opening();
        let screen = connect_screen();
        assert!(!connection.finish_navigation(navigation));
        if let Phase::Opening { page, .. } = &mut connection.phase {
            *page = Page::Presented;
        }
        assert!(matches!(connection.screen(), Screen::Working { .. }));
        let base = Url::parse("https://server/jellyfin").unwrap();
        connection.probe_resolved(cycle, base, &screen).unwrap();
        assert!(matches!(connection.screen(), Screen::Gone));
        assert_eq!(*screen.borrow(), ConnectScreen::Dismissed);
    }

    #[test]
    fn a_failed_probe_drops_the_page_loading_beside_it() {
        let (mut connection, cycle, navigation) = opening();
        connection.requests.clear();
        connection.probe_failed(cycle);
        assert!(
            matches!(connection.requests.as_slice(), [Request::Abandon { navigation: dropped }] if *dropped == navigation)
        );
        assert!(matches!(
            connection.phase,
            Phase::Probing {
                unresolved: true,
                ..
            }
        ));
        let shown = connection.deadline().unwrap();
        connection.tick(shown);
        assert!(matches!(connection.screen(), Screen::Failed));
    }

    #[test]
    fn a_server_that_never_answers_fails_at_the_time_limit() {
        let (mut connection, _, navigation) = opening();
        connection.requests.clear();
        let limit = connection.deadline().unwrap();
        connection.tick(limit.checked_sub(Duration::from_millis(1)).unwrap());
        assert!(matches!(connection.screen(), Screen::Working { .. }));
        connection.tick(limit);
        assert!(matches!(connection.screen(), Screen::Failed));
        assert!(matches!(
            connection.requests.as_slice(),
            [Request::CancelProbe, Request::Abandon { navigation: dropped }] if *dropped == navigation
        ));
        assert!(connection.deadline().is_none());
    }

    #[test]
    fn a_page_that_never_arrives_fails_at_the_time_limit() {
        let id = Navigation::new(1);
        let mut connection = loading(id);
        let limit = connection.deadline().unwrap();
        connection.tick(limit);
        assert!(matches!(connection.screen(), Screen::Failed));
        assert!(!connection.finish_navigation(id));
    }

    #[test]
    fn a_page_that_fails_beside_the_probe_leaves_the_answer_to_the_probe() {
        let (mut connection, cycle, navigation) = opening();
        connection.requests.clear();
        connection.navigation_failed(navigation);
        assert!(
            matches!(connection.phase, Phase::Probing { cycle: live, unresolved: false, .. } if live == cycle)
        );
        let base = Url::parse("https://server/jellyfin").unwrap();
        connection
            .probe_resolved(cycle, base, &connect_screen())
            .unwrap();
        assert!(
            matches!(connection.phase, Phase::Loading { navigation: again, .. } if again != navigation)
        );
    }

    #[test]
    fn a_server_that_moved_replaces_the_page_loading_beside_the_probe() {
        let (mut connection, cycle, navigation) = opening();
        connection.requests.clear();
        let moved = Url::parse("https://moved/jellyfin").unwrap();
        connection
            .probe_resolved(cycle, moved.clone(), &connect_screen())
            .unwrap();
        assert!(connection.requests.iter().any(
            |request| matches!(request, Request::Abandon { navigation: old } if *old == navigation)
        ));
        assert!(
            matches!(connection.requests.last(), Some(Request::Navigate { url, .. }) if *url == moved)
        );
    }

    fn loading(navigation: Navigation) -> Connection {
        let dir = tempfile::tempdir().unwrap();
        let directories =
            cozyfin_paths::Directories::new(Some(dir.path().into()), Some(dir.path().into()));
        let settings = cozyfin_config::Settings::load(&directories).unwrap();
        let writer = cozyfin_config::SettingsWriter::start(settings, |_| {}).unwrap();
        let mut connection = Connection::new(String::new(), writer.current());
        connection.phase = Phase::Loading {
            base: Url::parse("https://server/jellyfin").unwrap(),
            navigation,
            since: Instant::now(),
        };
        connection
    }

    #[test]
    fn startup_retains_work_until_an_overlay_is_available() {
        let (mut connection, cycle, _) = probing();
        connection.flush_requests().unwrap();
        assert!(
            matches!(connection.requests.as_slice(), [Request::Probe { cycle: id, .. }] if *id == cycle)
        );
        connection.cancel();
        assert!(matches!(connection.screen(), Screen::Form { .. }));
        assert!(matches!(
            connection.requests.as_slice(),
            [Request::Probe { .. }, Request::CancelProbe]
        ));
        connection
            .probe_resolved(
                cycle,
                Url::parse("https://stale").unwrap(),
                &connect_screen(),
            )
            .unwrap();
        connection.probe_failed(cycle);
        assert!(matches!(connection.screen(), Screen::Form { .. }));
    }

    #[test]
    fn retry_ignores_the_previous_probes_result() {
        let (mut connection, old, _) = probing();
        connection.cancel();
        connection.connect();
        let Phase::Probing { cycle, .. } = connection.phase else {
            unreachable!()
        };
        assert_ne!(old, cycle);
        connection
            .probe_resolved(old, Url::parse("https://stale").unwrap(), &connect_screen())
            .unwrap();
        connection.probe_failed(old);
        assert!(matches!(
            connection.phase,
            Phase::Probing {
                unresolved: false,
                ..
            }
        ));
    }

    #[test]
    fn probe_failure_waits_for_spinner_floor_then_restores_the_url() {
        let (mut connection, cycle, since) = probing();
        connection.probe_failed(cycle);
        assert!(matches!(connection.screen(), Screen::Working { .. }));
        assert_eq!(connection.deadline(), Some(since + SPINNER_FLOOR));
        connection.tick(since + SPINNER_FLOOR);
        assert!(matches!(connection.screen(), Screen::Failed));
        connection.dismiss_failure();
        assert!(
            matches!(connection.screen(), Screen::Form { address } if address == "https://server/jellyfin")
        );
    }

    #[test]
    fn cancel_and_failure_abandon_the_document_and_ignore_late_frames() {
        for cancel in [true, false] {
            let id = Navigation::new(1);
            let mut connection = loading(id);
            connection.navigation_failed(Navigation::new(2));
            assert!(matches!(connection.phase, Phase::Loading { .. }));
            if cancel {
                connection.cancel();
            } else {
                connection.navigation_failed(id);
            }
            assert!(
                matches!(connection.requests.as_slice(), [Request::Abandon { navigation }] if *navigation == id)
            );
            assert!(!connection.finish_navigation(id));
            assert!(matches!(
                connection.screen(),
                Screen::Form { .. } | Screen::Failed
            ));
        }
    }

    #[test]
    fn only_the_current_navigation_retires_the_connect_screen() {
        let id = Navigation::new(1);
        let mut connection = loading(id);
        assert!(!connection.finish_navigation(Navigation::new(2)));
        assert!(matches!(connection.screen(), Screen::Working { .. }));
        assert!(connection.finish_navigation(id));
        assert!(!connection.finish_navigation(id));
        assert!(matches!(connection.screen(), Screen::Gone));
        assert!(connection.deadline().is_none());
        assert!(connection.requests.is_empty());
    }
}
