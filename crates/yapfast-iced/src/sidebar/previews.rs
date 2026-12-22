//! Hovering asks only for published stills. It never joins or watches a call.
use super::{Event, View};
use crate::{
    app::{App, Message},
    controls,
    elide::elide,
    fonts::BOLD,
    pictures::Icon,
    style::rounded,
    widgets::Pic,
};
use iced::{
    Element, Size, Task,
    widget::{column, container, row, text, tooltip},
};
use yapfast_core::{
    application::{Action, AppState},
    chat::{ChatRoom, VoicePerson},
    clock, discord,
};

const PAGE: usize = 4;

#[derive(Default)]
pub(super) struct Hover {
    ticket: u64,
    shown: Option<(String, usize, u64)>,
}

struct Gallery<'a> {
    room: &'a ChatRoom,
    people: Vec<&'a VoicePerson>,
}

fn gallery<'a>(state: &'a AppState, pointed: &str) -> Option<Gallery<'a>> {
    let (room, user) = if let Some(person) = pointed.strip_prefix("person:") {
        let (room, user) = person.rsplit_once(':')?;
        (room, Some(user))
    } else {
        (pointed, None)
    };
    if !room.starts_with("discord:") || state.preview || !state.can_join_voice(room) {
        return None;
    }
    let room = state.rooms.iter().find(|r| r.id == room)?;
    let mut people: Vec<_> = room
        .people
        .iter()
        .filter(|p| {
            !p.elsewhere
                && (p.streaming || p.video)
                && user.is_none_or(|id| id == p.id)
                && state.discord_user.as_deref() != Some(p.id.as_str())
        })
        .collect();
    people.sort_by_key(|p| !p.streaming);
    (!people.is_empty()).then_some(Gallery { room, people })
}

impl Gallery<'_> {
    fn page(&self, n: usize) -> &[&VoicePerson] {
        let from = (n % self.people.len().div_ceil(PAGE)) * PAGE;
        &self.people[from..(from + PAGE).min(self.people.len())]
    }
    fn key(&self, person: &VoicePerson, minute: u64) -> Option<String> {
        if !person.streaming {
            return None;
        }
        discord::stream_picture(&self.room.id, &person.id, minute)
    }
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
        .and_then(|id| gallery(app.client.state(), id))
        .is_some()
    {
        return later(hover.ticket, 300);
    }
    Task::none()
}

pub(super) fn load(app: &mut App, ticket: u64) -> Task<Message> {
    let hover = &mut app.sidebar.previews;
    if ticket != hover.ticket || app.sidebar.voice_card_off {
        return Task::none();
    }
    let Some(id) = app.pointed.side.as_deref() else {
        return Task::none();
    };
    let Some(gallery) = gallery(app.client.state(), id) else {
        return Task::none();
    };
    let minute = clock::now_ms() / 60_000;
    let page = hover.shown.as_ref().map_or(0, |(_, p, _)| p + 1);
    let keys: Vec<_> = gallery
        .page(page)
        .iter()
        .filter_map(|p| gallery.key(p, minute))
        .collect();
    let delay = if gallery.people.len() > PAGE {
        5000
    } else {
        60_000
    };
    hover.shown = Some((id.to_owned(), page, minute));
    if !keys.is_empty() {
        app.client.dispatch(Action::WantedPictures(keys));
    }
    later(ticket, delay)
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
        let (target, page, minute) = self.s.previews.shown.as_ref()?;
        if target != id || self.cx.pointed.side.as_deref() != Some(id) || self.s.voice_card_off {
            return None;
        }
        let gallery = gallery(self.cx.state, id)?;
        let people = gallery.page(*page);
        let theme = self.cx.look.theme;
        let width: f32 = if people.len() == 1 { 304.0 } else { 184.0 };
        let height = width * 9.0 / 16.0;
        let pages = gallery.people.len().div_ceil(PAGE);
        let mut card = column![].spacing(10).padding(12);
        if pages > 1 {
            card = card.push(
                text(format!(
                    "{}    {}/{}",
                    gallery.room.name,
                    page % pages + 1,
                    pages
                ))
                .size(12)
                .color(theme.secondary),
            );
        }
        for pair in people.chunks(2) {
            let mut line = row![].spacing(10);
            for person in pair {
                let key = gallery.key(person, *minute);
                let picture = key.as_ref().and_then(|k| self.cx.state.pictures.get(k));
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
                } else if person.streaming {
                    let label = if picture.is_some() || key.is_none() {
                        "Preview unavailable"
                    } else {
                        "Loading preview..."
                    };
                    text(label).size(12).color(theme.secondary).into()
                } else {
                    column![
                        self.cx
                            .avatar(person.avatar.as_deref(), &person.name, 34.0, 17.0, 1.0),
                        text("Camera on").size(12).color(theme.secondary)
                    ]
                    .align_x(iced::Alignment::Center)
                    .spacing(6)
                    .into()
                };
                let media = container(content)
                    .center_x(width)
                    .center_y(height)
                    .style(move |_| rounded(theme.hover, 6));
                let mut label = row![
                    elide(person.name.clone())
                        .size(13)
                        .font(BOLD)
                        .color(theme.text)
                ]
                .align_y(iced::Alignment::Center)
                .spacing(6)
                .width(width);
                if person.video {
                    label = label.push(self.cx.look.glyph(Icon::Video, 15, theme.secondary));
                }
                if person.streaming {
                    label = label.push(controls::live_pill_in(theme, false, None));
                }
                line = line.push(column![media, label].spacing(5).width(width));
            }
            card = card.push(line);
        }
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
    fn hovering_pages_through_stills_without_joining_or_fetching_cameras() {
        let mut app = yapfast_core::application::member_server(&["30"]);
        let state = &mut app.state;
        let room = state.rooms.iter_mut().find(|r| r.voice).unwrap();
        let room = std::sync::Arc::make_mut(room);
        let id = room.id.clone();
        room.people = (50..56)
            .map(|i| VoicePerson {
                id: i.to_string(),
                streaming: i < 55,
                video: i == 55,
                ..Default::default()
            })
            .collect();
        let all = gallery(state, &id).unwrap();
        assert_eq!(all.page(0).len(), 4);
        assert_eq!(all.page(1).len(), 2);
        assert_eq!(all.page(2)[0].id, "50");
        assert!(all.key(all.page(1)[1], 1).is_none());
        let target = gallery(state, &format!("person:{id}:54")).unwrap();
        assert_eq!(target.people.len(), 1);
        assert!(target.key(target.people[0], 1).unwrap().ends_with(":54"));
        assert!(!state.voice.active());
        let room = state.rooms.iter_mut().find(|r| r.id == id).unwrap();
        std::sync::Arc::make_mut(room).join_locked = true;
        assert!(gallery(state, &id).is_none());
    }
}
