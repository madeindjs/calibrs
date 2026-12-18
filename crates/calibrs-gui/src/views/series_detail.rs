use crate::app::{App, Message};
use crate::theme;
use crate::views::grid::{self, SPACING};
use calibrs_core::model::ReadStatus;
use iced::widget::{Row, button, column, container, image, row, scrollable, text};
use iced::{ContentFit, Element, Length};

pub fn view(app: &App) -> Element<'_, Message> {
    let Some(series) = &app.series else {
        return text("Loading…").into();
    };

    let cover: Element<'_, Message> = match &series.cover_path {
        Some(p) => image(image::Handle::from_path(p))
            .width(200)
            .height(300)
            .content_fit(ContentFit::Cover)
            .border_radius(8.0)
            .into(),
        None => container(text("No cover").color(theme::MUTED))
            .center(Length::Fill)
            .width(200)
            .height(300)
            .style(theme::placeholder_cover)
            .into(),
    };

    let all_read = series.book_count > 0 && series.read_count == series.book_count;
    let next_unread = app
        .series_books
        .iter()
        .find(|c| !c.read)
        .or(app.series_books.first())
        .and_then(|c| c.on_open.clone());

    let mut actions = row![].spacing(10);
    if let Some(open) = next_unread {
        let label = if series.read_count == 0 {
            "▶  Start reading"
        } else {
            "▶  Continue"
        };
        actions = actions.push(
            button(text(label))
                .on_press(open)
                .padding([8, 18])
                .style(theme::primary),
        );
    }
    actions = actions.push(
        button(text(if all_read {
            "Mark all unread"
        } else {
            "Mark all read"
        }))
        .on_press(Message::SetSeriesRead(
            series.id,
            if all_read {
                ReadStatus::Unread
            } else {
                ReadStatus::Read
            },
        ))
        .padding([8, 18])
        .style(theme::secondary),
    );

    let has_cbr = series.convertible_count > 0;
    if has_cbr {
        actions = actions.push(
            button(text("Convert CBR to CBZ"))
                .on_press(Message::ConvertSeries(series.id))
                .padding([8, 18])
                .style(theme::secondary),
        );
    }

    if let Some(device) = app.devices.first() {
        actions = actions.push(
            button(text(format!("Send to {}", device.kind.label())))
                .on_press(Message::SendSeriesToKobo(series.id))
                .padding([8, 18])
                .style(theme::secondary),
        );
    }

    let library = app.library_name(series.library_id).unwrap_or_default();
    let mut info = column![
        text(&series.name).size(30),
        text(format!(
            "{library} · {} books · {} read",
            series.book_count, series.read_count
        ))
        .color(theme::MUTED),
        actions,
    ]
    .spacing(14);
    if let Some(desc) = &series.description {
        info = info.push(text(desc).size(14));
    }

    let header = row![cover, info.width(Length::Fill)].spacing(28);
    let volumes = Row::with_children(app.series_books.iter().enumerate().map(|(i, c)| {
        let width = app.config.card_width;
        grid::reveal(c, i, app.anim_elapsed, width)
    }))
    .spacing(SPACING)
    .wrap()
    .vertical_spacing(SPACING);

    scrollable(
        column![header, text("Volumes").size(18), volumes]
            .spacing(24)
            .padding(grid::PADDING)
            .width(Length::Fill),
    )
    .height(Length::Fill)
    .into()
}
