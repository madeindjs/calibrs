//! The About page: version, licence and where the project lives.

use crate::app::{App, Message};
use crate::theme;
use crate::views::settings::card;
use iced::widget::{button, column, container, image, row, scrollable, text};
use iced::{Alignment, Element, Length};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const LICENSE: &str = env!("CARGO_PKG_LICENSE");
pub const REPO_URL: &str = "https://github.com/madeindjs/calibrs";
pub const WEBSITE_URL: &str = "https://calibrs.rsseau.fr";

fn changelog_url() -> String {
    format!("{REPO_URL}/releases")
}

/// A button opening `url` in the browser, with the address underneath.
fn link<'a>(label: &'a str, url: String) -> Element<'a, Message> {
    button(
        column![
            text(label).size(14),
            text(url.clone()).size(12).color(theme::MUTED),
        ]
        .spacing(2),
    )
    .on_press(Message::OpenLink(url))
    .width(Length::Fill)
    .padding([8, 10])
    .style(theme::nav(false))
    .into()
}

pub fn view(_app: &App) -> Element<'_, Message> {
    let logo = image(image::Handle::from_bytes(
        &include_bytes!("../../../../assets/logo.png")[..],
    ))
    .width(96)
    .height(96);
    let header = row![
        logo,
        column![
            text("calibrs").size(28),
            text(format!("Version {VERSION}"))
                .size(13)
                .color(theme::MUTED),
            text("Manage ebook, comic and manga libraries (EPUB, CBZ, CBR, PDF).")
                .size(13)
                .color(theme::MUTED),
        ]
        .spacing(4),
    ]
    .spacing(18)
    .align_y(Alignment::Center);

    let links = column![
        link("Website", WEBSITE_URL.to_owned()),
        link("Source code on GitHub", REPO_URL.to_owned()),
        link("Changelog", changelog_url()),
        link("Report an issue", format!("{REPO_URL}/issues")),
    ]
    .spacing(2);

    let license = column![
        text(format!(
            "calibrs is free software, released under the GNU Affero General Public License v3.0 ({LICENSE})."
        ))
        .size(13),
        link("Read the licence", format!("{REPO_URL}/blob/main/LICENSE")),
    ]
    .spacing(10);

    let credits = column![
        text("Built on the work of other open source projects:")
            .size(13)
            .color(theme::MUTED),
        link("iced (user interface)", "https://iced.rs".to_owned()),
        link(
            "foliate-js (EPUB reader)",
            "https://github.com/johnfactotum/foliate-js".to_owned()
        ),
        link(
            "kepubverto (EPUB to KEPUB)",
            "https://github.com/veripublica/kepubverto".to_owned()
        ),
        link(
            "comically (comics to EPUB)",
            "https://github.com/nicoburniske/comically".to_owned()
        ),
    ]
    .spacing(6);

    // The column is capped in width: center it in the window.
    scrollable(
        container(
            column![
                container(header).padding([8, 18]),
                card("Links", links),
                card("Licence", license),
                card("Credits", credits),
            ]
            .spacing(16)
            .padding([0, 20])
            .max_width(900),
        )
        .center_x(Length::Fill),
    )
    .height(Length::Fill)
    .into()
}
