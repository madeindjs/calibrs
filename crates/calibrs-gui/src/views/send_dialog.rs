//! Dialog asking which Kobo a comic is for: its screen size and whether it
//! shows colours.

use crate::app::{Message, ScreenChoice, SendDialog};
use crate::theme;
use calibrs_core::device;
use iced::widget::{
    Space, button, column, container, mouse_area, opaque, pick_list, row, stack, text, text_input,
    toggler,
};
use iced::{Alignment, Element, Length};

/// Draw the dialog over `content`; clicking outside of it cancels.
pub fn overlay<'a>(dialog: &'a SendDialog, content: Element<'a, Message>) -> Element<'a, Message> {
    let shade = mouse_area(
        container(Space::new())
            .width(Length::Fill)
            .height(Length::Fill)
            .style(theme::fade(0.7)),
    )
    .on_press(Message::SendDialogCancel);
    stack![
        content,
        opaque(shade),
        container(opaque(panel(dialog))).center(Length::Fill),
    ]
    .into()
}

fn label(s: &str) -> Element<'_, Message> {
    text(s).size(13).width(110).into()
}

fn panel(dialog: &SendDialog) -> Element<'_, Message> {
    let profile = dialog.profile();
    let detected = match dialog.device.model {
        Some(m) => format!("Connected: {}", m.name),
        None => "The connected model was not recognised: pick yours.".to_owned(),
    };
    let side = |value: &str, placeholder: &'static str, on_input: fn(String) -> Message| {
        text_input(placeholder, value)
            .on_input(on_input)
            .on_submit_maybe(profile.as_ref().map(|_| Message::SendDialogConfirm))
            .padding(8)
            .width(90)
            .style(theme::input)
    };
    let size_hint: Element<'_, Message> = if profile.is_some() {
        text("pixels, in portrait")
            .size(12)
            .color(theme::MUTED)
            .into()
    } else {
        text(format!(
            "between {} and {} pixels",
            device::MIN_SIDE,
            device::MAX_SIDE
        ))
        .size(12)
        .color(theme::DANGER)
        .into()
    };
    let color_hint = if dialog.color {
        "Pages keep their colours, for Kaleido screens (Clara Colour, Libra Colour)."
    } else {
        "Pages are converted to grayscale and their contrast tuned for e-ink."
    };

    let content = column![
        column![
            text(if dialog.resend {
                format!("Resend “{}”", dialog.title)
            } else if dialog.books.len() == 1 {
                format!("Send “{}”", dialog.title)
            } else {
                format!("Send {}", dialog.title)
            })
            .size(20),
            text(detected).size(12).color(theme::MUTED),
        ]
        .spacing(4),
        row![
            label("Model"),
            pick_list(
                ScreenChoice::all(),
                Some(dialog.screen),
                Message::SendDialogScreen
            )
            .text_size(13)
            .padding(8),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
        row![
            label("Screen size"),
            side(&dialog.width, "width", Message::SendDialogWidth),
            text("×").size(13),
            side(&dialog.height, "height", Message::SendDialogHeight),
            size_hint,
        ]
        .spacing(10)
        .align_y(Alignment::Center),
        row![
            label("Colours"),
            column![
                toggler(dialog.color)
                    .label(if dialog.color { "On" } else { "Off" })
                    .on_toggle(Message::SendDialogColor),
                text(color_hint).size(12).color(theme::MUTED),
            ]
            .spacing(4),
        ]
        .spacing(10),
        row![
            Space::new().width(Length::Fill),
            button(text("Cancel"))
                .on_press(Message::SendDialogCancel)
                .padding([8, 16])
                .style(theme::secondary),
            button(text(format!("Send to {}", dialog.device.kind.label())))
                .on_press_maybe(profile.map(|_| Message::SendDialogConfirm))
                .padding([8, 22])
                .style(theme::primary),
        ]
        .spacing(10),
    ]
    .spacing(18)
    .width(560);
    container(content)
        .padding(24)
        .style(theme::details_card)
        .into()
}
