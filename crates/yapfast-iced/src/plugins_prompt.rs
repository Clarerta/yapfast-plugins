//! The plugins build's updater messages, drawn inside the window.
//! The updater's thread (`src/plugins_update.rs`) reports its progress here
//! while it downloads and installs a newer release on its own.

use std::sync::LazyLock;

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

/// What the automatic updater is doing, as the notice shows it.
#[derive(Clone, Debug)]
pub enum Status {
    /// A newer release is being downloaded.
    Downloading { tag: String },
    /// It is installed and Yapfast is about to restart into it.
    Restarting { tag: String },
    /// Installing it failed; Yapfast stays on the current version.
    Failed { message: String },
}

impl Status {
    fn text(&self) -> String {
        match self {
            Status::Downloading { tag } => format!("Загружается обновление Yapfast {tag}…"),
            Status::Restarting { tag } => {
                format!("Обновление Yapfast {tag} готово. Перезапуск…")
            }
            Status::Failed { message } => format!("Не удалось обновить Yapfast: {message}"),
        }
    }

    fn failed(&self) -> bool {
        matches!(self, Status::Failed { .. })
    }
}

/// The status on screen, if any.
static STATUS: LazyLock<watch::Sender<Option<Status>>> = LazyLock::new(|| watch::Sender::new(None));

/// Shows the updater's status in the window. Call it from any thread.
pub fn show(status: Status) {
    STATUS.send_replace(Some(status));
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
    let status = STATUS.borrow().clone()?;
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
