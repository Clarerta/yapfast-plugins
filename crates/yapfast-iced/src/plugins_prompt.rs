//! The plugins build's updater messages, drawn inside the window.
//! The updater's thread (`src/plugins_update.rs`) reports its progress here
//! while it checks for and installs a newer release.

use std::{
    sync::{
        LazyLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use iced::{
    Alignment, Color, Element, Length,
    futures::Stream,
    widget::{Space, column, container, row, text},
};
use tokio::sync::watch;
use yapfast_core::themes::package::art::ArtSurface;

use crate::{
    app::{App, Message},
    controls::{self, Kind},
    fonts::{BOLD, MEDIUM},
    pictures::Icon,
    style,
};

/// What the updater is doing, as the notice shows it.
#[derive(Clone, Debug)]
pub enum Status {
    /// A manual check is asking GitHub for the newest release.
    Checking,
    /// The manual check found no newer release.
    Current,
    /// A newer release is being downloaded.
    Downloading { tag: String },
    /// It is installed and Yapfast is about to restart into it.
    Restarting { tag: String },
    /// Installing it failed; Yapfast stays on the current version.
    Failed { message: String },
    /// Asking GitHub for the newest release failed.
    CheckFailed { message: String },
}

impl Status {
    fn text(&self) -> String {
        match self {
            Status::Checking => "Проверка обновлений…".to_owned(),
            Status::Current => "Установлена последняя версия Yapfast".to_owned(),
            Status::Downloading { tag } => format!("Загружается обновление Yapfast {tag}…"),
            Status::Restarting { tag } => {
                format!("Обновление Yapfast {tag} готово. Перезапуск…")
            }
            Status::Failed { message } => format!("Не удалось обновить Yapfast: {message}"),
            Status::CheckFailed { message } => {
                format!("Не удалось проверить обновления: {message}")
            }
        }
    }

    fn failed(&self) -> bool {
        matches!(self, Status::Failed { .. } | Status::CheckFailed { .. })
    }
}

/// The status on screen, if any, with the number of the notice that showed it.
static STATUS: LazyLock<watch::Sender<Option<(u64, Status)>>> =
    LazyLock::new(|| watch::Sender::new(None));

/// The number the next notice gets.
static NEXT: AtomicU64 = AtomicU64::new(1);

/// Shows the updater's status in the window. Call it from any thread.
/// Returns the notice's number, for [`show_for`] to take down.
pub fn show(status: Status) -> u64 {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    STATUS.send_replace(Some((id, status)));
    id
}

/// Shows `status` and takes it down after `duration`, unless another status
/// took its place in the meantime.
pub fn show_for(status: Status, duration: Duration) {
    let id = show(status);
    std::thread::spawn(move || {
        std::thread::sleep(duration);
        STATUS.send_if_modified(|current| {
            let mine = current.as_ref().is_some_and(|(shown, _)| *shown == id);
            if mine {
                *current = None;
            }
            mine
        });
    });
}

/// The failure notice was dismissed.
pub(crate) fn dismiss() {
    STATUS.send_replace(None);
}

/// Wakes the window as the status arrives or changes.
pub(crate) fn wakes() -> impl Stream<Item = ()> {
    let mut receiver = STATUS.subscribe();
    // A status set before the window listened still wakes it.
    receiver.mark_changed();
    iced::futures::stream::unfold(receiver, |mut receiver| async move {
        receiver.changed().await.ok()?;
        Some(((), receiver))
    })
}

/// The updater's notice, while there is one.
pub(crate) fn view(app: &App) -> Option<Element<'_, Message>> {
    let (_, status) = STATUS.borrow().clone()?;
    let theme = &app.theme;
    let mut line = row![].spacing(10).align_y(Alignment::Center);
    if status.failed() {
        line = line.push(app.look().glyph(Icon::TriangleAlert, 18, theme.accent));
    }
    line = line.push(
        text(status.text())
            .size(14)
            .font(if status.failed() { MEDIUM } else { BOLD })
            .color(theme.text),
    );
    if status.failed() {
        line = line.push(
            controls::action(
                theme,
                "Скрыть",
                Kind::Ghost,
                Some(Message::PluginsUpdateDismiss),
            )
            .small(),
        );
    }
    let surface = ArtSurface::Toast;
    let decorated =
        app.themes.decorates(&theme.id, surface) || theme.package_paint("raised").is_some();
    let tip = if decorated {
        Color::TRANSPARENT
    } else {
        theme.tooltip
    };
    let note = container(line)
        .padding([0, 14])
        .height(36)
        .align_y(Alignment::Center)
        .max_width(560)
        .style(move |_| container::Style {
            border: theme.surface_border("toast", 18.0, 0.0, Color::TRANSPARENT),
            shadow: theme.surface_shadow("toast", style::raised_shadow()),
            ..style::rounded(tip, theme.surface_radius("toast", 18.0))
        });
    let note = crate::theme_art::surface(note, app.ctx(), surface);
    Some(
        column![
            Space::new().height(crate::window_bar::bar_height(app) + 12.0),
            container(note).center_x(Length::Fill)
        ]
        .into(),
    )
}
