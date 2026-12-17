use crate::app::{App, Message, Route, TableScope};
use crate::theme;
use iced::widget::text::Wrapping;
use iced::widget::{Space, button, container, responsive, row, text, text_input};
use iced::{Alignment, Element, Length};
use iced_aw::DropDown;

/// Rough width of a character of the breadcrumb, at size 16.
const CHAR_WIDTH: f32 = 8.5;
/// Width of an entry besides its label: padding, spacing and the "›" separator.
const ENTRY_CHROME: f32 = 34.0;
/// Labels are never shortened below this many characters.
const MIN_LABEL: usize = 8;

/// Shortens the longest labels first (ending them with "…") until they fit in
/// `budget` characters, so short entries such as "Home" stay whole.
fn fit_labels(labels: &[String], budget: usize) -> Vec<String> {
    let lens: Vec<usize> = labels.iter().map(|l| l.chars().count()).collect();
    let longest = lens.iter().copied().max().unwrap_or(0);
    let mut cap = longest;
    while cap > MIN_LABEL && lens.iter().map(|&n| n.min(cap)).sum::<usize>() > budget {
        cap -= 1;
    }
    labels
        .iter()
        .zip(lens)
        .map(|(label, n)| {
            if n <= cap {
                label.clone()
            } else {
                let kept: String = label.chars().take(cap - 1).collect();
                format!("{}…", kept.trim_end())
            }
        })
        .collect()
}

/// Home › Comics › One Piece: every entry but the last one goes back to that level.
/// Labels are shortened to fit on one line in `width`.
fn breadcrumb(app: &App, width: f32) -> Element<'_, Message> {
    let entries = app.breadcrumb();
    let labels: Vec<String> = entries.iter().map(|(label, _)| label.clone()).collect();
    let room = width - ENTRY_CHROME * entries.len() as f32;
    let labels = fit_labels(&labels, (room / CHAR_WIDTH).max(0.0) as usize);

    let mut path = row![].spacing(4).align_y(Alignment::Center);
    for (i, ((_, route), label)) in entries.into_iter().zip(labels).enumerate() {
        if i > 0 {
            path = path.push(text("›").size(16).color(theme::MUTED));
        }
        let label = text(label).size(16).wrapping(Wrapping::None);
        path = path.push(match route {
            Some(route) => button(label)
                .on_press(Message::Navigate(route))
                .padding([4, 8])
                .style(theme::nav(false)),
            None => button(label).padding([4, 8]).style(theme::nav(true)),
        });
    }
    // The estimate of the width of the text is rough: never spill on the search.
    container(path).clip(true).into()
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
            entry("About", Route::About, app.route == Route::About),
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
        if !(matches!(app.route, Route::Settings | Route::About | Route::Reader(_))
            || app.route.is_libraries())
        {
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
        responsive(move |size| breadcrumb(app, size.width))
            .width(Length::Fill)
            .height(Length::Shrink),
        search,
        container(more_menu(app))
            .width(Length::Fill)
            .align_right(Length::Fill),
    ]
    .spacing(10)
    .align_y(Alignment::Center);

    container(bar).padding([12, 20]).width(Length::Fill).into()
}

#[cfg(test)]
mod tests {
    use super::fit_labels;

    fn labels(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn short_labels_are_kept_whole() {
        let l = labels(&["Home", "Comics", "One Piece"]);
        assert_eq!(fit_labels(&l, 100), l);
    }

    #[test]
    fn longest_labels_are_shortened_first() {
        let l = labels(&[
            "Home",
            "Comics",
            "A very long series name",
            "An even longer book title here",
        ]);
        let fitted = fit_labels(&l, 40);
        assert_eq!(fitted[0], "Home");
        assert_eq!(fitted[1], "Comics");
        assert!(fitted[2].ends_with('…') && fitted[3].ends_with('…'));
        assert!(fitted.iter().map(|s| s.chars().count()).sum::<usize>() <= 40);
    }

    #[test]
    fn labels_never_go_below_the_minimum() {
        let l = labels(&["Home", "Seriously long series name"]);
        assert_eq!(fit_labels(&l, 0), labels(&["Home", "Serious…"]));
    }
}
