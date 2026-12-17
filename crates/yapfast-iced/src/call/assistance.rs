//! Access is scoped to one live stream, even across a restart in the same room.
use std::sync::{Arc, Weak};
use yapfast_core::{
    frames::Frames,
    network::Network,
    voice::{Phase, SharePhase, State},
};

#[derive(Debug, Clone)]
pub(super) enum Role {
    Host,
    Viewer(String),
}

impl Role {
    fn frames<'a>(&self, voice: &'a State) -> Option<&'a Arc<Frames>> {
        match self {
            Self::Host => voice
                .sharing
                .as_ref()
                .filter(|s| s.phase == SharePhase::Live && !s.viewers.is_empty())
                .map(|s| &s.frames),
            Self::Viewer(user) => voice
                .watching
                .iter()
                .find(|w| w.user == *user && !w.opening)?
                .frames
                .as_ref(),
        }
    }
}

pub(super) struct Scope {
    room: String,
    role: Role,
    stream: Weak<Frames>,
}

impl Scope {
    pub(super) fn bind(voice: &State, role: Role) -> Option<Self> {
        let room = voice.room.as_ref()?;
        if voice.phase != Phase::Connected || Network::of(room) != Network::Discord {
            return None;
        }
        let stream = Arc::downgrade(role.frames(voice)?);
        Some(Self {
            room: room.clone(),
            role,
            stream,
        })
    }

    pub(super) fn current(&self, voice: &State) -> bool {
        voice.phase == Phase::Connected
            && voice.room.as_ref() == Some(&self.room)
            && self
                .role
                .frames(voice)
                .is_some_and(|f| self.stream.as_ptr() == Arc::as_ptr(f))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yapfast_core::voice::{Sharing, Watching};

    #[test]
    fn permission_expires_on_restart_or_disconnect() {
        let mut voice = State {
            phase: Phase::Connected,
            room: Some("discord:123".into()),
            sharing: Some(Sharing {
                phase: SharePhase::Live,
                gpu_encoding_fallback: false,
                frames: Arc::new(Frames::create(32, 32).unwrap()),
                viewers: vec![],
            }),
            ..Default::default()
        };
        assert!(Scope::bind(&voice, Role::Host).is_none());
        voice
            .sharing
            .as_mut()
            .unwrap()
            .viewers
            .push("friend".into());
        let host = Scope::bind(&voice, Role::Host).unwrap();
        assert!(host.current(&voice));
        voice.phase = Phase::Reconnecting;
        assert!(!host.current(&voice));
        voice.phase = Phase::Connected;
        voice.sharing.as_mut().unwrap().frames = Arc::new(Frames::create(32, 32).unwrap());
        assert!(!host.current(&voice));
        voice.watching.push(Watching {
            user: "friend".into(),
            name: String::new(),
            opening: false,
            frames: Some(voice.sharing.take().unwrap().frames),
            viewers: vec![],
        });
        let viewer = Scope::bind(&voice, Role::Viewer("friend".into())).unwrap();
        assert!(viewer.current(&voice));
        voice.watching.clear();
        assert!(!viewer.current(&voice));
    }
}
mod pair;
#[cfg(test)]
mod relay;
use pair::Exchange;
mod target;
mod wire;
use super::{Event, stage};
use crate::app::{App, Message};
use iced::{
    Element, Length, Task,
    widget::{button, container, row, text, text_input},
};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub enum Packet {
    Verified(u32),
    Hello,
    Pulse,
    Allow,
    Click(u16, u16),
    Write(String),
}

#[derive(Clone)]
pub enum Control {
    Ask,
    Respond,
    Connect,
    Desktop,
    Open(Option<String>),
    Edit(String),
    Start,
    Received(u64, Packet),
    End(u64),
    Stop,
    Allow,
    Send,
    At(Option<(u16, u16)>),
    Click,
    Tick(u64),
}
impl std::fmt::Debug for Control {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RemoteControl")
    }
}
pub(crate) fn msg(c: Control) -> Message {
    Message::Call(Event::Assistance(c))
}

#[derive(Default)]
pub(super) struct Panel {
    share_started: u64,
    seen: u64,
    relay: String,
    last_list: Weak<Vec<Arc<yapfast_core::chat::ChatMessage>>>,
    target: Option<target::Target>,
    session: Option<Session>,
    generation: u64,
    error: bool,
}
struct Session {
    exchange: Exchange,
    scope: Scope,
    peer: String,
    input: String,
    tx: Option<mpsc::Sender<Packet>>,
    status: Status,
    pin: u32,
    at: Option<(u16, u16)>,
    until: Instant,
}
#[derive(PartialEq, Eq)]
enum Status {
    Asked,
    Incoming,
    Offer,
    Setup,
    Waiting,
    Confirm,
    Active,
}

fn peer(voice: &State, role: &Role) -> Option<String> {
    match role {
        Role::Viewer(id) => Some(id.clone()),
        Role::Host => {
            let local = voice.participants.iter().find(|p| p.local)?;
            let mut list = voice
                .sharing
                .as_ref()?
                .viewers
                .iter()
                .filter(|id| **id != local.id);
            let one = list.next()?;
            (list.next().is_none() && voice.participants.iter().any(|p| &p.id == one))
                .then(|| one.clone())
        }
    }
}
impl Panel {
    pub(super) fn select(&mut self, window: Option<u64>) {
        self.session = None;
        self.error = false;
        self.share_started = pair::now();
        self.target = window.and_then(target::Target::capture);
    }
    pub(super) fn viewer(&self, id: &str) -> bool {
        self.session.as_ref().is_some_and(|s| {
            s.status == Status::Active && matches!(&s.scope.role,Role::Viewer(u) if u==id)
        })
    }
    pub(super) fn available(&self) -> bool {
        self.session.is_none() && !self.error
    }
}
pub(crate) fn follow(app: &mut App) {
    if !app.layout.prefs.plugin_remote_control {
        app.call.assist.error = false;
    }
    if app.layout.prefs.plugin_remote_control
        && (app.call.assist.target.is_some() || app.call.assist.session.is_some())
        && stage::stage_shown(app)
    {
        pair::scan(&mut app.call.assist, app.client.state());
    }
    if app.call.assist.session.is_none() {
        return;
    }
    let showing = stage::stage_shown(app);
    let voice = &app.client.state().voice;
    let panel = &mut app.call.assist;
    if let Some(s) = &panel.session
        && (!showing
            || !app.layout.prefs.plugin_remote_control
            || (!matches!(s.exchange, Exchange::Manual)
                && !pair::direct(app.client.state(), &s.peer))
            || !s.scope.current(voice)
            || peer(voice, &s.scope.role).as_ref() != Some(&s.peer)
            || matches!(s.scope.role, Role::Host) && !panel.target.is_some_and(|t| t.valid())
            || Instant::now() >= s.until
            || target::stop_pressed())
    {
        panel.session = None;
    }
}
pub(super) fn update(app: &mut App, event: Control) -> Task<Message> {
    follow(app);
    let voice = &app.client.state().voice;
    let panel = &mut app.call.assist;
    if matches!(event, Control::Stop) {
        panel.session = None;
        panel.error = false;
        return Task::none();
    }
    if !app.layout.prefs.plugin_remote_control {
        return Task::none();
    }
    if matches!(event, Control::Desktop) {
        // Never carry a window invitation or its approval into Quick Assist.
        panel.session = None;
        panel.error = false;
        return Task::perform(quick_assist(), |_| Message::Nothing);
    }
    if let Control::Open(user) = event {
        let role = user.map_or(Role::Host, Role::Viewer);
        if panel.available()
            && let Some(scope) = Scope::bind(voice, role)
            && let Some(peer) = peer(voice, &scope.role)
            && (!matches!(scope.role, Role::Host) || panel.target.is_some_and(|t| t.valid()))
        {
            panel.generation += 1;
            panel.session = Some(Session {
                scope,
                peer,
                input: String::new(),
                tx: None,
                exchange: Exchange::Manual,
                status: Status::Setup,
                pin: 0,
                at: None,
                until: Instant::now() + Duration::from_secs(120),
            });
        } else if panel.available() {
            panel.error = true;
        }
        return Task::none();
    }
    let Some(s) = &mut panel.session else {
        return Task::none();
    };
    let host = matches!(s.scope.role, Role::Host);
    let id = panel.generation;
    let send = |s: &Session, p| s.tx.as_ref().is_some_and(|tx| tx.try_send(p).is_ok());
    match event {
        Control::Edit(value)
            if value.len() <= 256
                && matches!(s.status, Status::Setup | Status::Incoming | Status::Active) =>
        {
            s.input = value
        }
        Control::Ask
            if !host && s.status == Status::Setup && pair::direct(app.client.state(), &s.peer) =>
        {
            if let Some(body) = pair::request(s) {
                s.until = Instant::now() + Duration::from_secs(90);
                app.client.send_assistance_dm(s.scope.room.clone(), body);
                return tick(id);
            }
            panel.error = true;
            panel.session = None;
        }
        Control::Start | Control::Respond | Control::Connect
            if matches!(
                (&event, &s.status),
                (Control::Start, Status::Setup)
                    | (Control::Respond, Status::Incoming)
                    | (Control::Connect, Status::Offer)
            ) =>
        {
            let Some(local) = voice.participants.iter().find(|p| p.local) else {
                panel.session = None;
                panel.error = true;
                return Task::none();
            };
            let (streamer, viewer) = if host {
                (&local.id, &s.peer)
            } else {
                (&s.peer, &local.id)
            };
            let binding = format!("yf1/{}/{streamer}/{viewer}", s.scope.room);
            let manual = matches!(s.exchange, Exchange::Manual);
            let code = match &s.exchange {
                Exchange::Manual if host => wire::invite(s.input.trim()).ok(),
                Exchange::Manual => Some(s.input.trim().to_owned()),
                Exchange::Ready(_, code) if !host => Some(code.clone()),
                Exchange::Incoming(_) if host => {
                    let Some((body, code)) = pair::respond(s) else {
                        return Task::none();
                    };
                    panel.relay = s.input.trim().to_owned();
                    app.client.send_assistance_dm(s.scope.room.clone(), body);
                    Some(code)
                }
                _ => None,
            };
            if !manual {
                s.exchange = Exchange::Paired;
            }
            let Some(code) = code else {
                panel.session = None;
                panel.error = true;
                return Task::none();
            };
            s.input.clear();
            s.status = Status::Waiting;
            s.until = Instant::now() + Duration::from_secs(120);
            let (tx, rx) = mpsc::channel(16);
            s.tx = Some(tx);
            let copy = if host && manual {
                iced::clipboard::write(code.clone())
            } else {
                Task::none()
            };
            let events = iced::stream::channel(16, async move |mut ui| {
                use iced::futures::SinkExt;
                let _ = tokio::time::timeout(
                    Duration::from_secs(900),
                    wire::run(code, binding, host, rx, ui.clone()),
                )
                .await;
                let _ = ui.send(Packet::Pulse).await;
            });
            let net = Task::run(events, move |p| {
                if matches!(p, Packet::Pulse) {
                    msg(Control::End(id))
                } else {
                    msg(Control::Received(id, p))
                }
            });
            return Task::batch([
                copy,
                net,
                if manual || host {
                    tick(id)
                } else {
                    Task::none()
                },
            ]);
        }
        Control::Tick(n) if n == id => return tick(id),
        Control::End(n) if n == id => {
            panel.error = true;
            panel.session = None;
        }
        Control::Received(n, p) if n == id => match p {
            Packet::Verified(pin) if s.status == Status::Waiting => {
                s.until = Instant::now() + Duration::from_secs(60);
                s.pin = pin;
                s.status = Status::Confirm;
            }
            Packet::Allow if !host && s.status == Status::Confirm => {
                s.status = Status::Active;
                s.until = Instant::now() + Duration::from_secs(900);
            }
            Packet::Click(..) | Packet::Write(_) if host && s.status == Status::Active => {
                if let Some(t) = panel.target {
                    t.deliver(p)
                }
            }
            _ => panel.session = None,
        },
        Control::Allow if host && s.status == Status::Confirm && send(s, Packet::Allow) => {
            s.status = Status::Active;
            s.until = Instant::now() + Duration::from_secs(900);
        }
        Control::At(at) if !host => s.at = at,
        Control::Click if !host && s.status == Status::Active => {
            if let Some((x, y)) = s.at {
                send(s, Packet::Click(x, y));
            }
        }
        Control::Send
            if !host
                && s.status == Status::Active
                && !s.input.is_empty()
                && s.input.len() <= 120
                && !s.input.chars().any(char::is_control) =>
        {
            if send(s, Packet::Write(s.input.clone())) {
                s.input.clear()
            }
        }
        _ => {}
    }
    Task::none()
}
fn tick(n: u64) -> Task<Message> {
    Task::perform(
        async { tokio::time::sleep(Duration::from_millis(120)).await },
        move |_| msg(Control::Tick(n)),
    )
}

/// The OS owns this separate session. No code, peer ID or credentials
/// are passed to the handler, and no remote packet can start it.
async fn quick_assist() {
    use rfd::{AsyncMessageDialog, MessageButtons, MessageDialogResult, MessageLevel};
    use std::ptr::null;
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let choice = AsyncMessageDialog::new()
        .set_title("Desktop control via Microsoft Quick Assist")
        .set_description(concat!(
            "Quick Assist opens separately. The helper chooses Help someone and shares the code privately. ",
            "The other person must approve screen sharing and then control. Only connect with someone you trust.\n\n",
            "Stop sharing in Quick Assist. Ending your YapFast call or pressing Ctrl+Shift+X will not end the Windows session.\n\n",
            "Open Quick Assist?"
        ))
        .set_level(MessageLevel::Warning)
        .set_buttons(MessageButtons::OkCancel)
        .show().await;
    if choice != MessageDialogResult::Ok {
        return;
    }
    // SAFETY: fixed, nul-terminated URI. No command-line parameters or user input.
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            null(),
            windows_sys::w!("ms-quick-assist:"),
            null(),
            null(),
            SW_SHOWNORMAL,
        ) as isize
    };
    if result <= 32 {
        AsyncMessageDialog::new()
            .set_title("Quick Assist could not open")
            .set_description(
                "Press Ctrl+Win+Q or install Microsoft Quick Assist from the Microsoft Store.",
            )
            .set_level(MessageLevel::Error)
            .show()
            .await;
    }
}

pub(super) fn bar(app: &App) -> Option<Element<'_, Message>> {
    let panel = &app.call.assist;
    let incoming = panel
        .session
        .as_ref()
        .is_some_and(|s| matches!(s.status, Status::Incoming | Status::Offer | Status::Confirm));
    let stop = button(if incoming { "Decline" } else { "Stop" })
        .on_press(msg(Control::Stop))
        .style(button::danger);
    let mut line = row![].spacing(8).align_y(iced::Alignment::Center);
    if panel.error {
        line = line.push(
            text("No session. Share one app with one viewer. Check invitation and relay.")
                .width(Length::Fill),
        );
    } else {
        let s = panel.session.as_ref()?;
        let host = matches!(s.scope.role, Role::Host);
        let input = |hint: &'static str| {
            text_input(hint, &s.input)
                .on_input(|s| msg(Control::Edit(s)))
                .width(Length::Fill)
        };
        line = match s.status {
            Status::Asked => line.push(
                text("Request sent in this DM. Waiting for the streamer…").width(Length::Fill),
            ),
            Status::Incoming => {
                let name = app
                    .client
                    .state()
                    .selected_room()
                    .map(|r| r.name.as_str())
                    .unwrap_or("Viewer");
                line.push(text(format!("{name} requests window control.")))
                    .push(input("Relay domain"))
                    .push(
                        button("Send offer in DM").on_press_maybe(
                            wire::endpoint(s.input.trim())
                                .is_ok()
                                .then(|| msg(Control::Respond)),
                        ),
                    )
            }
            Status::Offer => {
                let Exchange::Ready(server, _) = &s.exchange else {
                    return None;
                };
                line.push(
                    text(format!("Connect to the streamer's relay at {server}?"))
                        .width(Length::Fill),
                )
                .push(button("Connect").on_press(msg(Control::Connect)))
            }
            Status::Setup
                if !host && pair::direct(app.client.state(), &s.peer) && s.input.is_empty() =>
            {
                line.push(button("Send request in DM").on_press(msg(Control::Ask)))
                    .push(input("Or paste a private invite").secure(true))
            }
            Status::Setup => line
                .push(
                    input(if host {
                        "Relay domain or local"
                    } else {
                        "Paste private YapFast invitation"
                    })
                    .secure(!host),
                )
                .push(
                    button(if host {
                        "Copy invite"
                    } else {
                        "Request control"
                    })
                    .on_press(msg(Control::Start)),
                ),
            Status::Waiting => line.push(
                text(if host && matches!(s.exchange, Exchange::Manual) {
                    "Invite copied. Send privately to the only viewer. Waiting…"
                } else {
                    "Connecting to relay…"
                })
                .width(Length::Fill),
            ),
            Status::Confirm if matches!(s.exchange, Exchange::Paired) && host => {
                let name = app
                    .client
                    .state()
                    .selected_room()
                    .map(|r| r.name.as_str())
                    .unwrap_or("Viewer");
                line.push(
                    text(format!(
                        "Allow {name} to click and type in the shared window?"
                    ))
                    .width(Length::Fill),
                )
                .push(button("Allow").on_press(msg(Control::Allow)))
            }
            Status::Confirm if matches!(s.exchange, Exchange::Paired) => {
                line.push(text("Waiting for permission…").width(Length::Fill))
            }
            Status::Confirm if host => {
                let voice = &app.client.state().voice;
                let name = voice
                    .participants
                    .iter()
                    .find(|p| p.id == s.peer)
                    .map_or(s.peer.as_str(), |p| p.user.as_str());
                line.push(text(format!("Ask {name} to read the code. Match {:06}? Allow clicks and text in this window?",s.pin)).width(Length::Fill)).push(button("Allow").on_press(msg(Control::Allow)))
            }
            Status::Confirm => line.push(
                text(format!(
                    "Read {:06} to the streamer. Waiting for approval…",
                    s.pin
                ))
                .width(Length::Fill),
            ),
            Status::Active if host => line.push(
                text("Control active • Focus the shared window • Ctrl+Shift+X to stop")
                    .width(Length::Fill),
            ),
            Status::Active => line
                .push(
                    input("Click the large stream or send text (120 bytes)")
                        .on_submit(msg(Control::Send)),
                )
                .push(button("Send").on_press(msg(Control::Send))),
        };
    }
    if panel.error
        || panel
            .session
            .as_ref()
            .is_some_and(|s| s.status == Status::Setup)
    {
        line = line.push(button("Desktop (Windows)").on_press(msg(Control::Desktop)));
    }
    Some(
        container(line.push(stop))
            .padding(8)
            .width(Length::Fill)
            .style(iced::widget::container::dark)
            .into(),
    )
}
