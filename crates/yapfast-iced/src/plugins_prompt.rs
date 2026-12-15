//! The plugins build's "update available" dialog, drawn inside the window.
//! The updater's thread (`src/plugins_update.rs`) asks with [`ask`], which
//! waits until the person picks one of the two buttons.

use std::sync::{LazyLock, Mutex, PoisonError, mpsc};

use iced::{
    Element, Length,
    futures::Stream,
    widget::{Space, column, container, row, text},
};
use tokio::sync::watch;

use crate::{
    app::{App, Message},
    controls::{self, Kind},
    dialog::dialog,
    fonts::BOLD,
    widgets::scroll_view,
};

/// A newer release, as the dialog shows it.
#[derive(Clone, Debug)]
pub struct Offer {
    /// The release's tag, such as `v0.5.0-plugins.6`.
    pub tag: String,
    /// This build's version.
    pub current: String,
    /// The release's notes, as plain text.
    pub notes: String,
}

/// The offer on screen, if any.
static OFFER: LazyLock<watch::Sender<Option<Offer>>> = LazyLock::new(|| watch::Sender::new(None));
/// Where its answer goes.
static ANSWER: Mutex<Option<mpsc::Sender<bool>>> = Mutex::new(None);

/// Shows the dialog and waits for the answer: whether to update now. Call it
/// from a thread of its own, never the window's.
pub fn ask(offer: Offer) -> bool {
    let (sender, receiver) = mpsc::channel();
    *ANSWER.lock().unwrap_or_else(PoisonError::into_inner) = Some(sender);
    OFFER.send_replace(Some(offer));
    receiver.recv().unwrap_or(false)
}

/// Whether the dialog shows.
pub(crate) fn open() -> bool {
    OFFER.borrow().is_some()
}

/// A button was pressed: the dialog closes and [`ask`] returns.
pub(crate) fn answer(update: bool) {
    OFFER.send_replace(None);
    if let Some(sender) = ANSWER.lock().unwrap_or_else(PoisonError::into_inner).take() {
        sender.send(update).ok();
    }
}

/// Wakes the window as an offer arrives or goes.
pub(crate) fn wakes() -> impl Stream<Item = ()> {
    let mut receiver = OFFER.subscribe();
    // An offer made before the window listened still wakes it.
    receiver.mark_changed();
    iced::futures::stream::unfold(receiver, |mut receiver| async move {
        receiver.changed().await.ok()?;
        Some(((), receiver))
    })
}

/// The dialog, while there's an offer.
pub(crate) fn view(app: &App) -> Option<Element<'_, Message>> {
    let offer = OFFER.borrow().clone()?;
    let theme = &app.theme;
    let mut body = column![
        text("Доступно обновление")
            .size(20)
            .font(BOLD)
            .color(theme.text),
        text(format!("Yapfast {} (у тебя v{})", offer.tag, offer.current))
            .size(15)
            .color(theme.secondary),
    ]
    .spacing(12)
    .padding(20);
    if !offer.notes.trim().is_empty() {
        let notes = scroll_view(
            container(text(offer.notes).size(14).color(theme.text))
                .padding(12)
                .width(Length::Fill),
        )
        .style(crate::style::scrollbar(theme));
        let sunken = theme.sunken;
        body = body.push(
            container(notes)
                .max_height(220)
                .width(Length::Fill)
                .style(move |_| crate::style::rounded(sunken, 8)),
        );
    }
    body = body.push(
        row![
            Space::new().width(Length::Fill),
            Element::from(controls::action(
                theme,
                "Позже",
                Kind::Ghost,
                Some(Message::PluginsUpdate(false)),
            )),
            Element::from(controls::action(
                theme,
                "Обновить и перезапустить",
                Kind::Primary,
                Some(Message::PluginsUpdate(true)),
            )),
        ]
        .spacing(8),
    );
    let width = 440f32.min(app.window.width - 48.0);
    // A click beside it does nothing, so it isn't dismissed by accident.
    Some(dialog(theme, body.into(), width, Message::Nothing))
}
