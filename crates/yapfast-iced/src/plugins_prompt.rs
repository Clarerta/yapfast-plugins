//! The plugins build's updater messages, drawn inside the window.
//! The updater's thread (`src/plugins_update.rs`) reports its progress here
//! while it checks for and installs a newer release.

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
            Status::Checking => "Проверяем Clarerta/yapfast-plugins на GitHub…".to_owned(),
            Status::Current => "Yapfast Plugins — установлена последняя версия".to_owned(),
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

    fn dismissible(&self) -> bool {
        self.failed() || matches!(self, Status::Current)
    }

    fn failed(&self) -> bool {
        matches!(self, Status::Failed { .. } | Status::CheckFailed { .. })
    }
}

static STATUS: LazyLock<watch::Sender<Option<Status>>> = LazyLock::new(|| watch::Sender::new(None));

pub fn show(status: Status) {
    STATUS.send_replace(Some(status));
}

pub(crate) fn dismiss() {
    STATUS.send_if_modified(|current| {
        if current.as_ref().is_some_and(Status::dismissible) {
            *current = None;
            true
        } else {
            false
        }
    });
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
    let status = STATUS.borrow().clone();
    let upstream = if status.is_none() {
        Some(app.upstream_notice.as_deref()?)
    } else {
        None
    };
    let theme = &app.theme;
    let mut line = row![].spacing(10).align_y(Alignment::Center);
    if let Some(tag) = upstream {
        line = line
            .push(
                text(format!("Вышла новая версия оригинального YapFast {tag}"))
                    .size(14)
                    .font(BOLD)
                    .color(theme.text),
            )
            .push(
                controls::action(
                    theme,
                    "Подробнее",
                    Kind::Plain,
                    Some(Message::UpstreamNotice(true)),
                )
                .small(),
            )
            .push(
                controls::action(
                    theme,
                    "Скрыть",
                    Kind::Ghost,
                    Some(Message::UpstreamNotice(false)),
                )
                .small(),
            );
    } else if let Some(status) = status {
        if status.failed() {
            line = line.push(app.look().glyph(Icon::TriangleAlert, 18, theme.accent));
        }
        line = line.push(
            text(status.text())
                .size(14)
                .font(if status.failed() { MEDIUM } else { BOLD })
                .color(theme.text),
        );
        if status.dismissible() {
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
        .padding([10, 14])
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

#[cfg(test)]
mod tests {
    use super::Status;

    #[test]
    fn only_finished_checks_can_be_dismissed() {
        assert!(Status::Current.dismissible());
        assert!(
            Status::CheckFailed {
                message: String::new()
            }
            .dismissible()
        );
        assert!(!Status::Checking.dismissible());
        assert!(!Status::Downloading { tag: String::new() }.dismissible());
    }
}
