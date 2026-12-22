//! Dark theme in the spirit of Kavita.

use iced::widget::{button, container, text_input};
use iced::{Background, Border, Color, Shadow, Theme, Vector, color};

pub const BG: Color = color!(0x121212);
pub const SURFACE: Color = color!(0x24242a);
pub const SURFACE_HOVER: Color = color!(0x2f2f37);
pub const ACCENT: Color = color!(0x4ac694);
pub const TEXT: Color = color!(0xe6e6e6);
pub const MUTED: Color = color!(0x9a9aa3);
pub const WARNING: Color = color!(0xf0a030);
pub const DANGER: Color = color!(0xe5534b);

pub fn theme() -> Theme {
    Theme::custom(
        "calibrs",
        iced::theme::Palette {
            background: BG,
            text: TEXT,
            primary: ACCENT,
            success: ACCENT,
            warning: color!(0xe3b341),
            danger: DANGER,
        },
    )
}

/// Cover of the background that hides a screen while it appears (`alpha` 1 = hidden).
pub fn fade(alpha: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(Color { a: alpha, ..BG })),
        ..Default::default()
    }
}

pub fn panel(_: &Theme) -> container::Style {
    container::Style {
        background: Some(SURFACE.into()),
        border: Border {
            radius: 8.0.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

/// Card that keeps the book details readable over the page backdrop.
pub fn details_card(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Color { a: 0.92, ..BG }.into()),
        border: Border {
            color: Color::from_rgba(1.0, 1.0, 1.0, 0.06),
            width: 1.0,
            radius: 12.0.into(),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.4),
            offset: Vector::new(0.0, 8.0),
            blur_radius: 24.0,
        },
        ..Default::default()
    }
}

pub fn placeholder_cover(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color!(0x34343c))),
        border: Border {
            radius: 6.0.into(),
            ..Default::default()
        },
        text_color: Some(MUTED),
        ..Default::default()
    }
}

pub fn badge(_: &Theme) -> container::Style {
    container::Style {
        background: Some(
            Color {
                a: 0.85,
                ..color!(0x000000)
            }
            .into(),
        ),
        border: Border {
            radius: 4.0.into(),
            ..Default::default()
        },
        text_color: Some(TEXT),
        ..Default::default()
    }
}

/// Tag shown on books that are already on a connected device.
pub fn on_device(_: &Theme) -> container::Style {
    container::Style {
        background: Some(color!(0x2fc36b).into()),
        border: Border {
            radius: 10.0.into(),
            ..Default::default()
        },
        text_color: Some(color!(0x04200f)),
        ..Default::default()
    }
}

/// Small e-reader outline drawn next to the "on <device>" label.
pub fn device_icon(_: &Theme) -> container::Style {
    container::Style {
        border: Border {
            color: color!(0x04200f),
            width: 1.5,
            radius: 2.0.into(),
        },
        ..Default::default()
    }
}

pub fn pill(_: &Theme) -> container::Style {
    container::Style {
        background: Some(color!(0xe0a030).into()),
        border: Border {
            radius: 10.0.into(),
            ..Default::default()
        },
        text_color: Some(color!(0x1a1204)),
        ..Default::default()
    }
}

pub fn read_badge(_: &Theme) -> container::Style {
    container::Style {
        background: Some(ACCENT.into()),
        border: Border {
            radius: 10.0.into(),
            ..Default::default()
        },
        text_color: Some(BG),
        ..Default::default()
    }
}

pub fn progress_track(_: &Theme) -> container::Style {
    container::Style {
        background: Some(color!(0x3a3a42).into()),
        ..Default::default()
    }
}

pub fn progress_fill(_: &Theme) -> container::Style {
    container::Style {
        background: Some(ACCENT.into()),
        ..Default::default()
    }
}

/// Strip at the bottom of the window showing background jobs.
pub fn activity_bar(_: &Theme) -> container::Style {
    container::Style {
        background: Some(SURFACE.into()),
        text_color: Some(TEXT),
        ..Default::default()
    }
}

pub fn status_bar(_: &Theme) -> container::Style {
    container::Style {
        background: Some(SURFACE.into()),
        text_color: Some(TEXT),
        border: Border {
            radius: 6.0.into(),
            ..Default::default()
        },
        shadow: Shadow {
            color: Color::BLACK,
            offset: Vector::new(0.0, 2.0),
            blur_radius: 8.0,
        },
        ..Default::default()
    }
}

/// Transparent card button that lights up on hover.
pub fn card(_: &Theme, status: button::Status) -> button::Style {
    let bg = match status {
        button::Status::Hovered | button::Status::Pressed => Some(SURFACE_HOVER.into()),
        _ => None,
    };
    button::Style {
        background: bg,
        text_color: TEXT,
        border: Border {
            radius: 8.0.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

/// Sidebar entries; `active` marks the current route.
pub fn nav(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let bg = match (active, status) {
            (true, _) => Some(SURFACE_HOVER.into()),
            (false, button::Status::Hovered) => Some(SURFACE.into()),
            _ => None,
        };
        button::Style {
            background: bg,
            text_color: if active { ACCENT } else { TEXT },
            border: Border {
                radius: 6.0.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }
}

pub fn primary(_: &Theme, status: button::Status) -> button::Style {
    let base = match status {
        button::Status::Hovered => color!(0x5fd8a6),
        button::Status::Disabled => color!(0x2d5a47),
        _ => ACCENT,
    };
    button::Style {
        background: Some(base.into()),
        text_color: BG,
        border: Border {
            radius: 6.0.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

pub fn secondary(_: &Theme, status: button::Status) -> button::Style {
    button::Style {
        background: Some(
            if matches!(status, button::Status::Hovered) {
                SURFACE_HOVER
            } else {
                SURFACE
            }
            .into(),
        ),
        text_color: TEXT,
        border: Border {
            radius: 6.0.into(),
            width: 1.0,
            color: color!(0x3a3a42),
        },
        ..Default::default()
    }
}

/// One choice in a list of options; `selected` outlines it in the accent color.
pub fn option(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(
                if selected || hovered {
                    SURFACE_HOVER
                } else {
                    SURFACE
                }
                .into(),
            ),
            text_color: TEXT,
            border: Border {
                radius: 6.0.into(),
                width: 1.0,
                color: if selected { ACCENT } else { color!(0x3a3a42) },
            },
            ..Default::default()
        }
    }
}

/// Radio dot drawn at the start of an option.
pub fn radio_dot(selected: bool) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        // Selected: an accent ring around a light center.
        background: selected.then(|| TEXT.into()),
        border: Border {
            radius: 7.0.into(),
            width: if selected { 4.0 } else { 1.5 },
            color: if selected { ACCENT } else { MUTED },
        },
        ..Default::default()
    }
}

pub fn danger(_: &Theme, status: button::Status) -> button::Style {
    button::Style {
        background: Some(
            if matches!(status, button::Status::Hovered) {
                DANGER
            } else {
                SURFACE
            }
            .into(),
        ),
        text_color: if matches!(status, button::Status::Hovered) {
            TEXT
        } else {
            DANGER
        },
        border: Border {
            radius: 6.0.into(),
            width: 1.0,
            color: DANGER,
        },
        ..Default::default()
    }
}

pub fn input(theme: &Theme, status: text_input::Status) -> text_input::Style {
    let mut s = text_input::default(theme, status);
    s.background = SURFACE.into();
    s.border = Border {
        radius: 6.0.into(),
        width: 1.0,
        color: color!(0x3a3a42),
    };
    s
}

/// Floating context menu panel.
pub fn menu(_: &Theme) -> container::Style {
    container::Style {
        background: Some(SURFACE.into()),
        text_color: Some(TEXT),
        border: Border {
            radius: 8.0.into(),
            width: 1.0,
            color: color!(0x3a3a42),
        },
        shadow: Shadow {
            color: Color {
                a: 0.6,
                ..Color::BLACK
            },
            offset: Vector::new(0.0, 4.0),
            blur_radius: 16.0,
        },
        ..Default::default()
    }
}

pub fn menu_item(_: &Theme, status: button::Status) -> button::Style {
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        background: hovered.then(|| SURFACE_HOVER.into()),
        text_color: if hovered { ACCENT } else { TEXT },
        border: Border {
            radius: 5.0.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

/// The area around an open context menu stays visible (no dimming).
pub fn context_menu_backdrop(_: &Theme, _: iced_aw::style::Status) -> iced_aw::context_menu::Style {
    iced_aw::context_menu::Style {
        background: Color::TRANSPARENT.into(),
    }
}

/// Table row with unsaved edits.
pub fn dirty_row(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Color { a: 0.12, ..ACCENT }.into()),
        ..Default::default()
    }
}

pub fn clear_row(_: &Theme) -> container::Style {
    container::Style::default()
}
