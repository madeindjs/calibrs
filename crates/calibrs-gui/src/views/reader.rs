//! The built-in reader: the EPUB webview or a comic / PDF page, with a bar to turn
//! pages and see progress.

use crate::app::{App, Message};
use crate::reader::{PageViewer, ReaderState, ReaderView};
use crate::theme;
use iced::widget::{Space, button, column, container, image, mouse_area, row, slider, stack, text};
use iced::{Alignment, ContentFit, Element, Length};

pub fn view(app: &App) -> Element<'_, Message> {
    let Some(reader) = &app.reader else {
        return container(text("No book open").size(22))
            .center(Length::Fill)
            .into();
    };
    let content: Element<'_, Message> = match &reader.view {
        ReaderView::Web(controller) => iced_wry::webview(controller)
            .width(Length::Fill)
            .height(Length::Fill)
            .into(),
        ReaderView::Pages(viewer) => page(viewer),
    };
    column![content, bottom_bar(app, reader)].into()
}

/// The current page, fitted in the window. Clicking its left or right half turns
/// the page that way.
fn page(viewer: &PageViewer) -> Element<'_, Message> {
    let picture: Element<'_, Message> = match viewer.pages.get(&viewer.current) {
        Some(handle) => image(handle.clone())
            .content_fit(ContentFit::Contain)
            .width(Length::Fill)
            .height(Length::Fill)
            .into(),
        None if viewer.source.is_none() => loading("Opening the book…"),
        None => loading("Loading the page…"),
    };
    let half = |right| {
        mouse_area(Space::new().width(Length::Fill).height(Length::Fill))
            .on_press(Message::ReaderTurn(right))
    };
    stack![
        container(picture)
            .padding(8)
            .width(Length::Fill)
            .height(Length::Fill),
        row![half(false), half(true)],
    ]
    .into()
}

fn loading(label: &str) -> Element<'_, Message> {
    container(text(label).size(14).color(theme::MUTED))
        .center(Length::Fill)
        .into()
}

fn bottom_bar<'a>(app: &'a App, reader: &'a ReaderState) -> Element<'a, Message> {
    let turn = |label: &'static str, right: bool| {
        button(text(label).size(16))
            .on_press(Message::ReaderTurn(right))
            .padding([2, 12])
            .style(theme::secondary)
    };
    let fraction = reader.seeking.or(reader.fraction).unwrap_or(0.0);
    // The status toast would be hidden under the webview: show it here instead.
    let note = reader.error.as_deref().or(app.status.as_deref());
    let label: Element<'a, Message> = match note {
        Some(note) => row![
            text(note).size(13).color(theme::DANGER),
            button(text("✕").size(12))
                .on_press(Message::DismissStatus)
                .style(theme::secondary)
                .padding([2, 8]),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .into(),
        None => text(reader.label.as_deref().unwrap_or(""))
            .size(13)
            .color(theme::MUTED)
            .into(),
    };
    container(
        row![
            turn("‹", false),
            container(label).width(Length::Fill),
            slider(0.0..=1.0, fraction as f32, Message::ReaderSeek)
                .step(0.001_f32)
                .on_release(Message::ReaderSeekReleased)
                .width(260),
            text(format!("{:>3.0}%", fraction * 100.0))
                .size(13)
                .color(theme::MUTED)
                .width(44),
            turn("›", true),
        ]
        .spacing(12)
        .align_y(Alignment::Center),
    )
    .padding([8, 16])
    .into()
}
