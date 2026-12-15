use crate::app::{App, Message, Route};
use crate::theme;
use calibrs_core::model::{Scope, SortBy};
use iced::widget::{Space, button, container, pick_list, row, slider, text, text_input};
use iced::{Alignment, Element, Length};

fn tab<'a>(label: &'a str, route: Route, active: bool) -> Element<'a, Message> {
    button(text(label).size(14))
        .on_press(Message::Navigate(route))
        .padding([6, 14])
        .style(theme::nav(active))
        .into()
}

pub fn view(app: &App) -> Element<'_, Message> {
    let mut bar = row![].spacing(10).align_y(Alignment::Center);

    let detail = matches!(app.route, Route::SeriesDetail(_) | Route::BookDetail(_));
    if detail
        || matches!(
            app.route,
            Route::Books {
                author: Some(_),
                ..
            }
        )
    {
        bar = bar.push(
            button(text("←  Back").size(14))
                .on_press(Message::Back)
                .padding([6, 12])
                .style(theme::secondary),
        );
    }

    let scope = app.route.scope();
    let heading = match &app.route {
        Route::Books {
            author: Some(a), ..
        } => a.clone(),
        Route::Device(mount) => app
            .devices
            .iter()
            .find(|d| &d.mount == mount)
            .map_or("Device", |d| d.kind.label())
            .to_owned(),
        _ => match scope {
            Scope::All => "All libraries".to_owned(),
            Scope::Kind(k) => k.label().to_owned(),
            Scope::Library(id) => app.library_name(id).unwrap_or("Library").to_owned(),
        },
    };
    let table = matches!(app.route, Route::Table(_));
    if table {
        bar = bar.push(text("Edit metadata").size(20));
    } else if matches!(app.route, Route::Device(_)) {
        bar = bar.push(text(heading).size(20));
    } else if !detail {
        bar = bar.push(text(heading).size(20));
        bar = bar.push(Space::new().width(12));
        bar = bar.push(tab(
            "Series",
            Route::Series(scope),
            matches!(app.route, Route::Series(_)),
        ));
        bar = bar.push(tab(
            "Books",
            Route::Books {
                scope,
                author: None,
            },
            matches!(app.route, Route::Books { author: None, .. }),
        ));
        bar = bar.push(tab(
            "Authors",
            Route::Authors(scope),
            matches!(app.route, Route::Authors(_)),
        ));
    }
    bar = bar.push(Space::new().width(Length::Fill));

    if app.route.is_grid() {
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
    }
    if app.route.is_grid() {
        bar = bar.push(pick_list(SortBy::ALL, Some(app.sort), Message::SortChanged).text_size(13));
    }
    bar = bar.push(
        text_input("Search title, author, series…", &app.search)
            .on_input(Message::SearchChanged)
            .padding([7, 12])
            .size(14)
            .width(260)
            .style(theme::input),
    );

    container(bar).padding([12, 20]).width(Length::Fill).into()
}
