//! Virtualized grid of cover cards: only the rows intersecting the viewport
//! (plus a small buffer) are built, the rest is replaced by spacers.

use crate::app::Message;
use crate::theme;
use crate::views::book_fx::book;
use crate::views::fan::{Layer, fan};
use iced::widget::{
    Space, button, column, container, hover, image, mouse_area, responsive, row, scrollable, stack,
    text,
};
use iced::{Alignment, Element, Length, Padding, Size, Vector};
use iced_aw::ContextMenu;
use std::path::PathBuf;

pub const GRID_ID: &str = "cover-grid";
pub const SPACING: f32 = 14.0;
pub const PADDING: f32 = 20.0;
/// Space under the cover: two lines of title + one line of subtitle.
pub const TEXT_HEIGHT: f32 = 58.0;
pub const CARD_PADDING: f32 = 6.0;
const BUFFER_ROWS: usize = 2;
/// Time one card takes to slide into place.
pub const CARD_REVEAL: f32 = 0.32;
/// Time the covers of a pile take to fan out (the whole pile keeps animating after it landed).
pub const PILE_REVEAL: f32 = 0.9;
/// Delay between two consecutive cards of the cascade.
pub const REVEAL_STAGGER: f32 = 0.04;
/// Cards past this index appear together with it, so a long list is not slow to show.
pub const REVEAL_MAX_INDEX: usize = 14;
const REVEAL_RISE: f32 = 36.0;

/// Seconds elapsed for card `index` since its turn came (0 before it).
fn reveal_time(index: usize, elapsed: f32) -> f32 {
    if !elapsed.is_finite() {
        return f32::INFINITY;
    }
    let delay = index.min(REVEAL_MAX_INDEX) as f32 * REVEAL_STAGGER;
    (elapsed - delay).max(0.0)
}

fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

/// Ease with a small overshoot: the value goes past 1 then settles back.
fn ease_out_back(t: f32) -> f32 {
    const C: f32 = 2.2;
    1.0 + (C + 1.0) * (t - 1.0).powi(3) + C * (t - 1.0).powi(2)
}

/// Card `index` slides up into place `elapsed` seconds after the screen opened.
/// Until its turn comes, an empty slot of the same size is shown. The covers of
/// a pile then fan out one after the other.
pub fn reveal<'a>(
    card: &'a Card,
    index: usize,
    elapsed: f32,
    card_width: f32,
) -> Element<'a, Message> {
    let time = reveal_time(index, elapsed);
    let total = if card.pile.is_some() {
        PILE_REVEAL
    } else {
        CARD_REVEAL
    };
    if time >= total {
        return card_view(card, card_width, f32::INFINITY);
    }
    if time <= 0.0 {
        return Space::new()
            .width(card_width + CARD_PADDING * 2.0)
            .height(card_height(card_width))
            .into();
    }
    let t = (time / CARD_REVEAL).min(1.0);
    container(card_view(card, card_width, time))
        .padding(Padding {
            top: (1.0 - ease_out(t)) * REVEAL_RISE,
            ..Padding::ZERO
        })
        .into()
}

#[derive(Debug, Clone)]
pub struct Card {
    pub title: String,
    pub subtitle: Option<String>,
    pub cover: Option<PathBuf>,
    pub badge: Option<String>,
    /// Small call-to-action pill in the bottom-right corner (e.g. "epub v2").
    pub pill: Option<String>,
    /// Name of a device that already holds this book (tag in the bottom-left corner).
    pub on_device: Option<String>,
    /// Fraction read: of a book being read, or the share of a series read. Drawn
    /// as a bar under the cover; books also show it as a percentage.
    pub progress: Option<f32>,
    pub read: bool,
    pub on_press: Message,
    /// Quick "open in reader" action shown on hover (books only).
    pub on_open: Option<Message>,
    /// Set for piles (series, library types, devices): the covers shown behind the main one.
    pub pile: Option<Vec<PathBuf>>,
    /// Book file whose pages are shown behind the grid while the card is hovered.
    pub pages: Option<PathBuf>,
    /// Shown on the placeholder cover instead of the initials of the title (e.g. "+").
    pub icon: Option<String>,
    /// Context menu entries shown on right click: (label, action).
    pub menu: Vec<(String, Message)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Window {
    pub columns: usize,
    pub row_height: f32,
    pub first_row: usize,
    /// Exclusive.
    pub last_row: usize,
    pub top_space: f32,
    pub bottom_space: f32,
}

pub fn card_height(card_width: f32) -> f32 {
    card_width * 1.5 + TEXT_HEIGHT + CARD_PADDING * 2.0
}

/// Compute which rows are visible for a viewport of `size` scrolled at `scroll_y`.
pub fn window(width: f32, height: f32, card_width: f32, count: usize, scroll_y: f32) -> Window {
    let outer = card_width + CARD_PADDING * 2.0;
    let usable = (width - PADDING * 2.0).max(outer);
    let columns = (((usable + SPACING) / (outer + SPACING)).floor() as usize).max(1);
    let rows = count.div_ceil(columns);
    let row_height = card_height(card_width) + SPACING;
    let scroll = (scroll_y - PADDING).max(0.0);
    let first_row = ((scroll / row_height).floor() as usize)
        .saturating_sub(BUFFER_ROWS)
        .min(rows);
    let last_row = (((scroll + height) / row_height).ceil() as usize + BUFFER_ROWS).min(rows);
    Window {
        columns,
        row_height,
        first_row,
        last_row,
        top_space: first_row as f32 * row_height,
        bottom_space: (rows - last_row) as f32 * row_height,
    }
}

/// Share of the card taken by the front cover of a pile.
const PILE_FRONT: f32 = 0.86;
/// Offset between two stacked covers, as a share of the card.
const PILE_STEP: f32 = 0.07;
/// Shadow a cover of a pile casts on the one beneath: the covers beneath peek out
/// at the top and on the right, so the shadow leans that way.
const PILE_SHADOW: f32 = 0.45;
const PILE_SHADOW_OFFSET: Vector = Vector::new(3.0, -3.0);

/// Covers laid on top of each other: the main one in front, two others peeking out
/// behind. They fan out one after the other when the pile appears (`time` seconds
/// after its turn came), and spread a little further under the cursor.
fn pile<'a>(card: &'a Card, backs: &'a [PathBuf], width: f32, time: f32) -> Element<'a, Message> {
    let height = width * 1.5;
    let (fw, fh) = (width * PILE_FRONT, height * PILE_FRONT);
    let mut layers = Vec::with_capacity(3);
    // Farthest cover first so that nearer ones are drawn over it.
    for k in (1..=2usize).rev() {
        // Every cover has its own entrance: the middle one sweeps in from the right, the
        // last one rises from below, each a little later than the one before and landing
        // with a bounce.
        let local = ((time - 0.08 - 0.12 * k as f32) / 0.55).clamp(0.0, 1.0);
        let pop = 1.0 - ease_out_back(local);
        let entrance = if k == 1 {
            Vector::new(width * 0.5 * pop, 0.0)
        } else {
            Vector::new(-width * 0.1 * pop, height * 0.3 * pop)
        };
        // Farther covers tilt less and lag behind, so the pile does not move as a block.
        let (strength, stiffness) = if k == 1 { (0.7, 10.0) } else { (0.45, 6.5) };
        let sheet: Element<'a, Message> = match backs.get(k - 1) {
            Some(path) => {
                let sheet = book(
                    Some(image::Handle::from_path(path)),
                    Space::new().width(fw).height(fh),
                )
                .strength(strength)
                .stiffness(stiffness);
                // Only the middle cover has another one beneath it.
                if k == 1 {
                    sheet.rest_shadow(PILE_SHADOW, PILE_SHADOW_OFFSET).into()
                } else {
                    sheet.into()
                }
            }
            None => book(
                None,
                container(Space::new())
                    .width(fw)
                    .height(fh)
                    .style(theme::placeholder_cover),
            )
            .strength(strength)
            .stiffness(stiffness)
            .into(),
        };
        let placed = container(sheet).padding(Padding {
            left: width * PILE_STEP * k as f32,
            top: height * PILE_STEP * (2 - k) as f32,
            ..Padding::ZERO
        });
        layers.push(Layer {
            content: placed.into(),
            entrance,
            hover: Vector::new(3.0 * k as f32, -3.0 * k as f32),
        });
    }
    layers.push(Layer {
        content: container(single_cover(
            card,
            fw,
            Some((PILE_SHADOW, PILE_SHADOW_OFFSET)),
        ))
        .width(width)
        .height(height)
        .align_bottom(Length::Fill)
        .into(),
        entrance: Vector::ZERO,
        hover: Vector::ZERO,
    });
    fan(layers, Size::new(width, height)).into()
}

fn cover<'a>(card: &'a Card, width: f32, time: f32) -> Element<'a, Message> {
    match &card.pile {
        Some(backs) => pile(card, backs, width, time),
        None => single_cover(card, width, None),
    }
}

/// One cover with its badges; `rest_shadow` is cast on the covers beneath it in a pile.
fn single_cover<'a>(
    card: &'a Card,
    width: f32,
    rest_shadow: Option<(f32, Vector)>,
) -> Element<'a, Message> {
    let height = width * 1.5;
    let handle = card.cover.as_ref().map(image::Handle::from_path);
    let base: Element<'a, Message> = match &handle {
        // The cover image itself is drawn (and tilted) by `book`.
        Some(_) => Space::new().width(width).height(height).into(),
        None => container(
            text(card.icon.clone().unwrap_or_else(|| initials(&card.title))).size(width / 4.0),
        )
        .center(Length::Fill)
        .width(width)
        .height(height)
        .style(theme::placeholder_cover)
        .into(),
    };

    let mut layers = stack![base].width(width).height(height);
    let mut top = row![].padding(6).width(Length::Fill);
    if let Some(badge) = &card.badge {
        top = top.push(
            container(text(badge).size(11))
                .padding([2, 6])
                .style(theme::badge),
        );
    }
    top = top.push(Space::new().width(Length::Fill));
    if card.read {
        top = top.push(
            container(text("✓").size(11))
                .padding([1, 6])
                .style(theme::read_badge),
        );
    } else if let Some(p) = card.progress.filter(|p| *p > 0.0 && card.pile.is_none()) {
        top = top.push(
            container(text(format!("{:.0}%", p * 100.0)).size(11))
                .padding([1, 6])
                .style(theme::badge),
        );
    }
    layers = layers.push(top);
    if let Some(device) = &card.on_device {
        layers = layers.push(column![
            Space::new().height(Length::Fill),
            row![
                container(
                    row![
                        container(Space::new())
                            .width(8)
                            .height(11)
                            .style(theme::device_icon),
                        text(format!("on {device}")).size(11),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                )
                .padding([2, 8])
                .style(theme::on_device),
            ]
            .padding(6),
        ]);
    }
    if let Some(pill) = &card.pill {
        layers = layers.push(column![
            Space::new().height(Length::Fill),
            row![
                Space::new().width(Length::Fill),
                container(text(pill).size(11))
                    .padding([2, 8])
                    .style(theme::pill)
            ]
            .padding(6),
        ]);
    }
    if let Some(p) = card.progress.filter(|p| *p > 0.0) {
        let bar = row![
            container(Space::new())
                .width(Length::FillPortion((p * 100.0) as u16))
                .height(4)
                .style(theme::progress_fill),
            container(Space::new())
                .width(Length::FillPortion(((1.0 - p) * 100.0) as u16))
                .height(4)
                .style(theme::progress_track),
        ];
        layers = layers.push(column![Space::new().height(Length::Fill), bar]);
    }
    let layers: Element<'a, Message> = layers.into();

    let interactive: Element<'a, Message> = match &card.on_open {
        Some(open) => hover(
            layers,
            container(
                button(text("▶  Read").size(13))
                    .on_press(open.clone())
                    .padding([6, 14])
                    .style(theme::primary),
            )
            .center(Length::Fill),
        ),
        None => layers,
    };
    let cover = book(handle, interactive);
    match rest_shadow {
        Some((opacity, offset)) => cover.rest_shadow(opacity, offset).into(),
        None => cover.into(),
    }
}

fn initials(title: &str) -> String {
    title
        .split_whitespace()
        .filter_map(|w| w.chars().next())
        .take(2)
        .collect::<String>()
        .to_uppercase()
}

/// A card; `time` is the seconds since its reveal started (infinite = settled).
pub fn card_view<'a>(card: &'a Card, width: f32, time: f32) -> Element<'a, Message> {
    let mut info = column![container(text(&card.title).size(13)).height(34).clip(true)].spacing(2);
    if let Some(sub) = &card.subtitle {
        info = info.push(
            container(text(sub).size(11).color(theme::MUTED))
                .height(16)
                .clip(true),
        );
    }
    let card_button = button(
        column![
            cover(card, width, time),
            info.width(width).height(TEXT_HEIGHT - 8.0)
        ]
        .spacing(8),
    )
    .on_press(card.on_press.clone())
    .padding(CARD_PADDING)
    .style(theme::card);
    let card_view: Element<'a, Message> = if card.menu.is_empty() {
        card_button.into()
    } else {
        ContextMenu::new(card_button, move || context_menu(&card.menu))
            .style(theme::context_menu_backdrop)
            .into()
    };
    match &card.pages {
        Some(path) => mouse_area(card_view)
            .on_enter(Message::HoverBook(path.clone()))
            .on_exit(Message::UnhoverBook(path.clone()))
            .into(),
        None => card_view,
    }
}

/// The floating list of actions shown by a right click on a card.
fn context_menu(items: &[(String, Message)]) -> Element<'_, Message> {
    let entries = items.iter().map(|(label, message)| {
        button(text(label).size(13))
            .on_press(message.clone())
            .width(Length::Fill)
            .padding([7, 12])
            .style(theme::menu_item)
            .into()
    });
    container(column(entries).spacing(2))
        .padding(4)
        .width(200)
        .style(theme::menu)
        .into()
}

/// The scrollable, virtualized grid.
pub fn view<'a>(
    cards: &'a [Card],
    card_width: f32,
    scroll_y: f32,
    elapsed: f32,
) -> Element<'a, Message> {
    responsive(move |size| {
        let w = window(size.width, size.height, card_width, cards.len(), scroll_y);
        let mut rows = column![Space::new().height(w.top_space)].spacing(0);
        for r in w.first_row..w.last_row {
            let start = r * w.columns;
            let end = (start + w.columns).min(cards.len());
            let items = cards[start..end]
                .iter()
                .enumerate()
                .map(|(i, c)| reveal(c, start + i, elapsed, card_width));
            rows = rows.push(
                container(row(items).spacing(SPACING).align_y(Alignment::Start))
                    .height(w.row_height)
                    .padding(Padding {
                        bottom: SPACING,
                        ..Padding::ZERO
                    }),
            );
        }
        rows = rows.push(Space::new().height(w.bottom_space));
        // The block of cards is centered: horizontally (the rows stay aligned with each
        // other, the last one is not centered on its own) and vertically while it is
        // shorter than the viewport.
        let used = w.columns.min(cards.len()).max(1) as f32;
        let block_width = used * (card_width + CARD_PADDING * 2.0) + (used - 1.0) * SPACING;
        let block_height =
            (w.top_space + (w.last_row - w.first_row) as f32 * w.row_height + w.bottom_space
                - SPACING)
                .max(0.0);
        let extra_top = ((size.height - block_height - PADDING * 2.0) / 2.0).max(0.0);
        scrollable(
            container(rows.width(block_width))
                .padding(Padding {
                    top: PADDING + extra_top,
                    ..Padding::new(PADDING)
                })
                .center_x(Length::Fill),
        )
        .id(GRID_ID)
        .on_scroll(Message::Scrolled)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    })
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_fit_available_width() {
        let card = 150.0;
        let outer = card + CARD_PADDING * 2.0;
        let width = PADDING * 2.0 + 4.0 * outer + 3.0 * SPACING;
        assert_eq!(window(width, 800.0, card, 100, 0.0).columns, 4);
        assert_eq!(window(width - 1.0, 800.0, card, 100, 0.0).columns, 3);
        assert_eq!(
            window(10.0, 800.0, card, 100, 0.0).columns,
            1,
            "never zero columns"
        );
    }

    #[test]
    fn only_visible_rows_are_built() {
        let w = window(1000.0, 600.0, 150.0, 10_000, 50_000.0);
        assert!(w.last_row - w.first_row < 10);
        let total_rows = 10_000usize.div_ceil(w.columns);
        let total = w.top_space + (w.last_row - w.first_row) as f32 * w.row_height + w.bottom_space;
        assert!(
            (total - total_rows as f32 * w.row_height).abs() < 0.5,
            "spacers keep the full height"
        );
    }

    #[test]
    fn small_collections_are_fully_built() {
        let w = window(1000.0, 600.0, 150.0, 3, 0.0);
        assert_eq!((w.first_row, w.last_row), (0, 1));
        assert_eq!((w.top_space, w.bottom_space), (0.0, 0.0));
    }

    #[test]
    fn empty_grid() {
        let w = window(1000.0, 600.0, 150.0, 0, 0.0);
        assert_eq!((w.first_row, w.last_row), (0, 0));
    }
}
