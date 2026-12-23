//! Hovering asks only for published stills. It never joins or watches a call.
use super::{Event, View};
use crate::{
    app::{App, Message},
    controls,
    elide::elide,
    fonts::BOLD,
    style::rounded,
    widgets::Pic,
};
use iced::{
    Element, Size, Task,
    widget::{column, container, row, text, tooltip},
};
use yapfast_core::{
    application::{Action, AppState},
    chat::VoicePerson,
    clock, discord,
};

#[derive(Default)]
pub(super) struct Hover {
    ticket: u64,
    shown: Option<(String, u64)>,
}

// The room row itself is never a stream target. A one-to-one DM
// represents its recipient, so that row can still preview their stream.
fn streamer<'a>(state: &'a AppState, pointed: &str) -> Option<(&'a VoicePerson, &'a str)> {
    let (room, user) = match pointed.strip_prefix("person:") {
        Some(person) => {
            let (room, user) = person.rsplit_once(':')?;
            (room, Some(user))
        }
        None => (pointed, None),
    };
    if !room.starts_with("discord:") || state.preview || !state.can_join_voice(room) {
        return None;
    }
    let room = state.rooms.iter().find(|r| r.id == room)?;
    let user = match user {
        Some(id) => id,
        None if room.direct => room.person.as_deref()?,
        None => return None,
    };
    if state.discord_user.as_deref() == Some(user) {
        return None;
    }
    let person = room
        .people
        .iter()
        .find(|p| p.id == user && p.streaming && !p.elsewhere)?;
    Some((person, &room.id))
}

fn later(ticket: u64, ms: u64) -> Task<Message> {
    Task::perform(
        async move { tokio::time::sleep(std::time::Duration::from_millis(ms)).await },
        move |_| Message::Side(Event::Preview(ticket)),
    )
}

pub(super) fn follow(app: &mut App) -> Task<Message> {
    let hover = &mut app.sidebar.previews;
    hover.ticket = hover.ticket.wrapping_add(1);
    hover.shown = None;
    if app
        .pointed
        .side
        .as_deref()
        .and_then(|id| streamer(app.client.state(), id))
        .is_some()
    {
        return later(hover.ticket, 200);
    }
    Task::none()
}

pub(super) fn load(app: &mut App, ticket: u64) -> Task<Message> {
    let hover = &mut app.sidebar.previews;
    if ticket != hover.ticket {
        return Task::none();
    }
    let Some(id) = app.pointed.side.as_deref() else {
        return Task::none();
    };
    let Some((person, room)) = streamer(app.client.state(), id) else {
        return Task::none();
    };
    let minute = clock::now_ms() / 60_000;
    let Some(key) = discord::stream_picture(room, &person.id, minute) else {
        return Task::none();
    };
    hover.shown = Some((id.to_owned(), minute));
    app.client.dispatch(Action::WantedPictures(vec![key]));
    later(ticket, 60_000)
}

impl<'a> View<'a> {
    pub(super) fn with_previews(
        self,
        id: &str,
        body: Element<'a, Message>,
    ) -> Element<'a, Message> {
        let Some(card) = self.preview_card(id) else {
            return body;
        };
        tooltip(body, card, tooltip::Position::Right)
            .gap(8)
            .snap_within_viewport(true)
            .into()
    }

    pub(super) fn preview_card(self, id: &str) -> Option<Element<'a, Message>> {
        let (target, minute) = self.s.previews.shown.as_ref()?;
        if target != id || self.cx.pointed.side.as_deref() != Some(id) {
            return None;
        }
        let (person, room) = streamer(self.cx.state, id)?;
        let key = discord::stream_picture(room, &person.id, *minute)?;
        let theme = self.cx.look.theme;
        let width: f32 = 320.0;
        let height: f32 = 180.0;
        let picture = self.cx.state.pictures.get(&key);
        let image = picture
            .filter(|p| p.width > 0 && p.height > 0)
            .and_then(|p| {
                let scale = (width / p.width as f32).min(height / p.height as f32);
                let w = (p.width as f32 * scale).round().max(1.0);
                let h = (p.height as f32 * scale).round().max(1.0);
                self.cx
                    .fit(p, w as u32, h as u32, false)
                    .map(|handle| Pic::new(handle, Size::new(w, h)).radius(6.0))
            });
        let content: Element<'a, Message> = if let Some(image) = image {
            image.into()
        } else {
            let label = if picture.is_some() {
                "Preview unavailable"
            } else {
                "Loading preview..."
            };
            text(yapfast_core::i18n::tr(label))
                .size(12)
                .color(theme.secondary)
                .into()
        };
        let media = container(content)
            .center_x(width)
            .center_y(height)
            .style(move |_| rounded(theme.hover, 6));
        let label = row![
            self.cx
                .avatar(person.avatar.as_deref(), &person.name, 22.0, 11.0, 1.0),
            elide(person.name.clone())
                .size(14)
                .font(BOLD)
                .color(theme.text),
            controls::live_pill_in(theme, false, None)
        ]
        .align_y(iced::Alignment::Center)
        .spacing(8)
        .width(width);
        let card = column![label, media].spacing(8).padding(10);
        Some(controls::tip_wrap(
            theme,
            container(card).style(controls::tip_style(theme)),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_hovered_streamer_gets_a_preview() {
        let mut app = yapfast_core::application::member_server(&["30"]);
        let state = &mut app.state;
        let room = state.rooms.iter_mut().find(|r| r.voice).unwrap();
        let room = std::sync::Arc::make_mut(room);
        let id = room.id.clone();
        room.people = (50..53)
            .map(|i| VoicePerson {
                id: i.to_string(),
                streaming: i < 52,
                video: i == 52,
                ..Default::default()
            })
            .collect();
        assert!(streamer(state, &id).is_none());
        let target = |user| format!("person:{id}:{user}");
        assert!(streamer(state, &target(52)).is_none());
        for user in [50, 51] {
            let (person, room) = streamer(state, &target(user)).unwrap();
            assert_eq!(person.id, user.to_string());
            assert_eq!(room, id);
        }
        assert!(!state.voice.active());
        let room = state.rooms.iter_mut().find(|r| r.id == id).unwrap();
        std::sync::Arc::make_mut(room).join_locked = true;
        assert!(streamer(state, &target(50)).is_none());
    }

    #[test]
    fn switching_rows_discards_the_first_timer_and_exit_hides_the_card() {
        let (mut app, _folder) = crate::tests::preview();
        app.client.app = yapfast_core::application::member_server(&["30"]);
        let room = app
            .client
            .app
            .state
            .rooms
            .iter_mut()
            .find(|r| r.voice)
            .unwrap();
        let room = std::sync::Arc::make_mut(room);
        let id = room.id.clone();
        room.people = (50..52)
            .map(|i| VoicePerson {
                id: i.to_string(),
                streaming: true,
                ..Default::default()
            })
            .collect();
        let first = format!("person:{id}:50");
        let second = format!("person:{id}:51");
        let _ = super::super::update(&mut app, Event::Point(first.clone(), true));
        let old = app.sidebar.previews.ticket;
        let _ = super::super::update(&mut app, Event::Point(second.clone(), true));
        let current = app.sidebar.previews.ticket;
        let _ = super::super::update(&mut app, Event::Point(first, false));
        let _ = load(&mut app, old);
        assert!(app.sidebar.previews.shown.is_none());
        let _ = load(&mut app, current);
        assert_eq!(app.sidebar.previews.shown.as_ref().unwrap().0, second);
        let _ = super::super::update(&mut app, Event::Point(second, false));
        let _ = load(&mut app, current);
        assert!(app.sidebar.previews.shown.is_none());
        assert!(!app.client.state().voice.active());
    }
}
