use crate::app::{App, Message, Route};
use crate::theme;
use iced::widget::{Space, button, column, container, progress_bar, row, scrollable, text};
use iced::{Alignment, Element, Length};

fn nav<'a>(label: impl Into<String>, route: Route, active: bool) -> Element<'a, Message> {
    button(text(label.into()).size(14))
        .on_press(Message::Navigate(route))
        .width(Length::Fill)
        .padding([8, 12])
        .style(theme::nav(active))
        .into()
}

fn section<'a>(label: &'a str) -> Element<'a, Message> {
    container(text(label).size(11).color(theme::MUTED))
        .padding([12, 12])
        .into()
}

pub fn view(app: &App) -> Element<'_, Message> {
    let current = app.route.library();
    let in_all =
        current.is_none() && app.route.is_grid() || matches!(app.route, Route::Authors(None));
    let mut items = column![
        container(text("calibrs").size(24).color(theme::ACCENT)).padding([18, 12]),
        section("BROWSE"),
        nav(
            "Series",
            Route::Series(None),
            in_all && matches!(app.route, Route::Series(_))
        ),
        nav(
            "Books",
            Route::Books {
                library: None,
                author: None
            },
            in_all && matches!(app.route, Route::Books { .. })
        ),
        nav(
            "Authors",
            Route::Authors(None),
            matches!(app.route, Route::Authors(None))
        ),
        section("EDIT"),
        nav(
            "Metadata table",
            Route::Table(None),
            matches!(app.route, Route::Table(_))
        ),
        section("LIBRARIES"),
    ]
    .spacing(2);

    for lib in &app.libraries {
        let route = if lib.kind.folder_is_series() {
            Route::Series(Some(lib.id))
        } else {
            Route::Books {
                library: Some(lib.id),
                author: None,
            }
        };
        let mut entry = column![
            row![
                text(&lib.name).size(14).width(Length::Fill),
                text(lib.kind.label()).size(10).color(theme::MUTED),
            ]
            .align_y(Alignment::Center)
        ]
        .spacing(4);
        if let Some(p) = app.scanning.get(&lib.id) {
            let value = if p.total == 0 {
                0.0
            } else {
                p.done as f32 / p.total as f32
            };
            entry = entry.push(progress_bar(0.0..=1.0, value).girth(3));
        }
        items = items.push(
            button(entry)
                .on_press(Message::Navigate(route))
                .width(Length::Fill)
                .padding([8, 12])
                .style(theme::nav(current == Some(lib.id))),
        );
    }
    if app.libraries.is_empty() {
        items = items
            .push(container(text("No library yet").size(13).color(theme::MUTED)).padding([4, 12]));
    }

    let bottom = nav("⚙  Settings", Route::Settings, app.route == Route::Settings);
    container(
        column![
            scrollable(items).height(Length::Fill),
            Space::new().height(8),
            bottom
        ]
        .padding(10)
        .height(Length::Fill),
    )
    .width(230)
    .height(Length::Fill)
    .style(theme::sidebar)
    .into()
}
