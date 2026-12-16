//! Backdrop of the book detail page: blurred pages of the book, stretched to
//! the full width and stacked one after another, slowly drifting upwards under
//! a dark veil.

use crate::theme;
use iced::advanced::Renderer as _;
use iced::advanced::image::{self, Handle, Image, Renderer as _};
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Quad};
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget};
use iced::gradient::Linear;
use iced::{
    Background, Color, Element, Event, Length, Rectangle, Renderer, Size, Theme, mouse, window,
};
use std::time::Instant;

/// Drift speed, in pixels per second.
const SPEED: f32 = 24.0;
/// Opacity of the veil drawn over the pages (the details sit in a card).
const VEIL: f32 = 0.7;
/// Seconds for the pages to fade in or out.
const FADE: f32 = 0.6;

/// A page to draw, with its size in pixels.
#[derive(Debug, Clone)]
pub struct Page {
    pub handle: Handle,
    pub size: Size,
}

pub struct Backdrop<'a> {
    pages: &'a [Page],
    visible: bool,
    scrolling: bool,
}

pub fn backdrop(pages: &[Page]) -> Backdrop<'_> {
    Backdrop {
        pages,
        visible: true,
        scrolling: true,
    }
}

impl Backdrop<'_> {
    /// Fade the pages out (they are kept so the fade can be drawn).
    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    /// Still pages only redraw while they fade.
    pub fn scrolling(mut self, scrolling: bool) -> Self {
        self.scrolling = scrolling;
        self
    }
}

#[derive(Default)]
struct State {
    /// First page of the book being shown: another book restarts the animation.
    shown: Option<image::Id>,
    start: Option<Instant>,
    last_frame: Option<Instant>,
    /// Seconds since the pages appeared.
    elapsed: f32,
    /// 0 (hidden) to 1 (shown), eased when drawn.
    opacity: f32,
}

impl<Message> Widget<Message, Theme, Renderer> for Backdrop<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        layout::Node::new(limits.max())
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        _: Layout<'_>,
        _: mouse::Cursor,
        _: &Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let shown = self.pages.first().map(|p| p.handle.id());
        if shown != state.shown {
            *state = State {
                shown,
                ..State::default()
            };
        }
        let target = if self.visible && shown.is_some() {
            1.0
        } else {
            0.0
        };
        let moving = self.scrolling && state.opacity > 0.0;
        if state.opacity == target && !moving {
            state.last_frame = None;
            return;
        }
        if let Event::Window(window::Event::RedrawRequested(now)) = event {
            let start = *state.start.get_or_insert(*now);
            if self.scrolling {
                state.elapsed = now.saturating_duration_since(start).as_secs_f32();
            }
            let dt = state
                .last_frame
                .map_or(0.0, |p| now.saturating_duration_since(p).as_secs_f32());
            state.last_frame = Some(*now);
            let step = dt / FADE;
            state.opacity = if target > state.opacity {
                (state.opacity + step).min(target)
            } else {
                (state.opacity - step).max(target)
            };
        }
        shell.request_redraw();
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<State>();
        if self.pages.is_empty() || state.opacity <= 0.0 {
            return;
        }
        let b = layout.bounds();
        let Some(clip) = b.intersection(viewport) else {
            return;
        };
        let fade = 1.0 - (1.0 - state.opacity).powi(3);

        renderer.with_layer(clip, |renderer| {
            // Pages fill the width and follow each other, looping at the end.
            let heights: Vec<f32> = self
                .pages
                .iter()
                .map(|p| b.width * p.size.height / p.size.width.max(1.0))
                .collect();
            let cycle: f32 = heights.iter().sum();
            let mut y = b.y - (state.elapsed * SPEED) % cycle;
            let mut i = 0;
            while y < b.y + b.height {
                let h = heights[i % heights.len()];
                if y + h > b.y {
                    let mut image =
                        Image::new(self.pages[i % self.pages.len()].handle.clone()).snap(false);
                    image.opacity = fade;
                    let dest = Rectangle::new(iced::Point::new(b.x, y), Size::new(b.width, h));
                    renderer.draw_image(image, dest, dest);
                }
                y += h;
                i += 1;
            }
        });

        // Within a layer, quads are drawn before images: the veil needs its own
        // layer to cover the pages.
        renderer.with_layer(clip, |renderer| {
            renderer.fill_quad(
                Quad {
                    bounds: b,
                    ..Quad::default()
                },
                Color {
                    a: VEIL * fade,
                    ..theme::BG
                },
            );
            // Blend into the toolbar at the top and the window edge at the bottom.
            // The edges are fully opaque from the start (invisible over the
            // window background) so the pages fade in already masked, instead
            // of the edge fades appearing along with them.
            let h = EDGE.min(b.height / 2.0);
            renderer.fill_quad(
                Quad {
                    bounds: Rectangle { height: h, ..b },
                    ..Quad::default()
                },
                edge_fade(std::f32::consts::PI),
            );
            renderer.fill_quad(
                Quad {
                    bounds: Rectangle {
                        y: b.y + b.height - h,
                        height: h,
                        ..b
                    },
                    ..Quad::default()
                },
                edge_fade(0.0),
            );
        });
    }
}

/// Height of the fades at the top and bottom edges.
const EDGE: f32 = 160.0;

/// A fade from the background color (at the edge the angle points away from)
/// to transparent, eased so it has no visible start or end.
fn edge_fade(angle: f32) -> Background {
    // Linear allows at most 8 stops.
    let mut gradient = Linear::new(angle);
    for i in 0..8 {
        let t = i as f32 / 7.0;
        let ease = t * t * (3.0 - 2.0 * t);
        gradient = gradient.add_stop(
            t,
            Color {
                a: 1.0 - ease,
                ..theme::BG
            },
        );
    }
    Background::Gradient(gradient.into())
}

impl<'a, Message: 'a> From<Backdrop<'a>> for Element<'a, Message> {
    fn from(b: Backdrop<'a>) -> Self {
        Element::new(b)
    }
}
