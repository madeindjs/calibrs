use crate::app::{App, Message, Route, TableScope};
use crate::theme;
use iced::widget::{Space, button, container, row, text, text_input};
use iced::{Alignment, Element, Length};
use iced_aw::DropDown;

/// Home › Comics › One Piece: every entry but the last one goes back to that level.
fn breadcrumb(app: &App) -> Element<'_, Message> {
    let mut path = row![].spacing(4).align_y(Alignment::Center);
    for (i, (label, route)) in app.breadcrumb().into_iter().enumerate() {
        if i > 0 {
            path = path.push(text("›").size(16).color(theme::MUTED));
        }
        path = path.push(match route {
            Some(route) => button(text(label).size(16))
                .on_press(Message::Navigate(route))
                .padding([4, 8])
                .style(theme::nav(false)),
            None => button(text(label).size(16))
                .padding([4, 8])
                .style(theme::nav(true)),
        });
    }
    path.into()
}

/// The "⋮" button with the entries that are not part of the browsing.
fn more_menu(app: &App) -> Element<'_, Message> {
    let trigger = button(text("⋮").size(18))
        .on_press(Message::MenuToggle(!app.menu_open))
        .padding([2, 12])
        .style(theme::secondary);
    let entry = |label: &'static str, route: Route, active: bool| {
        button(text(label).size(13))
            .on_press(Message::Navigate(route))
            .width(Length::Fill)
            .padding([7, 12])
            .style(theme::nav(active))
    };
    let menu = container(
        iced::widget::column![
            // Edits the books of the current breadcrumb (a series, a library type…).
            entry(
                "Edit metadata",
                Route::Table(TableScope::of(&app.route)),
                matches!(app.route, Route::Table(_))
            ),
            entry("Libraries", Route::Libraries, app.route.is_libraries()),
            entry("Settings", Route::Settings, app.route == Route::Settings),
        ]
        .spacing(2),
    )
    .padding(4)
    .width(180)
    .style(theme::menu);
    DropDown::new(trigger, menu, app.menu_open)
        .on_dismiss(Message::MenuToggle(false))
        .width(180)
        .alignment(iced_aw::drop_down::Alignment::BottomEnd)
        .offset(iced_aw::drop_down::Offset::new(0.0, 6.0))
        .into()
}

/// Breadcrumb on the left, search in the middle, "⋮" on the right: both sides take
/// the same share of the width so the search stays centered in the window.
pub fn view(app: &App) -> Element<'_, Message> {
    let search: Element<'_, Message> =
        if !(matches!(app.route, Route::Settings | Route::Reader(_)) || app.route.is_libraries()) {
            text_input("Search title, author, series…", &app.search)
                .on_input(Message::SearchChanged)
                .padding([7, 12])
                .size(14)
                .width(320)
                .style(theme::input)
                .into()
        } else {
            Space::new().into()
        };
    let bar = row![
        container(breadcrumb(app)).width(Length::Fill),
        search,
        container(more_menu(app))
            .width(Length::Fill)
            .align_right(Length::Fill),
    ]
    .spacing(10)
    .align_y(Alignment::Center);

    container(bar).padding([12, 20]).width(Length::Fill).into()
}
