use crate::app::{App, Message, Route};
use crate::theme;
use calibrs_core::model::SortBy;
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

    let library = app.route.library();
    let heading = match &app.route {
        Route::Books {
            author: Some(a), ..
        } => a.clone(),
        _ => library
            .and_then(|id| app.library_name(id))
            .unwrap_or("All libraries")
            .to_owned(),
    };
    if !detail {
        bar = bar.push(text(heading).size(20));
        bar = bar.push(Space::new().width(12));
        bar = bar.push(tab(
            "Series",
            Route::Series(library),
            matches!(app.route, Route::Series(_)),
        ));
        bar = bar.push(tab(
            "Books",
            Route::Books {
                library,
                author: None,
            },
            matches!(app.route, Route::Books { author: None, .. }),
        ));
        bar = bar.push(tab(
            "Authors",
            Route::Authors(library),
            matches!(app.route, Route::Authors(_)),
        ));
        bar = bar.push(tab(
            "Table",
            Route::Table(library),
            matches!(app.route, Route::Table(_)),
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
    if app.route.is_grid() || matches!(app.route, Route::Table(_)) {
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
