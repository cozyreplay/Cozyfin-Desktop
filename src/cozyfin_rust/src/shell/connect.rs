//! The connect screen's view.
//!
//! It renders [`crate::connection::Screen`] and holds nothing else: no URL, no probe,
//! no navigation, and no clock that retires it.

use std::time::Instant;

use cozyfin_gpu_paint::DisplayRefresh;
use cozyfin_platform_abi::DisplayBackend;
use iced_core::widget::Id;
use iced_core::{Alignment, Color, Element, Length, Padding};
use iced_widget::{Widget as _, button, column, container, image, text};

use crate::connection::Screen;

use crate::shell::actor::Deadline;
use crate::shell::lang::Strings;
use crate::shell::setup::Look;
use crate::shell::spinner::Spinner;
use crate::shell::theme::{self, Theme, cozy};

pub const URL_FIELD: Id = Id::new("shell-connect-url");

#[derive(Clone, Debug)]
pub enum Message {
    UrlEdited(String),
    Submit,
    DismissFailure,
}

const fn accent(look: Look) -> Color {
    match look {
        Look::Jellyfin => theme::ACCENT,
        Look::Cozy => cozy::COPPER,
    }
}

/// A label takes no colour from its button, so the dark one is named.
const fn button_text(look: Look) -> Option<Color> {
    match look {
        Look::Jellyfin => None,
        Look::Cozy => Some(cozy::INK),
    }
}

const fn button_class(look: Look) -> theme::ButtonClass {
    match look {
        Look::Jellyfin => theme::ButtonClass::Primary,
        Look::Cozy => theme::ButtonClass::CozyAccent,
    }
}

pub struct Connect {
    backend: DisplayBackend,
    strings: Strings,
    display: DisplayRefresh,
    /// Owned here so a widget-cache rebuild does not restart the turn.
    spinner_started: Instant,
}

impl Connect {
    #[must_use]
    pub fn new(backend: DisplayBackend, strings: Strings, display: DisplayRefresh) -> Self {
        Self {
            backend,
            strings,
            display,
            spinner_started: Instant::now(),
        }
    }

    #[must_use]
    pub fn view<'a>(
        &'a self,
        screen: &'a Screen,
        look: Look,
    ) -> Element<'a, Message, Theme, iced_wgpu::Renderer> {
        let body: Element<'a, Message, Theme, iced_wgpu::Renderer> = match screen {
            Screen::Failed => self.failure_view(look),
            Screen::Working { .. } => self.spinner_view(look),
            Screen::Form { address } => self.form_view(address, look),
            Screen::Gone => iced_widget::space::horizontal().boxed(),
        };
        container(body)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(16)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .class(theme::ContainerClass::Backdrop)
            .boxed()
    }

    fn form_view<'a>(
        &self,
        url: &'a str,
        look: Look,
    ) -> Element<'a, Message, Theme, iced_wgpu::Renderer> {
        let submit = (!url.trim().is_empty()).then_some(Message::Submit);
        column![
            image(crate::shell::logo::handle())
                .width(Length::Fixed(crate::shell::logo::CONNECT_WIDTH)),
            text(self.strings.server_host).size(24),
            crate::shell::field::field(self.backend, URL_FIELD, self.strings.server_host_help, url)
                .on_input(Message::UrlEdited)
                .on_submit(Message::Submit)
                .accent(accent(look))
                .padding(Padding::from([10, 13]))
                .size(16),
            button(text(self.strings.connect).center().class(button_text(look)))
                .on_press_maybe(submit)
                .class(button_class(look))
                .width(Length::Fill)
                .padding(Padding::from([12, 24])),
        ]
        .spacing(16)
        .width(Length::Fixed(450.0))
        .align_x(Alignment::Center)
        .boxed()
    }

    fn spinner_view(&self, look: Look) -> Element<'_, Message, Theme, iced_wgpu::Renderer> {
        column![
            image(crate::shell::logo::handle())
                .width(Length::Fixed(crate::shell::logo::CONNECT_WIDTH)),
            self.spinner(look).view(),
        ]
        .spacing(32)
        .align_x(Alignment::Center)
        .boxed()
    }

    fn failure_view(&self, look: Look) -> Element<'_, Message, Theme, iced_wgpu::Renderer> {
        column![
            text(self.strings.connection_failure).size(24),
            container(text(self.strings.unable_to_connect).center())
                .width(Length::Fixed(350.0))
                .padding(Padding::from([0, 24])),
            button(text(self.strings.got_it).center().class(button_text(look)))
                .class(button_class(look))
                .on_press(Message::DismissFailure),
        ]
        .spacing(32)
        .align_x(Alignment::Center)
        .boxed()
    }

    const fn spinner(&self, look: Look) -> Spinner {
        match look {
            Look::Jellyfin => Spinner::new(theme::ACCENT, theme::FIELD, self.spinner_started),
            Look::Cozy => Spinner::new(cozy::COPPER, cozy::RAISED, self.spinner_started).rounded(),
        }
    }

    /// The spinner's next frame, when a refresh interval is available.
    #[must_use]
    pub fn deadline(&self, screen: &Screen) -> Deadline {
        let spinning = matches!(screen, Screen::Working { .. });
        match (spinning, self.display.interval()) {
            (true, Some(interval)) => Deadline::at(Instant::now() + interval),
            _ => Deadline::none(),
        }
    }

    /// The URL field, for the caller to focus after every widget-tree rebuild.
    /// `None` once the field is gone.
    #[must_use]
    pub fn focus_target(&self, screen: &Screen) -> Option<Id> {
        matches!(screen, Screen::Form { .. }).then_some(URL_FIELD)
    }
}
