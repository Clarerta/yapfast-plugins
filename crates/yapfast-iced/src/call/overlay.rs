//! Who's speaking, over the game: a window of its own, transparent, kept on
//! top and letting the mouse through, with the picture and name of each
//! person speaking in the call, as the voice widget of Discord's in-game
//! overlay shows them.
//!
//! It is Yapfast's own window and touches nothing of the game, so it shows
//! over a game in a window or in borderless full screen, and not over true
//! full screen. It is made while a call is on, if Settings' Voice & video
//! has it on, and closed when the call ends; between speakers it is hidden,
//! so a quiet call holds no window on screen.
//!
//! Edit mode: the window takes the mouse again, shows a frame, and is
//! dragged by it wherever it should sit; leaving the mode saves the place.
//! While the window lives, its place in the stack of topmost windows is
//! asserted again every couple of seconds, so a game that makes itself
//! topmost does not bury it.

use iced::theme::Base as _;
use iced::{
    Alignment, Border, Color, Element, Length, Padding, Point, Size, Task,
    widget::{Space, button, column, container, mouse_area, row, stack, text},
    window,
};
use yapfast_core::voice;

use crate::{
    app::{App, Message},
    fonts::BOLD,
};

/// The window's size: room for ten speakers or so, drawn from the corner.
const WIDTH: f32 = 320.0;
const HEIGHT: f32 = 440.0;
/// How far the window is from the screen's edges.
const MARGIN: f32 = 12.0;
/// A speaker's picture.
const AVATAR: f32 = 36.0;
/// What names the overlay's theme, which is clear, so the window is.
const THEME: &str = "Yapfast overlay";
/// How long someone who stopped speaking keeps their place in the list, so
/// a breath between words doesn't send them to the bottom.
const HOLD: std::time::Duration = std::time::Duration::from_millis(1500);
/// The LIVE tag's width, with the gap before it.
const LIVE_WIDTH: f32 = 44.0;
/// How often the window's side is looked at while it is being moved.
const MOVING_EVERY: std::time::Duration = std::time::Duration::from_millis(500);
/// How often the window is put on top of the topmost ones again.
const RAISE_EVERY: std::time::Duration = std::time::Duration::from_secs(2);

/// The corner of the screen the overlay sits in; where the speakers are
/// drawn from inside the window, and where the window goes until it has been
/// moved by hand.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Corner {
    #[default]
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Corner {
    /// In the order Settings lists them.
    pub const ALL: [Self; 4] = [
        Self::TopLeft,
        Self::TopRight,
        Self::BottomLeft,
        Self::BottomRight,
    ];

    /// Its place in [`Self::ALL`].
    pub fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|corner| *corner == self)
            .unwrap_or(0)
    }

    /// The corner of the half of the screen `right` and `bottom` say.
    fn of(right: bool, bottom: bool) -> Self {
        match (right, bottom) {
            (false, false) => Self::TopLeft,
            (true, false) => Self::TopRight,
            (false, true) => Self::BottomLeft,
            (true, true) => Self::BottomRight,
        }
    }

    fn right(self) -> bool {
        matches!(self, Self::TopRight | Self::BottomRight)
    }

    fn bottom(self) -> bool {
        matches!(self, Self::BottomLeft | Self::BottomRight)
    }

    fn place(self) -> fn(Size, Size) -> Point {
        match self {
            Self::TopLeft => top_left,
            Self::TopRight => top_right,
            Self::BottomLeft => bottom_left,
            Self::BottomRight => bottom_right,
        }
    }
}

/// Which side of the name the picture is on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AvatarSide {
    /// Towards the screen's edge the overlay sits at.
    #[default]
    Edge,
    Left,
    Right,
}

impl AvatarSide {
    /// In the order Settings lists them.
    pub const ALL: [Self; 3] = [Self::Edge, Self::Left, Self::Right];

    /// Its place in [`Self::ALL`].
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|side| *side == self).unwrap_or(0)
    }

    /// Whether the picture is right of the name, in `corner`.
    fn right(self, corner: Corner) -> bool {
        match self {
            Self::Edge => corner.right(),
            Self::Left => false,
            Self::Right => true,
        }
    }
}

// Where the window goes, from its size and the monitor's.
fn top_left(_: Size, _: Size) -> Point {
    Point::new(MARGIN, MARGIN)
}

fn top_right(window: Size, monitor: Size) -> Point {
    Point::new(monitor.width - window.width - MARGIN, MARGIN)
}

fn bottom_left(window: Size, monitor: Size) -> Point {
    Point::new(MARGIN, monitor.height - window.height - MARGIN)
}

fn bottom_right(window: Size, monitor: Size) -> Point {
    Point::new(
        monitor.width - window.width - MARGIN,
        monitor.height - window.height - MARGIN,
    )
}

/// The overlay's window, the corner it draws from, and whether it is being
/// moved.
#[derive(Clone, Copy, Debug)]
pub struct State {
    pub id: window::Id,
    pub corner: Corner,
    pub editing: bool,
    /// Whether the window shows now: it's hidden between speakers, so a
    /// quiet call holds no window on screen.
    pub visible: bool,
    /// Edit mode was left and the window's place is still being read, so it
    /// must not be closed yet.
    pub saving: bool,
}

/// What the overlay is told, through the shell.
#[derive(Clone, Debug)]
pub enum Event {
    /// Edit mode on or off.
    Edit(bool),
    /// The frame was pressed: the window follows the pointer.
    Drag,
    /// Where the window ended up as edit mode was left.
    Moved(Option<Point>),
    /// Back to the corner, forgetting the place moved to.
    Reset,
    /// Put window `id` on top of the topmost ones again.
    Raise(window::Id),
    /// Which half of its monitor the window sits in, the right one and the
    /// lower one: the list is drawn from that corner.
    Side(Option<(bool, bool)>),
}

fn message(event: Event) -> Message {
    Message::Shell(crate::shell::Event::Overlay(event))
}

/// Makes the overlay's window while a call is on, and closes it once the call
/// ends: outside a call it holds no window at all. While the call is on, the
/// window is hidden whenever nobody speaks, so a quiet call holds nothing on
/// screen either. Runs after every message, as the call comes and goes.
pub fn follow(app: &mut App) -> Task<Message> {
    let active = app.layout.voice.voice_overlay && app.client.state().voice.active();
    let Some(state) = app.call.overlay else {
        return if active {
            open(app, true)
        } else {
            Task::none()
        };
    };
    if !state.editing && !state.saving && !active {
        app.call.overlay = None;
        app.call.overlay_order.borrow_mut().clear();
        let close = window::close(state.id);
        // In the tray this was the last window: give its memory back.
        if app.shell.window.is_none() {
            return Task::batch([
                close,
                crate::after(RAISE_EVERY, Message::Shell(crate::shell::Event::Release)),
            ]);
        }
        return close;
    }
    #[cfg(windows)]
    {
        let show = state.editing || speakers(app);
        if show != state.visible {
            app.call.overlay = Some(State {
                visible: show,
                ..state
            });
            let id = state.id;
            return window::run(id, move |window| {
                crate::desktop::desktop().show_without_focus(window, show);
            })
            .discard();
        }
    }
    Task::none()
}

/// Whether anyone in the call speaks now, which the overlay shows.
fn speakers(app: &App) -> bool {
    app.client
        .state()
        .voice
        .participants
        .iter()
        .any(super::speaking)
}

/// Makes the window; `passthrough` lets the mouse through it, which edit mode
/// does not want.
fn open(app: &mut App, passthrough: bool) -> Task<Message> {
    let corner = app.layout.voice.voice_overlay_corner;
    let position = match app.layout.voice.voice_overlay_pos {
        Some((x, y)) => window::Position::Specific(Point::new(x, y)),
        None => window::Position::SpecificWith(corner.place()),
    };
    let mut settings = window::Settings {
        size: Size::new(WIDTH, HEIGHT),
        position,
        resizable: false,
        decorations: false,
        transparent: true,
        level: window::Level::AlwaysOnTop,
        exit_on_close_request: false,
        ..window::Settings::default()
    };
    #[cfg(windows)]
    {
        // No button of its own in the taskbar.
        settings.platform_specific.skip_taskbar = true;
    }
    let _ = &mut settings;
    // A window made while nobody speaks starts hidden, so a call that begins
    // quietly doesn't hold one on screen.
    let show = !passthrough || cfg!(not(windows)) || speakers(app);
    let (id, opened) = window::open(settings);
    app.call.overlay = Some(State {
        id,
        corner,
        editing: !passthrough,
        visible: show,
        saving: false,
    });
    // Where it sits on its monitor decides which edge the list hugs.
    let opened = opened.then(move |id| {
        let mut tasks = vec![sense_side(id)];
        if passthrough {
            // The mouse goes through it to the game.
            tasks.push(window::enable_mouse_passthrough(id));
        }
        if !show {
            tasks.push(
                window::run(id, |window| {
                    crate::desktop::desktop().show_without_focus(window, false);
                })
                .discard(),
            );
        }
        Task::batch(tasks)
    });
    Task::batch([opened, crate::after(RAISE_EVERY, message(Event::Raise(id)))])
}

/// Whether window `id` is the overlay.
pub fn is(app: &App, id: window::Id) -> bool {
    app.call.overlay.is_some_and(|state| state.id == id)
}

/// The overlay's window gone, closed by the desktop.
pub fn closed(app: &mut App, id: window::Id) {
    if is(app, id) {
        app.call.overlay = None;
    }
}

pub fn update(app: &mut App, event: Event) -> Task<Message> {
    match event {
        Event::Edit(true) => {
            if let Some(state) = app.call.overlay.as_mut() {
                if state.editing {
                    return Task::none();
                }
                state.editing = true;
                return window::disable_mouse_passthrough(state.id);
            }
            // Not made as Yapfast started: made now, for the moving, with
            // the mouse on it.
            open(app, false)
        }
        Event::Edit(false) => {
            let Some(state) = app.call.overlay.as_mut() else {
                return Task::none();
            };
            if !state.editing {
                return Task::none();
            }
            state.editing = false;
            state.saving = true;
            let id = state.id;
            Task::batch([
                window::position(id).map(|at| message(Event::Moved(at))),
                window::enable_mouse_passthrough(id),
                sense_side(id),
            ])
        }
        Event::Drag => match app.call.overlay {
            Some(state) if state.editing => window::drag(state.id),
            _ => Task::none(),
        },
        Event::Moved(Some(at)) => {
            if let Some(state) = app.call.overlay.as_mut() {
                state.saving = false;
            }
            app.layout.voice.voice_overlay_pos = Some((at.x, at.y));
            store_position(app);
            Task::none()
        }
        Event::Moved(None) => {
            if let Some(state) = app.call.overlay.as_mut() {
                state.saving = false;
            }
            Task::none()
        }
        Event::Side(Some((right, bottom))) => {
            if let Some(state) = app.call.overlay.as_mut() {
                state.corner = Corner::of(right, bottom);
            }
            Task::none()
        }
        Event::Side(None) => Task::none(),
        Event::Reset => {
            app.layout.voice.voice_overlay_pos = None;
            store_position(app);
            // The corner Settings names is where it goes back to.
            let corner = app.layout.voice.voice_overlay_corner;
            let Some(state) = app.call.overlay.as_mut() else {
                return Task::none();
            };
            state.corner = corner;
            let place = corner.place();
            let id = state.id;
            window::monitor_size(id).then(move |monitor| match monitor {
                Some(monitor) => window::move_to(id, place(Size::new(WIDTH, HEIGHT), monitor)),
                None => Task::none(),
            })
        }
        Event::Raise(id) => {
            // Goes on for as long as this window does; a closed one's timer
            // must not run on beside the next one's.
            let Some(state) = app.call.overlay.filter(|state| state.id == id) else {
                return Task::none();
            };
            // While it is moved its side is looked at more often, so the
            // list turns as the window crosses the middle.
            let (next, side) = if state.editing {
                (MOVING_EVERY, sense_side(state.id))
            } else {
                (RAISE_EVERY, Task::none())
            };
            Task::batch([
                raise(app),
                side,
                crate::after(next, message(Event::Raise(id))),
            ])
        }
    }
}

fn store_position(app: &App) {
    crate::layout::store(
        app.client.root(),
        "voice_overlay_pos",
        app.layout.voice.voice_overlay_pos,
    );
}

/// Asks the desktop which half of its monitor the window is in.
fn sense_side(id: window::Id) -> Task<Message> {
    window::run(id, |window| crate::desktop::desktop().screen_side(window))
        .map(|side| message(Event::Side(side)))
}

/// The window above every other topmost one, without taking the focus: the
/// desktop does it where it can (Windows).
fn raise(app: &App) -> Task<Message> {
    let Some(state) = app.call.overlay else {
        return Task::none();
    };
    window::run(state.id, |window| {
        crate::desktop::desktop().keep_on_top(window);
    })
    .discard()
}

pub fn title() -> String {
    "Yapfast voice overlay".to_owned()
}

/// The theme the overlay's window is drawn in: its ground is clear, which
/// [`is_theme`] tells the window's style by.
pub fn theme() -> iced::Theme {
    iced::Theme::custom(
        THEME.to_owned(),
        iced::theme::Palette {
            background: Color::TRANSPARENT,
            ..iced::theme::Palette::DARK
        },
    )
}

/// Whether `theme` is the overlay's.
pub fn is_theme(theme: &iced::Theme) -> bool {
    theme.name() == THEME
}

/// The overlay's window: those speaking in the call, from its corner, and in
/// edit mode a frame to take it by.
pub fn view(app: &App) -> Element<'_, Message> {
    let Some(state) = app.call.overlay else {
        return Space::new().into();
    };
    let corner = state.corner;
    let voice = &app.client.state().voice;
    let active = app.layout.voice.voice_overlay && voice.active();
    if !state.editing && (!active || !state.visible) {
        return Space::new().into();
    }
    let ctx = app.ctx();
    let live = app.theme.live;
    let side = if corner.right() {
        Alignment::End
    } else {
        Alignment::Start
    };
    let mut speakers = column![].spacing(6).align_x(side);
    if active {
        let right = app.layout.voice.voice_overlay_avatar.right(corner);
        for person in in_order(app, &voice.participants) {
            let tag = person
                .streaming
                .then(|| crate::controls::live_pill_in(&app.theme, false, None));
            speakers = speakers.push(speaker(ctx, person, live, right, tag));
        }
    }
    let list = container(speakers)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(side)
        .align_y(if corner.bottom() {
            Alignment::End
        } else {
            Alignment::Start
        });
    if !state.editing {
        return list.into();
    }
    stack![list, frame(live)].into()
}

/// Edit mode's layer: a frame to drag the window by, and its buttons.
fn frame<'a>(accent: Color) -> Element<'a, Message> {
    let panel = container(
        column![
            text("Drag to move the overlay")
                .size(15)
                .font(BOLD)
                .color(Color::WHITE),
            row![
                button(text("Done").size(14)).on_press(message(Event::Edit(false))),
                button(text("Reset").size(14)).on_press(message(Event::Reset)),
            ]
            .spacing(8),
        ]
        .spacing(10)
        .align_x(Alignment::Center),
    )
    .padding(14)
    .style(|_| iced::widget::container::Style {
        background: Some(Color::from_rgba(0.0, 0.0, 0.0, 0.8).into()),
        border: Border {
            radius: 8.0.into(),
            ..Border::default()
        },
        ..Default::default()
    });
    mouse_area(container(panel).center(Length::Fill).style(move |_| {
        iced::widget::container::Style {
            background: Some(Color::from_rgba(0.0, 0.0, 0.0, 0.35).into()),
            border: Border {
                color: accent,
                width: 2.0,
                radius: 8.0.into(),
            },
            ..Default::default()
        }
    }))
    .on_press(message(Event::Drag))
    .into()
}

/// Those speaking, the one who began first on top and each who joined in
/// below, as they came. Someone silent for [`HOLD`] drops out, and speaks
/// anew at the bottom.
fn in_order<'a>(app: &App, people: &'a [voice::Participant]) -> Vec<&'a voice::Participant> {
    let now = std::time::Instant::now();
    let mut order = app.call.overlay_order.borrow_mut();
    for person in people.iter().filter(|person| super::speaking(person)) {
        match order.iter_mut().find(|(id, _)| *id == person.id) {
            Some(seen) => seen.1 = now,
            None => order.push((person.id.clone(), now)),
        }
    }
    order.retain(|(id, last)| {
        now.duration_since(*last) < HOLD && people.iter().any(|person| person.id == *id)
    });
    order
        .iter()
        .filter_map(|(id, _)| people.iter().find(|person| person.id == *id))
        .filter(|person| super::speaking(person))
        .collect()
}

/// One person speaking: their picture, ringed, their name on a dark label,
/// and LIVE if they share their screen. The picture is on the right of the
/// name if `right`, and LIVE on the other side of it.
fn speaker<'a>(
    ctx: crate::ctx::Ctx<'a>,
    person: &'a voice::Participant,
    ring: Color,
    right: bool,
    tag: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let avatar = container(ctx.avatar(
        person.avatar.as_deref(),
        &person.user,
        AVATAR,
        AVATAR / 2.0,
        1.0,
    ))
    .padding(2)
    .style(move |_| iced::widget::container::Style {
        border: Border {
            color: ring,
            width: 2.0,
            radius: (AVATAR / 2.0 + 2.0).into(),
        },
        ..Default::default()
    });
    let name = container(
        text(person.user.as_str())
            .size(16)
            .font(BOLD)
            .color(Color::WHITE)
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced),
    )
    .padding(Padding {
        top: 3.0,
        bottom: 3.0,
        left: 8.0,
        right: 8.0,
    })
    .max_width(WIDTH - AVATAR - 24.0 - if tag.is_some() { LIVE_WIDTH } else { 0.0 })
    .clip(true)
    .style(|_| iced::widget::container::Style {
        background: Some(Color::from_rgba(0.0, 0.0, 0.0, 0.7).into()),
        border: Border {
            radius: 6.0.into(),
            ..Border::default()
        },
        ..Default::default()
    });
    let line = if right {
        row![].extend(tag).push(name).push(avatar)
    } else {
        row![avatar, name].extend(tag)
    };
    line.spacing(8).align_y(Alignment::Center).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_sits_in_its_corner() {
        let window = Size::new(WIDTH, HEIGHT);
        let monitor = Size::new(1920.0, 1080.0);
        assert_eq!(
            Corner::TopLeft.place()(window, monitor),
            Point::new(MARGIN, MARGIN)
        );
        assert_eq!(
            Corner::TopRight.place()(window, monitor),
            Point::new(1920.0 - WIDTH - MARGIN, MARGIN)
        );
        assert_eq!(
            Corner::BottomLeft.place()(window, monitor),
            Point::new(MARGIN, 1080.0 - HEIGHT - MARGIN)
        );
        assert_eq!(
            Corner::BottomRight.place()(window, monitor),
            Point::new(1920.0 - WIDTH - MARGIN, 1080.0 - HEIGHT - MARGIN)
        );
    }

    #[test]
    fn a_corner_is_found_by_its_place_in_the_list() {
        for (index, corner) in Corner::ALL.into_iter().enumerate() {
            assert_eq!(corner.index(), index);
        }
    }

    #[test]
    fn the_corner_follows_the_half_of_the_monitor() {
        assert_eq!(Corner::of(false, false), Corner::TopLeft);
        assert_eq!(Corner::of(true, false), Corner::TopRight);
        assert_eq!(Corner::of(false, true), Corner::BottomLeft);
        assert_eq!(Corner::of(true, true), Corner::BottomRight);
    }

    #[test]
    fn the_picture_is_on_the_side_chosen() {
        assert!(AvatarSide::Edge.right(Corner::TopRight));
        assert!(!AvatarSide::Edge.right(Corner::TopLeft));
        assert!(AvatarSide::Right.right(Corner::TopLeft));
        assert!(!AvatarSide::Left.right(Corner::BottomRight));
        for (index, side) in AvatarSide::ALL.into_iter().enumerate() {
            assert_eq!(side.index(), index);
        }
    }

    #[test]
    fn the_overlays_theme_is_known_by_its_name() {
        assert!(is_theme(&theme()));
        assert!(!is_theme(&iced::Theme::Dark));
    }
}
