//! Gives a cover a small 3D feel: on hover the book tilts towards the
//! cursor, as if the pointer were pushing on it. Iced has no 3D transforms,
//! so the cover is cut into a grid of tiles, each placed at its projected
//! position (perspective applied on the CPU) and drawn from the same image.

use iced::advanced::Renderer as _;
use iced::advanced::image::{self, Image, Renderer as _};
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Quad};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, overlay};
use iced::gradient::Linear;
use iced::{
    Background, Border, Color, Element, Event, Length, Rectangle, Renderer, Shadow, Size, Theme,
    Vector, mouse, window,
};
use std::time::Instant;

/// Maximum tilt, in radians (about 11°).
const MAX_TILT: f32 = 0.19;
/// Camera distance in cover half-heights: smaller = stronger perspective.
const CAMERA: f32 = 7.0;
/// Fraction of the layout box used by the cover when tilted (leaves room
/// for the perspective bulge).
const FIT: f32 = 0.94;
/// Tiles per side.
const TILES: usize = 14;
const LIFT: f32 = 3.0;
const RADIUS: f32 = 6.0;
/// How fast the tilt follows the cursor (higher = snappier).
const STIFFNESS: f32 = 16.0;

pub struct BookFx<'a, Message> {
    /// Cover image drawn (and tilted) by the widget itself.
    cover: Option<image::Handle>,
    /// Everything else (badges, progress...), drawn flat on top.
    content: Element<'a, Message>,
    /// Share of the full tilt and lift.
    strength: f32,
    /// How fast the tilt follows the cursor (higher = snappier).
    stiffness: f32,
    /// Shadow cast at rest on what lies beneath (piles), as (opacity, offset).
    rest_shadow: Option<(f32, Vector)>,
}

impl<Message> BookFx<'_, Message> {
    /// Tilt and lift less (below 1) or more than a single book.
    pub fn strength(mut self, strength: f32) -> Self {
        self.strength = strength;
        self
    }

    /// Cast a shadow even when not hovered, onto the covers beneath in a pile.
    pub fn rest_shadow(mut self, opacity: f32, offset: Vector) -> Self {
        self.rest_shadow = Some((opacity, offset));
        self
    }

    /// Lower values make the cover lag behind the cursor.
    pub fn stiffness(mut self, stiffness: f32) -> Self {
        self.stiffness = stiffness;
        self
    }
}

pub fn book<'a, Message>(
    cover: Option<image::Handle>,
    content: impl Into<Element<'a, Message>>,
) -> BookFx<'a, Message> {
    BookFx {
        cover,
        content: content.into(),
        strength: 1.0,
        stiffness: STIFFNESS,
        rest_shadow: None,
    }
}

#[derive(Default)]
struct State {
    /// Cursor position inside the cover, each axis in -1..1 (target).
    target: (f32, f32),
    hovered: bool,
    /// Animated values.
    nx: f32,
    ny: f32,
    /// Hover strength, 0..1.
    t: f32,
    last_frame: Option<Instant>,
}

impl State {
    fn settled(&self) -> bool {
        let (tx, ty) = self.target;
        let tt = if self.hovered { 1.0 } else { 0.0 };
        (self.nx - tx).abs() < 0.002 && (self.ny - ty).abs() < 0.002 && (self.t - tt).abs() < 0.002
    }
}

impl<Message> Widget<Message, Theme, Renderer> for BookFx<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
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
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );

        let state = tree.state.downcast_mut::<State>();
        let b = layout.bounds();
        let over = cursor.is_over(b);
        if over != state.hovered {
            state.hovered = over;
            if over {
                // Start from the entry point so the book doesn't swing wildly.
                state.last_frame = None;
            }
            shell.request_redraw();
        }
        if let Some(p) = cursor.position_in(b) {
            let target = (
                (p.x / b.width * 2.0 - 1.0).clamp(-1.0, 1.0),
                (p.y / b.height * 2.0 - 1.0).clamp(-1.0, 1.0),
            );
            if target != state.target {
                state.target = target;
                shell.request_redraw();
            }
        } else {
            // Ease back to flat while keeping the last orientation.
            state.target = (0.0, 0.0);
        }

        if let Event::Window(window::Event::RedrawRequested(now)) = event {
            if state.settled() {
                state.last_frame = None;
                return;
            }
            let dt = state
                .last_frame
                .map_or(1.0 / 60.0, |p| now.duration_since(p).as_secs_f32())
                .min(0.05);
            let k = 1.0 - (-self.stiffness * dt).exp();
            let tt = if state.hovered { 1.0 } else { 0.0 };
            state.nx += (state.target.0 - state.nx) * k;
            state.ny += (state.target.1 - state.ny) * k;
            state.t += (tt - state.t) * k.min(1.0) * 0.8;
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
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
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
        let s = tree.state.downcast_ref::<State>();
        let b = layout.bounds();
        let t = s.t.clamp(0.0, 1.0);
        let lift = Vector::new(0.0, -LIFT * t * self.strength);
        let tilt = t * self.strength;
        let pose = Pose::new(b, s.nx * tilt, s.ny * tilt, t, lift);

        match &self.cover {
            Some(handle) => draw_cover(renderer, handle, &pose, self.rest_shadow),
            None => draw_flat_shadow(renderer, b, t, lift),
        }

        renderer.with_translation(lift, |renderer| {
            self.content.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                layout,
                cursor,
                viewport,
            );
            if self.cover.is_none() {
                draw_crease(renderer, b);
            }
        });
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, Message: 'a> From<BookFx<'a, Message>> for Element<'a, Message> {
    fn from(book: BookFx<'a, Message>) -> Self {
        Element::new(book)
    }
}

/// A cover's orientation: maps normalized cover coordinates (-1..1) to the
/// screen using a rotation around both axes and a perspective divide.
struct Pose {
    center: iced::Point,
    half: Size,
    sin_y: f32,
    cos_y: f32,
    sin_x: f32,
    cos_x: f32,
    /// Hover strength.
    t: f32,
    /// Cursor direction (-1..1 per axis).
    nx: f32,
    ny: f32,
}

impl Pose {
    fn new(b: Rectangle, nx: f32, ny: f32, t: f32, lift: Vector) -> Self {
        // Cursor on the right pushes the right side away; on top, the top.
        let ay = nx * MAX_TILT;
        let ax = -ny * MAX_TILT;
        let fit = 1.0 - (1.0 - FIT) * t;
        Self {
            center: iced::Point::new(b.x + b.width / 2.0 + lift.x, b.y + b.height / 2.0 + lift.y),
            half: Size::new(b.width / 2.0 * fit, b.height / 2.0 * fit),
            sin_y: ay.sin(),
            cos_y: ay.cos(),
            sin_x: ax.sin(),
            cos_x: ax.cos(),
            t,
            nx,
            ny,
        }
    }

    /// Screen position of the cover point at `(u, v)` in 0..1.
    fn project(&self, u: f32, v: f32) -> iced::Point {
        let x = (u * 2.0 - 1.0) * self.half.width;
        let y = (v * 2.0 - 1.0) * self.half.height;
        let x1 = x * self.cos_y;
        let z1 = -x * self.sin_y;
        let y2 = y * self.cos_x - z1 * self.sin_x;
        let z2 = y * self.sin_x + z1 * self.cos_x;
        let d = CAMERA * self.half.height;
        let s = d / (d - z2);
        iced::Point::new(self.center.x + x1 * s, self.center.y + y2 * s)
    }

    fn bounding_box(&self) -> Rectangle {
        let pts = [
            self.project(0.0, 0.0),
            self.project(1.0, 0.0),
            self.project(0.0, 1.0),
            self.project(1.0, 1.0),
        ];
        let min_x = pts.iter().map(|p| p.x).fold(f32::MAX, f32::min);
        let max_x = pts.iter().map(|p| p.x).fold(f32::MIN, f32::max);
        let min_y = pts.iter().map(|p| p.y).fold(f32::MAX, f32::min);
        let max_y = pts.iter().map(|p| p.y).fold(f32::MIN, f32::max);
        Rectangle::new(
            iced::Point::new(min_x, min_y),
            Size::new(max_x - min_x, max_y - min_y),
        )
    }
}

fn black(alpha: f32) -> Color {
    Color::from_rgba(0.0, 0.0, 0.0, alpha)
}

fn white(alpha: f32) -> Color {
    Color::from_rgba(1.0, 1.0, 1.0, alpha)
}

/// Soft shadow under a flat (cover-less) card.
fn draw_flat_shadow(renderer: &mut Renderer, b: Rectangle, t: f32, lift: Vector) {
    renderer.fill_quad(
        Quad {
            bounds: Rectangle {
                y: b.y + lift.y,
                ..b
            },
            border: Border {
                radius: RADIUS.into(),
                ..Border::default()
            },
            shadow: Shadow {
                color: black(0.25 + 0.2 * t),
                offset: Vector::new(1.0 + 2.0 * t, 2.0 + 6.0 * t),
                blur_radius: 4.0 + 12.0 * t,
            },
            snap: false,
        },
        Color::TRANSPARENT,
    );
}

/// Hinge shading along the left edge of a flat cover.
fn draw_crease(renderer: &mut Renderer, b: Rectangle) {
    renderer.fill_quad(
        Quad {
            bounds: Rectangle { width: 12.0, ..b },
            border: Border {
                radius: iced::border::Radius::default().left(RADIUS),
                ..Border::default()
            },
            ..Quad::default()
        },
        Background::Gradient(
            Linear::new(std::f32::consts::FRAC_PI_2)
                .add_stop(0.0, black(0.35))
                .add_stop(0.45, black(0.05))
                .add_stop(0.6, white(0.14))
                .add_stop(1.0, Color::TRANSPARENT)
                .into(),
        ),
    );
}

fn draw_cover(
    renderer: &mut Renderer,
    handle: &image::Handle,
    pose: &Pose,
    rest: Option<(f32, Vector)>,
) {
    let t = pose.t;
    let bbox = pose.bounding_box();

    // Shadow slides opposite to the pushed side, growing with hover. A cover with a
    // resting shadow starts from it and blends into the hover one.
    if t > 0.0 || rest.is_some() {
        let hover_offset = Vector::new(-pose.nx * 6.0, 4.0 + 6.0 - pose.ny * 5.0);
        let (opacity, offset, blur) = match rest {
            Some((alpha, at_rest)) => (
                alpha + (0.5 - alpha) * t,
                at_rest * (1.0 - t) + hover_offset * t,
                8.0 + 9.0 * t,
            ),
            None => (
                0.2 + 0.3 * t,
                Vector::new(-pose.nx * 6.0 * t, 4.0 + 6.0 * t - pose.ny * 5.0 * t),
                5.0 + 12.0 * t,
            ),
        };
        renderer.fill_quad(
            Quad {
                bounds: bbox,
                border: Border {
                    radius: RADIUS.into(),
                    ..Border::default()
                },
                shadow: Shadow {
                    color: black(opacity),
                    offset,
                    blur_radius: blur,
                },
                snap: false,
            },
            Color::TRANSPARENT,
        );
    }

    // Tiles: each is drawn from the full image, scaled so the tile's slice
    // lands on its projected rectangle, and clipped to that rectangle.
    let n = if t > 0.01 { TILES } else { 1 };
    let step = 1.0 / n as f32;
    for j in 0..n {
        for i in 0..n {
            let (u0, u1) = (i as f32 * step, (i + 1) as f32 * step);
            let (v0, v1) = (j as f32 * step, (j + 1) as f32 * step);
            let p0 = pose.project(u0, v0);
            let p1 = pose.project(u1, v1);
            // Extend edge tiles by a hair so neighbours overlap, no seams.
            let pad = |edge: bool| if edge { 0.0 } else { 0.5 };
            let dest = Rectangle {
                x: p0.x,
                y: p0.y,
                width: (p1.x - p0.x) + pad(i == n - 1),
                height: (p1.y - p0.y) + pad(j == n - 1),
            };
            let full = Rectangle {
                x: dest.x - u0 * dest.width / step,
                y: dest.y - v0 * dest.height / step,
                width: dest.width / step,
                height: dest.height / step,
            };
            let mut image = Image::new(handle.clone()).snap(false);
            // The shader rounds corners of the clip rectangle (the tile), so only
            // the tiles on the cover's outer corners may be rounded.
            let r = |on: bool| if on { RADIUS } else { 0.0 };
            image.border_radius = iced::border::Radius {
                top_left: r(i == 0 && j == 0),
                top_right: r(i == n - 1 && j == 0),
                bottom_right: r(i == n - 1 && j == n - 1),
                bottom_left: r(i == 0 && j == n - 1),
            };
            renderer.draw_image(image, full, dest);
        }
    }

    // Lighting: the side the cursor pushes down is darker, the other lighter.
    let strength = (pose.nx * pose.nx + pose.ny * pose.ny).sqrt().min(1.0) * t;
    if strength > 0.01 {
        let angle = (-pose.nx).atan2(pose.ny);
        renderer.fill_quad(
            Quad {
                bounds: bbox,
                border: Border {
                    radius: RADIUS.into(),
                    ..Border::default()
                },
                ..Quad::default()
            },
            Background::Gradient(
                Linear::new(angle)
                    .add_stop(0.0, black(0.30 * strength))
                    .add_stop(0.5, Color::TRANSPARENT)
                    .add_stop(1.0, white(0.14 * strength))
                    .into(),
            ),
        );
    }
}
