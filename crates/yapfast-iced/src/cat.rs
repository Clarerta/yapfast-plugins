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
        Clipboard, Layout, Shell, Widget,
        image::{self as raster, Handle},
        layout, mouse, renderer,
        widget::Tree,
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
        .and_then(circle)
        .unwrap_or_else(|| initial(&account.name));
    let Some(frames) = frames() else {
        return iced::Task::none();
    };
    app.cat.show = Some(Show {
        start,
        avatar,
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

// Rotated images don't get the renderer's normal rounded clip. Mask once,
// using premultiplied channels on the software renderer.
fn circle(handle: Handle) -> Option<Handle> {
    let Handle::Rgba {
        width,
        height,
        pixels,
        ..
    } = handle
    else {
        return None;
    };
    let mut data = pixels.to_vec();
    let r = width as f32 * 0.5;
    let gpu = crate::renderer::gpu();
    for (i, p) in data.chunks_exact_mut(4).enumerate() {
        let x = (i as u32 % width) as f32 + 0.5 - r;
        let y = (i as u32 / width) as f32 + 0.5 - r;
        let coverage = (r + 0.5 - x.hypot(y)).clamp(0.0, 1.0);
        for c in &mut p[if gpu { 3 } else { 0 }..] {
            *c = (*c as f32 * coverage).round() as u8;
        }
    }
    Some(Handle::from_rgba(width, height, data))
}

fn initial(name: &str) -> Handle {
    let mut canvas = paint::Canvas::new(SIDE, SIDE);
    canvas.circle(0.0, 0.0, SIDE as f32, paint::Ink(pictures::tint(name), 1.0));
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
        viewport: &Rectangle,
    ) {
        use iced::advanced::image::Renderer as _;
        let bounds = layout.bounds();
        let (index, angle, fade) = pose(self.0.start.elapsed());
        renderer.draw_image(
            raster::Image {
                handle: self.0.avatar.clone(),
                filter_method: raster::FilterMethod::Linear,
                rotation: iced::Radians(angle),
                border_radius: Default::default(),
                opacity: 1.0,
                snap: false,
            },
            bounds,
            *viewport,
        );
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
