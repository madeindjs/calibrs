//! A pile of covers drawn on top of each other. Each layer is laid out at its
//! resting place and only *drawn* shifted, by an entrance offset (set by the
//! caller for the reveal animation) and a hover offset (the pile fans out a
//! little under the cursor). The cursor over the pile is passed to every layer
//! as if it pointed at the same spot of its own cover, so they all tilt together.
//! Moving layers through the layout instead would
//! clamp them to the room left in the card and flatten the movement.

use iced::advanced::Renderer as _;
use iced::advanced::Widget;
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer;
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Shell, overlay};
use iced::{
    Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Vector, mouse, window,
};
use std::time::Instant;

/// How fast the hover follows the cursor (higher = snappier).
const STIFFNESS: f32 = 14.0;

pub struct Layer<'a, Message> {
    /// A container whose single child is the cover (the cursor is mapped onto it).
    pub content: Element<'a, Message>,
    /// Shift applied while the pile appears.
    pub entrance: Vector,
    /// Shift reached when the pile is hovered.
    pub hover: Vector,
}

pub struct Fan<'a, Message> {
    /// Back to front: the last layer is drawn over the others.
    layers: Vec<Layer<'a, Message>>,
    size: Size,
}

pub fn fan<Message>(layers: Vec<Layer<'_, Message>>, size: Size) -> Fan<'_, Message> {
    Fan { layers, size }
}

#[derive(Default)]
struct State {
    hovered: bool,
    /// Hover strength, 0..1.
    t: f32,
    last_frame: Option<Instant>,
}

impl<Message> Widget<Message, Theme, Renderer> for Fan<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        self.layers.iter().map(|l| Tree::new(&l.content)).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children_custom(
            &self.layers,
            |tree, layer| tree.diff(&layer.content),
            |layer| Tree::new(&layer.content),
        );
    }

    fn size(&self) -> Size<Length> {
        Size::new(
            Length::Fixed(self.size.width),
            Length::Fixed(self.size.height),
        )
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let size = limits.resolve(
            Length::Fixed(self.size.width),
            Length::Fixed(self.size.height),
            Size::ZERO,
        );
        let inner = layout::Limits::new(Size::ZERO, size);
        let children = self
            .layers
            .iter_mut()
            .zip(&mut tree.children)
            .map(|(l, t)| l.content.as_widget_mut().layout(t, renderer, &inner))
            .collect();
        layout::Node::with_children(size, children)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        for ((l, t), c) in self
            .layers
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
        {
            l.content.as_widget_mut().operate(t, c, renderer, operation);
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let pointer = cursor.position_over(bounds);
        for ((l, t), c) in self
            .layers
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
        {
            // The same spot of the pile, relative to this layer's cover.
            let cover = c.children().next().map_or(c.bounds(), |n| n.bounds());
            let mapped = match pointer {
                Some(p) => mouse::Cursor::Available(Point::new(
                    cover.x + (p.x - bounds.x) / bounds.width * cover.width,
                    cover.y + (p.y - bounds.y) / bounds.height * cover.height,
                )),
                None => mouse::Cursor::Unavailable,
            };
            l.content
                .as_widget_mut()
                .update(t, event, c, mapped, renderer, clipboard, shell, viewport);
        }

        let state = tree.state.downcast_mut::<State>();
        let over = cursor.is_over(layout.bounds());
        if over != state.hovered {
            state.hovered = over;
            state.last_frame = None;
            shell.request_redraw();
        }
        if let Event::Window(window::Event::RedrawRequested(now)) = event {
            let target = if state.hovered { 1.0 } else { 0.0 };
            if (state.t - target).abs() < 0.002 {
                state.t = target;
                state.last_frame = None;
                return;
            }
            let dt = state
                .last_frame
                .map_or(1.0 / 60.0, |p| now.duration_since(p).as_secs_f32())
                .min(0.05);
            state.t += (target - state.t) * (1.0 - (-STIFFNESS * dt).exp());
            state.last_frame = Some(*now);
            shell.request_redraw();
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.layers
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
            .map(|((l, t), c)| {
                l.content
                    .as_widget()
                    .mouse_interaction(t, c, cursor, viewport, renderer)
            })
            .max()
            .unwrap_or_default()
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let t = tree.state.downcast_ref::<State>().t;
        // Smoothstep: soft start and soft landing.
        let eased = t * t * (3.0 - 2.0 * t);
        for ((l, tr), c) in self
            .layers
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
        {
            let offset = l.entrance + l.hover * eased;
            renderer.with_translation(offset, |renderer| {
                l.content.as_widget().draw(
                    tr,
                    renderer,
                    theme,
                    style,
                    c,
                    cursor,
                    &(*viewport - offset),
                );
            });
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let children: Vec<_> = self
            .layers
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
            .filter_map(|((l, t), c)| {
                l.content
                    .as_widget_mut()
                    .overlay(t, c, renderer, viewport, translation)
            })
            .collect();
        (!children.is_empty()).then(|| overlay::Group::with_children(children).overlay())
    }
}

impl<'a, Message: 'a> From<Fan<'a, Message>> for Element<'a, Message> {
    fn from(fan: Fan<'a, Message>) -> Self {
        Element::new(fan)
    }
}
