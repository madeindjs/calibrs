use crate::app::{App, Message, Route};
use crate::theme;
use calibrs_core::model::Scope;
use iced::widget::{Space, button, column, container, progress_bar, row, scrollable, text};
use iced::{Alignment, Element, Length};

fn nav<'a>(label: &str, route: Route, active: bool) -> Element<'a, Message> {
    nav_count(label, None, route, active)
}

fn nav_count<'a>(
    label: &str,
    count: Option<i64>,
    route: Route,
    active: bool,
) -> Element<'a, Message> {
    let mut content =
        row![text(label.to_owned()).size(14).width(Length::Fill)].align_y(Alignment::Center);
    if let Some(n) = count {
        content = content.push(text(n.to_string()).size(12).color(theme::MUTED));
    }
    button(content)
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
    let scope = app.route.scope();
    let mut items = column![section("LIBRARY")].spacing(2);
    // One entry per library type that has at least one library.
    for (kind, count) in &app.kind_counts {
        if !app.libraries.iter().any(|l| l.kind == *kind) {
            continue;
        }
        let target = Scope::Kind(*kind);
        let route = if kind.folder_is_series() {
            Route::Series(target)
        } else {
            Route::Books {
                scope: target,
                author: None,
            }
        };
        items = items.push(nav_count(
            kind.label(),
            Some(*count),
            route,
            scope == target && app.route.is_browse(),
        ));
    }
    let mut items = items
        .push(section("EDIT"))
        .push(nav(
            "Metadata table",
            Route::Table(Scope::All),
            matches!(app.route, Route::Table(_)),
        ))
        .push(section("LIBRARIES"));

    for lib in &app.libraries {
        let route = if lib.kind.folder_is_series() {
            Route::Series(Scope::Library(lib.id))
        } else {
            Route::Books {
                scope: Scope::Library(lib.id),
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
                .style(theme::nav(scope == Scope::Library(lib.id))),
        );
    }
    if app.libraries.is_empty() {
        items = items
            .push(container(text("No library yet").size(13).color(theme::MUTED)).padding([4, 12]));
    }

    if !app.devices.is_empty() {
        items = items.push(section("DEVICES"));
        for dev in &app.devices {
            let name = dev
                .mount
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let route = Route::Device(dev.mount.clone());
            let mut content = row![
                text(dev.kind.label()).size(14).width(Length::Fill),
                text(name).size(10).color(theme::MUTED),
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            if let Some(n) = dev.book_count {
                content = content.push(text(n.to_string()).size(12).color(theme::MUTED));
            }
            items = items.push(
                button(content)
                    .on_press(Message::Navigate(route.clone()))
                    .width(Length::Fill)
                    .padding([8, 12])
                    .style(theme::nav(app.route == route)),
            );
        }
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
