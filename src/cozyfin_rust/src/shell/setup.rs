//! The first-run setup: which look the web page gets, and the client's own
//! settings beside it.

use std::collections::HashSet;

use cozyfin_config::{Hwdec, Settings};
use iced_core::gradient::Linear;
use iced_core::widget::Id;
use iced_core::{Alignment, Background, Border, Color, Element, Length, Padding, Radians};
use iced_widget::container::Style;
use iced_widget::{
    Space, Widget as _, button, checkbox, column, container, image, row, scrollable, text,
};

use crate::shell::controls;
use crate::shell::theme::{self, ButtonClass, CheckboxClass, ContainerClass, Theme, cozy, rgb};

pub const SETUP_SCROLL: Id = Id::new("shell-setup-scroll");

const TITLE: &str = "Welcome to Cozyfin";
const INTRODUCTION: &str =
    "Choose how Cozyfin looks. You can change all of this later in Client Settings.";

/// The looks on offer, left to right.
const LOOKS: [Look; 2] = [Look::Jellyfin, Look::Cozy];

/// The settings on each look's card, top to bottom.
const TOGGLES: [Toggle; 5] = [
    Toggle::ClickToPlay,
    Toggle::RememberTracks,
    Toggle::PasswordlessSignIn,
    Toggle::HideScrollbar,
    Toggle::HardwareDecoding,
];

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Look {
    Jellyfin,
    Cozy,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Toggle {
    ClickToPlay,
    RememberTracks,
    PasswordlessSignIn,
    HideScrollbar,
    HardwareDecoding,
}

impl Toggle {
    const fn label(self) -> &'static str {
        match self {
            Self::ClickToPlay => "Click Episode to Play",
            Self::RememberTracks => "Remember Tracks per Show",
            Self::PasswordlessSignIn => "Passwordless Sign-in",
            Self::HideScrollbar => "Hide Scrollbar",
            Self::HardwareDecoding => "Hardware Decoding",
        }
    }

    const fn help(self) -> &'static str {
        match self {
            Self::ClickToPlay => "Plays it instead of opening its page.",
            Self::RememberTracks => "Keeps your audio and subtitles for a show.",
            Self::PasswordlessSignIn => "No password prompt for profiles without one.",
            Self::HideScrollbar => "You can still scroll as usual.",
            // mpv is given its decoder as it starts, before the setup is shown.
            Self::HardwareDecoding => "Smoother 4K. Starts with the next launch.",
        }
    }

    fn read(self, settings: &Settings) -> bool {
        match self {
            Self::ClickToPlay => settings.click_to_play_episodes(),
            Self::RememberTracks => settings.remember_show_tracks(),
            Self::PasswordlessSignIn => settings.passwordless_sign_in(),
            Self::HideScrollbar => settings.hide_scrollbar(),
            Self::HardwareDecoding => settings.hwdec() != Hwdec::OFF,
        }
    }

    const fn write(self, settings: &mut Settings, on: bool) {
        match self {
            Self::ClickToPlay => settings.set_click_to_play_episodes(on),
            Self::RememberTracks => settings.set_remember_show_tracks(on),
            Self::PasswordlessSignIn => settings.set_passwordless_sign_in(on),
            Self::HideScrollbar => settings.set_hide_scrollbar(on),
            Self::HardwareDecoding => settings.set_hwdec(if on { Hwdec::AUTO } else { Hwdec::OFF }),
        }
    }

    fn control(self, look: Look) -> Id {
        Id::from(format!("shell-setup-{look:?}-{self:?}"))
    }
}

/// What a look's card is drawn with.
struct Palette {
    title: Color,
    help: Color,
    accent: Color,
    checkbox: CheckboxClass,
    button: ButtonClass,
    button_text: Color,
    card: ContainerClass,
}

impl Look {
    const fn title(self) -> &'static str {
        match self {
            Self::Jellyfin => "Jellyfin",
            Self::Cozy => "CozyTheme",
        }
    }

    const fn description(self) -> &'static str {
        match self {
            Self::Jellyfin => {
                "The standard Jellyfin look, with any custom CSS from your server or your account."
            }
            Self::Cozy => {
                "Cozyfin's own warm, cinematic look. Your custom CSS is kept, but not used."
            }
        }
    }

    const fn choose_label(self) -> &'static str {
        match self {
            Self::Jellyfin => "Use Jellyfin's look",
            Self::Cozy => "Use CozyTheme",
        }
    }

    const fn choose_control(self) -> Id {
        match self {
            Self::Jellyfin => Id::new("shell-setup-jellyfin-choose"),
            Self::Cozy => Id::new("shell-setup-cozy-choose"),
        }
    }

    fn palette(self) -> Palette {
        match self {
            Self::Jellyfin => Palette {
                title: theme::TEXT,
                help: theme::MUTED,
                accent: theme::ACCENT,
                checkbox: CheckboxClass::Standard,
                button: ButtonClass::Primary,
                button_text: Color::WHITE,
                card: ContainerClass::Card,
            },
            Self::Cozy => Palette {
                title: cozy::IVORY,
                help: cozy::DIM,
                accent: cozy::COPPER,
                checkbox: CheckboxClass::Cozy,
                button: ButtonClass::Cozy,
                button_text: cozy::INK,
                // Lamplight from above, over the dark, as on the theme's pages.
                card: painted(
                    fade(rgb(0x4a, 0x35, 0x28), cozy::PAPER),
                    Border {
                        color: Color {
                            a: 0.45,
                            ..cozy::COPPER
                        },
                        width: 1.0,
                        radius: 16.0.into(),
                    },
                ),
            },
        }
    }

    /// A library page in miniature: its tabs over a row of posters.
    fn preview<'a>(self) -> Element<'a, Message, Theme, iced_wgpu::Renderer> {
        let (tabs, posters, radius, screen) = match self {
            Self::Jellyfin => (
                row![
                    tab("Home", Color::WHITE, None),
                    tab("Movies", theme::MUTED, None),
                    tab("Shows", theme::MUTED, None),
                ],
                [
                    (rgb(0x3b, 0x5b, 0x7a), rgb(0x1d, 0x2b, 0x3a)),
                    (rgb(0x5a, 0x4a, 0x7c), rgb(0x2a, 0x22, 0x3c)),
                    (rgb(0x2f, 0x6b, 0x66), rgb(0x17, 0x33, 0x31)),
                    (rgb(0x6b, 0x6b, 0x6b), rgb(0x30, 0x30, 0x30)),
                ],
                3.0,
                painted(
                    Background::Color(theme::BACKGROUND),
                    Border {
                        radius: 3.0.into(),
                        ..Border::default()
                    },
                ),
            ),
            Self::Cozy => (
                row![
                    tab("Home", cozy::INK, Some(cozy::COPPER)),
                    tab("Movies", cozy::IVORY, Some(cozy::RAISED_HOVER)),
                    tab("Shows", cozy::IVORY, Some(cozy::RAISED_HOVER)),
                ],
                [
                    (rgb(0xe0, 0x8a, 0x4f), rgb(0x5a, 0x24, 0x1a)),
                    (rgb(0xc9, 0xa2, 0x6b), rgb(0x3f, 0x2c, 0x1d)),
                    (rgb(0xa8, 0x4a, 0x3c), rgb(0x2e, 0x14, 0x14)),
                    (rgb(0x7d, 0x86, 0x6a), rgb(0x26, 0x2a, 0x20)),
                ],
                10.0,
                painted(
                    fade(rgb(0x34, 0x26, 0x1e), cozy::BG),
                    Border {
                        color: cozy::LINE,
                        width: 1.0,
                        radius: 14.0.into(),
                    },
                ),
            ),
        };
        let posters = row(posters.map(|(top, bottom)| {
            container(Space::new())
                .width(Length::Fill)
                .height(Length::Fixed(72.0))
                .class(painted(
                    fade(top, bottom),
                    Border {
                        radius: radius.into(),
                        ..Border::default()
                    },
                ))
                .boxed()
        }))
        .spacing(8);
        container(column![tabs.spacing(6), posters].spacing(8))
            .width(Length::Fill)
            .padding(10)
            .class(screen)
            .boxed()
    }
}

fn tab(
    label: &str,
    color: Color,
    pill: Option<Color>,
) -> Element<'_, Message, Theme, iced_wgpu::Renderer> {
    let class = pill.map_or(ContainerClass::Transparent, |pill| {
        painted(
            Background::Color(pill),
            Border {
                radius: 11.0.into(),
                ..Border::default()
            },
        )
    });
    container(text(label).size(12).class(Some(color)))
        .padding(Padding::from([3, 10]))
        .class(class)
        .boxed()
}

/// From `top` to `bottom`, straight down.
fn fade(top: Color, bottom: Color) -> Background {
    Background::Gradient(
        Linear::new(Radians::PI)
            .add_stop(0.0, top)
            .add_stop(1.0, bottom)
            .into(),
    )
}

fn painted(background: Background, border: Border) -> ContainerClass {
    ContainerClass::Painted(Box::new(Style {
        text_color: Some(theme::TEXT),
        background: Some(background),
        border,
        ..Style::default()
    }))
}

#[derive(Clone, Debug)]
pub enum Message {
    Switch {
        look: Look,
        toggle: Toggle,
        on: bool,
    },
    Choose(Look),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    None,
    Finished,
}

/// Each look has toggles of its own. Nothing is saved until a look is chosen,
/// and then only that look's are.
pub struct Setup {
    current: cozyfin_config::CurrentSettings,
    on: HashSet<(Look, Toggle)>,
}

impl Setup {
    #[must_use]
    pub fn new(current: cozyfin_config::CurrentSettings) -> Self {
        let on = current.read(|settings| {
            TOGGLES
                .into_iter()
                .filter(|toggle| toggle.read(settings))
                .flat_map(|toggle| LOOKS.map(|look| (look, toggle)))
                .collect()
        });
        Self { current, on }
    }

    /// # Errors
    ///
    /// Returns the [`cozyfin_config::SettingsError`] of a save that could not be
    /// requested.
    pub fn update(&mut self, message: &Message) -> Result<Outcome, cozyfin_config::SettingsError> {
        match *message {
            Message::Switch { look, toggle, on } => {
                if on {
                    self.on.insert((look, toggle));
                } else {
                    self.on.remove(&(look, toggle));
                }
                Ok(Outcome::None)
            }
            Message::Choose(look) => {
                self.current.change(|settings| {
                    for toggle in TOGGLES {
                        toggle.write(settings, self.on.contains(&(look, toggle)));
                    }
                    settings.set_cozy_theme(look == Look::Cozy);
                    settings.finish_first_run_setup();
                })?;
                Ok(Outcome::Finished)
            }
        }
    }

    #[must_use]
    pub fn focus_target(&self) -> Option<Id> {
        Some(TOGGLES[0].control(LOOKS[0]))
    }

    #[must_use]
    pub fn view(&self) -> Element<'_, Message, Theme, iced_wgpu::Renderer> {
        let looks = row(LOOKS.map(|look| self.card(look))).spacing(20);
        let body = column![
            image(crate::shell::logo::handle())
                .width(Length::Fixed(crate::shell::logo::ABOUT_WIDTH)),
            text(TITLE).size(24),
            text(INTRODUCTION).class(Some(theme::MUTED)),
            looks,
        ]
        .spacing(12)
        .width(Length::Fill.max(752))
        .align_x(Alignment::Center);
        container(scrollable(container(body).padding(24).center_x(Length::Fill)).id(SETUP_SCROLL))
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .class(ContainerClass::Backdrop)
            .boxed()
    }

    fn card(&self, look: Look) -> Element<'_, Message, Theme, iced_wgpu::Renderer> {
        let palette = look.palette();
        let choose = Message::Choose(look);
        let toggles = column(TOGGLES.map(|toggle| self.toggle(look, toggle, &palette))).spacing(12);
        container(
            column![
                look.preview(),
                text(look.title()).size(20).class(Some(palette.title)),
                text(look.description()).size(13).class(Some(palette.help)),
                toggles,
                controls::accented(
                    look.choose_control(),
                    button(
                        text(look.choose_label())
                            .width(Length::Fill)
                            .center()
                            .class(Some(palette.button_text))
                    )
                    .on_press(choose.clone())
                    .width(Length::Fill)
                    .padding(Padding::from([12, 24]))
                    .class(palette.button),
                    choose,
                    palette.accent,
                ),
            ]
            .spacing(14),
        )
        .width(Length::Fill)
        .padding(Padding::from([18, 20]))
        .class(palette.card)
        .boxed()
    }

    fn toggle(
        &self,
        look: Look,
        toggle: Toggle,
        palette: &Palette,
    ) -> Element<'_, Message, Theme, iced_wgpu::Renderer> {
        let value = self.on.contains(&(look, toggle));
        let switch = move |on| Message::Switch { look, toggle, on };
        column![
            controls::accented(
                toggle.control(look),
                checkbox(value)
                    .label(toggle.label())
                    .on_toggle(switch)
                    .class(palette.checkbox),
                switch(!value),
                palette.accent,
            ),
            text(toggle.help()).size(13).class(Some(palette.help)),
        ]
        .spacing(3)
        .boxed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first_run() -> (cozyfin_config::CurrentSettings, Setup) {
        let dir = tempfile::tempdir().unwrap();
        let directories =
            cozyfin_paths::Directories::new(Some(dir.path().into()), Some(dir.path().into()));
        let settings = Settings::load(&directories).unwrap();
        let writer = cozyfin_config::SettingsWriter::start(settings, |_| {}).unwrap();
        (writer.current(), Setup::new(writer.current()))
    }

    #[test]
    fn the_jellyfin_look_is_offered_left_of_cozy_theme() {
        assert_eq!(LOOKS, [Look::Jellyfin, Look::Cozy]);
    }

    #[test]
    fn choosing_a_look_applies_it_and_finishes_the_setup() {
        for (look, cozy) in [(Look::Jellyfin, false), (Look::Cozy, true)] {
            let (settings, mut setup) = first_run();
            assert!(settings.read(Settings::first_run_setup_pending));
            assert_eq!(
                setup.update(&Message::Choose(look)).unwrap(),
                Outcome::Finished
            );
            assert_eq!(settings.read(Settings::cozy_theme), cozy);
            assert!(!settings.read(Settings::first_run_setup_pending));
        }
    }

    #[test]
    fn each_look_has_its_own_toggles_and_only_the_chosen_looks_are_saved() {
        for toggle in TOGGLES {
            for chosen in LOOKS {
                let (settings, mut setup) = first_run();
                let initial = settings.read(|settings| toggle.read(settings));
                let switch = Message::Switch {
                    look: Look::Cozy,
                    toggle,
                    on: !initial,
                };
                assert_eq!(setup.update(&switch).unwrap(), Outcome::None);
                assert_eq!(setup.on.contains(&(Look::Cozy, toggle)), !initial);
                assert_eq!(setup.on.contains(&(Look::Jellyfin, toggle)), initial);
                assert_eq!(settings.read(|settings| toggle.read(settings)), initial);

                setup.update(&Message::Choose(chosen)).unwrap();
                assert_eq!(
                    settings.read(|settings| toggle.read(settings)),
                    initial != (chosen == Look::Cozy),
                    "{toggle:?} with {chosen:?}"
                );
            }
        }
    }
}
