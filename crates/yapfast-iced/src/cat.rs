//! A short animation on the account card, triggered by five Home presses.
//! Only the little cutout is embedded. The spinning face belongs to this account.
use crate::{
    account::{Account, Event},
    app::{App, Message},
    paint, pictures,
    widgets::{Renderer, draw_picture},
};
use iced::{
    Length, Point, Rectangle, Size, Theme,
    advanced::{
        Clipboard, Layout, Shell, Widget, image::Handle, layout, mouse, renderer, widget::Tree,
    },
};
use std::time::{Duration, Instant};

const WINDOW: Duration = Duration::from_secs(2);
const FRAMES: usize = 14;
const FPS: f32 = 30.0;
const LOOPS: usize = 15;
const LENGTH: Duration = Duration::from_secs(7);
const SIDE: u32 = 80;

#[derive(Default)]
pub struct Cat {
    presses: std::collections::VecDeque<Instant>,
    pub show: Option<Show>,
}

impl Cat {
    fn pressed(&mut self, now: Instant) -> bool {
        self.presses.retain(|t| now.duration_since(*t) <= WINDOW);
        self.presses.push_back(now);
        if self.presses.len() < 5 {
            return false;
        }
        self.presses.clear();
        true
    }

    pub fn finish(&mut self, start: Instant) {
        if self.show.as_ref().is_some_and(|s| s.start == start) {
            self.show = None;
        }
    }
}

pub fn home(app: &mut App) -> iced::Task<Message> {
    let start = Instant::now();
    if !app.cat.pressed(start) {
        return iced::Task::none();
    }
    let account = &app.account;
    let avatar = account
        .avatar
        .as_deref()
        .and_then(|url| app.ctx().picture(url, SIDE, SIDE, true))
        .filter(|h| matches!(h, Handle::Rgba { .. }))
        .unwrap_or_else(|| initial(&account.name));
    let Some(frames) = frames() else {
        return iced::Task::none();
    };
    app.cat.show = Some(Show {
        start,
        avatar,
        globe: Default::default(),
        frames,
        name: account.name.clone(),
        url: account.avatar.clone(),
    });
    iced::Task::perform(
        async move {
            tokio::time::sleep(LENGTH).await;
            start
        },
        |start| Message::Account(Event::CatDone(start)),
    )
}

pub struct Show {
    pub(crate) start: Instant,
    avatar: Handle,
    globe: std::cell::RefCell<Option<(u32, Handle)>>,
    frames: Vec<Handle>,
    name: String,
    url: Option<String>,
}

impl Show {
    pub fn matches(&self, account: &Account) -> bool {
        self.url == account.avatar && self.name == account.name && self.start.elapsed() < LENGTH
    }
}

fn frames() -> Option<Vec<Handle>> {
    let strip = image::load_from_memory(include_bytes!("../../../assets/images/cat-lick.png"))
        .ok()?
        .into_rgba8();
    let w = strip.width();
    if strip.height() != w * FRAMES as u32 {
        return None;
    }
    let mut pixels = strip.into_raw();
    paint::to_native(&mut pixels);
    let bytes = bytes::Bytes::from(pixels);
    let stride = (w * w * 4) as usize;
    Some(
        (0..FRAMES)
            .map(|i| Handle::from_rgba(w, w, bytes.slice(i * stride..(i + 1) * stride)))
            .collect(),
    )
}

// Inverse-map each visible point on the sphere into the account picture.
// Light stays in screen space while the surface turns under the tongue.
fn globe(avatar: &Handle, angle: f32, fade: f32) -> Handle {
    let Handle::Rgba {
        width,
        height,
        pixels,
        ..
    } = avatar
    else {
        return avatar.clone();
    };
    let (w, h) = (*width as usize, *height as usize);
    let mut data = vec![0; (SIDE * SIDE * 4) as usize];
    let radius = SIDE as f32 / 2.0;
    let gpu = crate::renderer::gpu();
    let (sin, cos) = (-angle).sin_cos();
    let (ax, az) = (0.18_f32, 0.42_f32);
    let ay = (1.0 - ax * ax - az * az).sqrt();
    for (i, dst) in data.chunks_exact_mut(4).enumerate() {
        let x = (i as u32 % SIDE) as f32 + 0.5 - radius;
        let y = (i as u32 / SIDE) as f32 + 0.5 - radius;
        let coverage = (radius + 0.5 - x.hypot(y)).clamp(0.0, 1.0);
        if coverage == 0.0 {
            continue;
        }
        let (x, y) = (x / radius, y / radius);
        let z = (1.0 - x * x - y * y).max(0.0).sqrt();
        let k = (ax * x + ay * y + az * z) * (1.0 - cos);
        let u = cos * x + sin * (ay * z - az * y) + ax * k;
        let v = cos * y + sin * (az * x - ax * z) + ay * k;
        let depth = cos * z + sin * (ax * y - ay * x) + az * k;
        // Repeat the face once per hemisphere, with the same handedness.
        let lon = u.atan2(depth) / std::f32::consts::PI;
        let lat = v.clamp(-1.0, 1.0).asin() / std::f32::consts::PI;
        let tx = (0.5 + x * 0.5 * (1.0 - fade) + lon * fade).rem_euclid(1.0) * w as f32;
        let ty = (0.5 + y * 0.5 * (1.0 - fade) + lat * fade) * h as f32;
        let px = (tx + w as f32 - 0.5).rem_euclid(w as f32);
        let py = (ty - 0.5).clamp(0.0, (h - 1) as f32);
        let x0 = px as usize % w;
        let x1 = (x0 + 1) % w;
        let y0 = py as usize;
        let y1 = (y0 + 1).min(h - 1);
        let light = (0.80 * z - 0.39 * x - 0.45 * y).max(0.0);
        let shade = 1.0 + fade * (0.39 * z + 0.37 * light - 0.66);
        let shine = fade * (46.0 * light.powi(22) + 32.0 * (1.0 - z).powi(3));
        let sample = |c: usize| {
            let row = |j: usize| {
                let read = |col: usize| pixels[(j * w + col) * 4 + c] as f32;
                read(x0) * (1.0 - px.fract()) + read(x1) * px.fract()
            };
            row(y0) * (1.0 - py.fract()) + row(y1) * py.fract()
        };
        let alpha = sample(3);
        dst[3] = (coverage * alpha).round() as u8;
        for (c, channel) in dst[..3].iter_mut().enumerate() {
            let value = sample(c) * shade;
            *channel = if gpu {
                value + shine
            } else {
                coverage * (value + shine * alpha / 255.0).min(alpha)
            }
            .round() as u8;
        }
    }
    Handle::from_rgba(SIDE, SIDE, data)
}

fn initial(name: &str) -> Handle {
    let mut canvas = paint::Canvas::new(SIDE, SIDE);
    canvas.rounded(
        0.0,
        0.0,
        SIDE as f32,
        SIDE as f32,
        0.0,
        paint::Ink(pictures::tint(name), 1.0),
    );
    let style = yapfast_core::chat::NameStyle::new(0, 1, &[]);
    if let Some(mut look) = crate::looks::name_look(Some(&style), name, true, true) {
        look.main = 0xffffff;
        let mut system = iced::advanced::graphics::text::font_system()
            .write()
            .expect("font system");
        let glyph =
            paint::styled_name(system.raw(), &pictures::initials(name), &look, 32.0, 500).canvas;
        for (i, p) in glyph.pixels.chunks_exact(4).enumerate() {
            if p[3] == 0 {
                continue;
            }
            let x = (i as u32 % glyph.width) as i32 + (SIDE as i32 - glyph.width as i32) / 2;
            let y = (i as u32 / glyph.width) as i32 + (SIDE as i32 - glyph.height as i32) / 2;
            if (x as u32) < SIDE && (y as u32) < SIDE {
                canvas.over(
                    x as u32,
                    y as u32,
                    paint::Ink(0xffffff, 1.0),
                    p[3] as f32 / 255.0,
                );
            }
        }
    }
    crate::canvas::handle(canvas)
}

// Four complete turns. Each tongue stroke pushes the right edge upward.
fn pose(elapsed: Duration) -> (usize, f32, f32) {
    let time = elapsed.as_secs_f32().min(LENGTH.as_secs_f32());
    let frame = time * FPS;
    let phase = frame % FRAMES as f32;
    let t = ((phase - 3.0) / 8.0).clamp(0.0, 1.0);
    let stroke = t * t * (3.0 - 2.0 * t);
    let turns = ((frame / FRAMES as f32).floor() + stroke) * 4.0 / LOOPS as f32;
    let fade = (time.min(LENGTH.as_secs_f32() - time) / 0.15).clamp(0.0, 1.0);
    (phase as usize, -turns * std::f32::consts::TAU, fade)
}

pub struct Spin<'a>(pub &'a Show, pub f32);

impl Widget<Message, Theme, Renderer> for Spin<'_> {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(self.1), Length::Fixed(self.1))
    }
    fn layout(&mut self, _: &mut Tree, _: &Renderer, _: &layout::Limits) -> layout::Node {
        layout::Node::new(Size::new(self.1, self.1))
    }
    fn update(
        &mut self,
        _: &mut Tree,
        event: &iced::Event,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        if let iced::Event::Window(iced::window::Event::RedrawRequested(now)) = event
            && layout.bounds().intersects(viewport)
            && *now < self.0.start + LENGTH
        {
            shell.request_redraw_at(*now + Duration::from_secs_f32(1.0 / FPS));
        }
    }
    fn draw(
        &self,
        _: &Tree,
        renderer: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let tick = (self.0.start.elapsed().as_secs_f32() * FPS).floor() as u32;
        let (index, angle, fade) = pose(Duration::from_secs_f32(tick as f32 / FPS));
        let mut cached = self.0.globe.borrow_mut();
        if cached.as_ref().is_none_or(|(last, _)| *last != tick) {
            *cached = Some((tick, globe(&self.0.avatar, angle, fade)));
        }
        if let Some((_, picture)) = cached.as_ref() {
            draw_picture(renderer, picture, bounds, [0.0; 4], 1.0);
        }
        let side = self.1 * 1.15;
        let at = Point::new(
            bounds.x + self.1 * 0.73 + (1.0 - fade) * 6.0,
            bounds.y - self.1 * 0.335,
        );
        draw_picture(
            renderer,
            &self.0.frames[index],
            Rectangle::new(at, Size::new(side, side)),
            [0.0; 4],
            fade,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn five_recent_presses_trigger_once() {
        let mut cat = Cat::default();
        let start = Instant::now();
        assert!(!cat.pressed(start));
        let next = start + WINDOW + Duration::from_millis(1);
        for _ in 0..4 {
            assert!(!cat.pressed(next));
        }
        assert!(cat.pressed(next));
        assert!(!cat.pressed(next));
    }
    #[test]
    fn globe_moves_the_center_and_keeps_a_round_silhouette() {
        let mut pixels = vec![255; (SIDE * SIDE * 4) as usize];
        for (i, p) in pixels.chunks_exact_mut(4).enumerate() {
            p[0] = if i as u32 % SIDE < SIDE / 4 { 240 } else { 0 };
        }
        let avatar = Handle::from_rgba(SIDE, SIDE, pixels);
        let center = |angle| {
            let Handle::Rgba { pixels, .. } = globe(&avatar, angle, 1.0) else {
                unreachable!()
            };
            assert_eq!(pixels[3], 0);
            let at = ((SIDE / 2 * SIDE + SIDE / 2) * 4) as usize;
            assert_eq!(pixels[at + 3], 255);
            pixels[at]
        };
        assert!(center(1.1) > center(0.0) + 100);
        assert_eq!(center(0.0), center(std::f32::consts::TAU));
    }

    #[test]
    fn cutout_and_spin_end_together() {
        assert_eq!(frames().unwrap().len(), FRAMES);
        for ms in 0..=7000 {
            let (index, _, _) = pose(Duration::from_millis(ms));
            assert!(index < FRAMES);
        }
        let (_, angle, fade) = pose(LENGTH);
        assert!(angle.sin().abs() < 0.00001);
        assert_eq!(fade, 0.0);
    }
}
