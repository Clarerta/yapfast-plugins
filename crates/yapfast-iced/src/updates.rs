//! Updates: the desktop's `Updates` looks at the releases and installs one
//! (`desktop.rs`); this asks for a look when the check is turned on, on
//! Check now, once at start with the check on and every six hours after,
//! shows what it found, and tells of a newer release once in a
//! notification that opens About. Automatic installs require opting in.
//! Once the update is ready, the window ends so `main`
//! can finish it. It runs with Settings closed; About only shows it
//! (`settings/updates.rs`).

use std::time::Duration;

use iced::Task;

use crate::{
    app::{App, Message},
    desktop::{self, ABOUT, UpdateChoices, UpdateStatus, UpdatesShown},
    layout::Layout,
    settings::Section,
};
use yapfast_core::i18n::{self, tr};

/// How long between looks while Yapfast runs. GitHub allows an address 60
/// requests an hour without an account.
pub const EVERY: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Clone, Debug)]
pub enum Event {
    /// Six hours went by.
    Due,
    CheckNow,
    TrayRetry,
    Dismiss,
    Restart,
    Install,
    Cancel,
    Skip,
    /// The offered release's page, in the browser.
    View,
}

/// What the person chose of updates: nightlies or not, and the release
/// skipped.
pub fn choices(layout: &Layout) -> UpdateChoices {
    let prefs = &layout.prefs;
    UpdateChoices {
        nightlies: prefs.update_nightlies,
        skipped: prefs.skipped_update.clone(),
    }
}

/// What About shows of the updates, where the desktop offers them.
pub fn shown(layout: &Layout) -> Option<UpdatesShown> {
    Some(desktop::desktop().updates()?.shown(&choices(layout)))
}

pub fn update_choices(app: &App) -> UpdateChoices {
    choices(&app.layout)
}

/// Looks at the releases; `announce` tells of a newer one in a
/// notification, as a look nobody asked for does.
pub fn look_for_updates(app: &mut App, announce: bool) {
    let Some(updates) = desktop::desktop().updates() else {
        return;
    };
    app.announce_updates |= announce;
    updates.look();
}

/// The look or the update went further: a release to tell of, or an
/// update ready to finish.
pub fn updates_heard(app: &mut App) -> Task<Message> {
    let Some(updates) = desktop::desktop().updates() else {
        return Task::none();
    };
    if matches!(
        app.tray_update,
        Some(Banner::Checking | Banner::Downloading(..) | Banner::Ready)
    ) {
        follow_tray(app, updates);
        return Task::none();
    }
    if updates.ready() {
        tracing::info!("the update is ready; ending to finish it");
        crate::exit_for(crate::Exit::Update);
        return app.quit();
    }
    let choices = update_choices(app);
    if app.announce_updates && updates.shown(&choices).status != UpdateStatus::Checking {
        app.announce_updates = false;
        let shown = updates.shown(&choices);
        if cfg!(windows)
            && app.layout.prefs.auto_install_plugins_build
            && app.layout.prefs.checks_updates()
            && !app.client.state().preview
            && !app.client.state().voice.active()
            && shown.status == UpdateStatus::Available
            && shown.can_install
            && !shown.installing
            && shown.install_error.is_empty()
        {
            updates.install(&choices);
        } else {
            announce_update(app, updates.offered(&choices));
        }
    }
    Task::none()
}

/// Tells of the newest release in a notification, once for each release,
/// unless notifications are off or the person skipped it.
fn announce_update(app: &mut App, offered: Option<desktop::Offered>) {
    let Some(offered) = offered.filter(|offered| !offered.skipped) else {
        return;
    };
    if app.tray_update.is_none() {
        app.tray_update = Some(Banner::Offer(i18n::fill(
            tr("Yapfast {} is available."),
            &[&offered.tag],
        )));
    }
    let prefs = &mut app.layout.prefs;
    if prefs.announced_update.as_deref() == Some(offered.tag.as_str()) {
        return;
    }
    prefs.announced_update = Some(offered.tag.clone());
    crate::layout::store(app.client.root(), "announced_update", &offered.tag);
    if !app.layout.prefs.notifications.unwrap_or(true) {
        return;
    }
    if let Some(notifier) = &app.shell.notifier {
        notifier.show(
            yapfast_core::chat::Alert {
                room: ABOUT.into(),
                title: i18n::fill(tr("Yapfast {} is available"), &[&offered.tag]),
                body: tr("Click to see what's new.").into(),
                picture: None,
                call: false,
                mention: false,
                quiet: false,
                volume: None,
                plugin: None,
            },
            true,
        );
    }
}

pub fn update(app: &mut App, event: Event) -> Task<Message> {
    let Some(updates) = desktop::desktop().updates() else {
        return Task::none();
    };
    let choices = update_choices(app);
    match event {
        Event::TrayRetry => tray_check(app),
        Event::Dismiss => {
            if matches!(app.tray_update.take(), Some(Banner::Ready)) {
                updates.cancel();
            }
        }
        Event::Restart => {
            if updates.ready() {
                crate::exit_for(crate::Exit::Update);
                return app.quit();
            }
        }
        Event::Due => {
            if app.layout.prefs.checks_updates() {
                look_for_updates(app, true);
            }
        }
        Event::CheckNow => look_for_updates(app, false),
        Event::Install => {
            app.tray_update = None;
            updates.install(&choices);
        }
        Event::Cancel => {
            updates.cancel();
            if !updates.installing() {
                app.tray_update = None;
            }
        }
        Event::Skip => {
            app.tray_update = None;
            if let Some(offered) = updates.offered(&choices).filter(|offered| !offered.skipped) {
                crate::layout::store(app.client.root(), "skipped_update", &offered.tag);
                app.layout.prefs.skipped_update = Some(offered.tag);
            }
        }
        Event::View => {
            if let Some(offered) = updates.offered(&choices) {
                crate::browser::open(&offered.page);
            }
        }
    }
    Task::none()
}

/// An update downloads: About shows how far, a few times a second.
pub fn updates_installing(app: &App) -> bool {
    (app.win.settings.is_open() || matches!(app.tray_update, Some(Banner::Downloading(..))))
        && !matches!(app.tray_update, Some(Banner::Ready))
        && desktop::desktop()
            .updates()
            .is_some_and(|updates| updates.installing())
}

/// Settings on About, as the release's notification opens it.
pub fn open_about(app: &mut App) -> Task<Message> {
    app.open_settings(Section::About)
}

/// Explicit tray checks are independent of timed notifications and their
/// once-per-version suppression. A download never restarts a call on its own.
#[derive(Debug)]
pub enum Banner {
    Checking,
    Offer(String),
    Downloading(String, bool),
    Ready,
    Result(String, bool),
}

pub fn tray_check(app: &mut App) {
    app.announce_updates = false;
    let Some(updates) = desktop::desktop().updates() else {
        app.tray_update = Some(Banner::Result(tr("Updates unavailable").to_owned(), false));
        return;
    };
    app.tray_update = Some(Banner::Checking);
    if updates.installing() {
        follow_tray(app, updates);
    } else {
        updates.look();
    }
}

pub(crate) fn follow_tray(app: &mut App, updates: &dyn desktop::Updates) {
    let choices = update_choices(app);
    let shown = updates.shown(&choices);
    let banner = if updates.ready() {
        Banner::Ready
    } else if shown.installing {
        Banner::Downloading(shown.install_text, shown.can_cancel)
    } else if !shown.install_error.is_empty() {
        Banner::Result(
            i18n::fill(tr("Couldn't update: {}"), &[&shown.install_error]),
            true,
        )
    } else {
        match shown.status {
            UpdateStatus::Checking => Banner::Checking,
            UpdateStatus::Available
                if shown.can_install && matches!(app.tray_update, Some(Banner::Checking)) =>
            {
                app.tray_update = Some(Banner::Downloading(tr("Preparing…").to_owned(), false));
                updates.install(&choices);
                return;
            }
            UpdateStatus::Available => Banner::Result(shown.install_note, true),
            UpdateStatus::Current => Banner::Result(tr("You're up to date.").to_owned(), false),
            UpdateStatus::Failed => Banner::Result(
                i18n::fill(tr("Couldn't check for updates: {}"), &[&shown.error]),
                true,
            ),
            UpdateStatus::Skipped => Banner::Result(
                i18n::fill(
                    tr("You skipped {}. We'll tell you about the next one."),
                    &[&shown.latest],
                ),
                false,
            ),
            _ => Banner::Result(tr("Updates unavailable").to_owned(), false),
        }
    };
    app.tray_update = Some(banner);
}

pub fn banner(app: &App) -> Option<iced::Element<'_, Message>> {
    use crate::controls::{Kind, action};
    use iced::{
        Alignment, Length,
        widget::{container, opaque, row, text},
    };
    let theme = &app.theme;
    let state = app.tray_update.as_ref()?;
    let label = match state {
        Banner::Checking => tr("Checking for updates…"),
        Banner::Offer(s) | Banner::Downloading(s, _) | Banner::Result(s, _) => s.as_str(),
        Banner::Ready => tr("Update ready"),
    };
    let button =
        |label, kind, event| action(theme, label, kind, Some(Message::Updates(event))).small();
    let mut line = row![text(label).size(14).color(theme.text).width(Length::Fill)]
        .align_y(Alignment::Center)
        .spacing(8);
    match state {
        Banner::Offer(_) => {
            line = line
                .push(button(tr("Download"), Kind::Primary, Event::TrayRetry))
                .push(button(tr("Later"), Kind::Plain, Event::Dismiss));
        }
        Banner::Checking | Banner::Downloading(_, false) => {}
        Banner::Downloading(_, true) => {
            line = line.push(button(tr("Cancel"), Kind::Plain, Event::Cancel))
        }
        Banner::Ready => {
            line = line
                .push(button(
                    tr("Update and restart"),
                    Kind::Primary,
                    Event::Restart,
                ))
                .push(button(tr("Later"), Kind::Plain, Event::Dismiss));
        }
        Banner::Result(_, error) => {
            if *error {
                line = line.push(button(tr("Retry"), Kind::Primary, Event::TrayRetry));
            }
            line = line.push(button(tr("Close"), Kind::Plain, Event::Dismiss));
        }
    }
    let note = container(line)
        .width(Length::Fill)
        .max_width(560)
        .padding([10, 14])
        .style(move |_| iced::widget::container::Style {
            shadow: theme.surface_shadow("toast", crate::style::raised_shadow()),
            border: iced::Border::default()
                .rounded(10)
                .width(1)
                .color(theme.accent),
            ..crate::style::rounded(theme.raised, 10)
        });
    Some(
        container(opaque(note))
            .center_x(Length::Fill)
            .padding(iced::Padding {
                top: crate::window_bar::bar_height(app) + 12.0,
                right: 12.0,
                bottom: 0.0,
                left: 12.0,
            })
            .into(),
    )
}
