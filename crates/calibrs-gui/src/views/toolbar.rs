use crate::app::{App, Message, Route};
use crate::theme;
use calibrs_core::model::SortBy;
use iced::widget::{Space, button, container, pick_list, row, slider, text, text_input};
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
            entry(
                "Metadata table",
                Route::Table,
                matches!(app.route, Route::Table)
            ),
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

pub fn view(app: &App) -> Element<'_, Message> {
    let mut bar = row![breadcrumb(app), Space::new().width(Length::Fill)]
        .spacing(10)
        .align_y(Alignment::Center);

    let grid = app.route.is_grid() && !app.searching();
    if grid && !matches!(app.route, Route::Home) {
        bar = bar.push(text("Size").size(12).color(theme::MUTED));
        bar = bar.push(
            slider(
                110.0..=260.0,
                app.config.card_width,
                Message::CardWidthChanged,
            )
            .on_release(Message::CardWidthReleased)
            .width(100),
        );
        bar = bar.push(pick_list(SortBy::ALL, Some(app.sort), Message::SortChanged).text_size(13));
    }
    if app.route != Route::Settings {
        bar = bar.push(
            text_input("Search title, author, series…", &app.search)
                .on_input(Message::SearchChanged)
                .padding([7, 12])
                .size(14)
                .width(320)
                .style(theme::input),
        );
    }
    bar = bar.push(more_menu(app));

    container(bar).padding([12, 20]).width(Length::Fill).into()
}
