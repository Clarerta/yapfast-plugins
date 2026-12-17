//! Visible messages in an existing one-to-one call. Never send a session
//! secret to Discord. Each pairing consumes both ephemeral private keys.
use super::{Panel, Role, Scope, Session, Status, peer, wire};
use ring::{
    agreement::{self, EphemeralPrivateKey, X25519},
    rand::SystemRandom,
};
use std::{
    fmt::Write,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use yapfast_core::{application::AppState, chat::ChatMessage, discord};

const ASK: &str = "YapFast: requesting control of your shared window. YF2 ";
const REPLY: &str = "YapFast: window control offer. YF2 ";
pub(super) enum Exchange {
    Manual,
    Asked(EphemeralPrivateKey, String),
    Incoming(String),
    Ready(String, String),
    Paired,
}
fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        write!(s, "{b:02x}").unwrap();
    }
    s
}
fn decode(s: &str) -> Option<[u8; 32]> {
    if s.len() != 64 || !s.is_ascii() {
        return None;
    }
    let mut out = [0; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?
    }
    Some(out)
}
fn keys() -> Option<(EphemeralPrivateKey, String)> {
    let key = EphemeralPrivateKey::generate(&X25519, &SystemRandom::new()).ok()?;
    let public = hex(key.compute_public_key().ok()?.as_ref());
    Some((key, public))
}
fn agree(key: EphemeralPrivateKey, public: &str, server: &str) -> Option<String> {
    let other = agreement::UnparsedPublicKey::new(&X25519, decode(public)?);
    agreement::agree_ephemeral(key, &other, |secret| {
        format!("yf1:{server}:{}", hex(secret))
    })
    .ok()
}
pub(super) fn direct(state: &AppState, user: &str) -> bool {
    state.selected_room().is_some_and(|room| {
        room.direct
            && !room.request
            && !room.read_only
            && !room.locked
            && Some(&room.id) == state.voice.room.as_ref()
            && room.person.as_deref() == Some(user)
            && state.voice.participants.len() == 2
            && state
                .voice
                .participants
                .iter()
                .any(|p| !p.local && p.id == user)
    })
}
fn valid(m: &ChatMessage, user: &str, now: u64) -> bool {
    !m.own
        && !m.deleted
        && !m.edited
        && !m.forwarded
        && !m.blocked
        && !m.ignored
        && !m.bot
        && m.application_id.is_none()
        && discord::sender_user(&m.sender) == Some(user)
        && m.timestamp <= now.saturating_add(5)
        && now.saturating_sub(m.timestamp) <= 90
}
fn answer<'a>(body: &'a str, request: &str) -> Option<(&'a str, &'a str)> {
    let (id, rest) = body.strip_prefix(REPLY)?.split_once(' ')?;
    let (key, server) = rest.split_once(' ')?;
    if id != request || decode(key).is_none() || wire::endpoint(server).is_err() {
        return None;
    }
    Some((key, server))
}
pub(super) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
pub(super) fn scan(panel: &mut Panel, state: &AppState) {
    if panel.error || panel.last_list.as_ptr() == std::sync::Arc::as_ptr(&state.messages) {
        return;
    }
    panel.last_list = std::sync::Arc::downgrade(&state.messages);
    let now = now();
    let Some(user) = state.selected_room().and_then(|r| r.person.as_deref()) else {
        return;
    };
    if !direct(state, user) {
        return;
    }
    let candidates = state
        .messages
        .iter()
        .rev()
        .take(12)
        .filter(|m| valid(m, user, now));
    if let Some(s) = &mut panel.session {
        if let Exchange::Asked(_, request) = &s.exchange
            && s.peer == user
            && let Some((public, server)) =
                candidates.filter_map(|m| answer(&m.body, request)).next()
            && let Exchange::Asked(key, _) = std::mem::replace(&mut s.exchange, Exchange::Manual)
            && let Some(code) = agree(key, public, server)
        {
            s.exchange = Exchange::Ready(server.to_owned(), code);
            s.status = Status::Offer;
        }
        return;
    }
    if !panel.target.is_some_and(|t| t.valid())
        || peer(&state.voice, &Role::Host).as_deref() != Some(user)
    {
        return;
    }
    let Some(scope) = Scope::bind(&state.voice, Role::Host) else {
        return;
    };
    let Some((id, public)) = candidates
        .filter_map(|m| {
            let id = m.item.strip_prefix("d:")?.parse::<u64>().ok()?;
            let public = m.body.strip_prefix(ASK)?;
            decode(public)?;
            (id > panel.seen && m.timestamp >= panel.share_started).then_some((id, public))
        })
        .next()
    else {
        return;
    };
    panel.seen = id;
    panel.generation += 1;
    panel.session = Some(Session {
        scope,
        peer: user.into(),
        input: panel.relay.clone(),
        tx: None,
        status: Status::Incoming,
        exchange: Exchange::Incoming(public.to_owned()),
        pin: 0,
        at: None,
        until: Instant::now() + Duration::from_secs(90),
    });
}
pub(super) fn request(s: &mut Session) -> Option<String> {
    let (key, public) = keys()?;
    let body = format!("{ASK}{public}");
    s.exchange = Exchange::Asked(key, public);
    s.status = Status::Asked;
    Some(body)
}
pub(super) fn respond(s: &mut Session) -> Option<(String, String)> {
    let Exchange::Incoming(request) = &s.exchange else {
        return None;
    };
    let server = s.input.trim();
    wire::endpoint(server).ok()?;
    let (key, public) = keys()?;
    let code = agree(key, request, server)?;
    Some((format!("{REPLY}{request} {public} {server}"), code))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exchange_binds_the_answer_to_the_request() {
        let (a, ap) = keys().unwrap();
        let (b, bp) = keys().unwrap();
        let msg = format!("{REPLY}{ap} {bp} local");
        assert_eq!(answer(&msg, &ap), Some((bp.as_str(), "local")));
        assert!(answer(&msg, &bp).is_none());
        assert!(answer(&format!("{msg} extra"), &ap).is_none());
        let code = agree(a, &bp, "local").unwrap();
        assert_eq!(Some(code.clone()), agree(b, &ap, "local"));
        assert!(!msg.contains(&code[10..]));
    }
    #[test]
    fn ignores_untrusted_and_old_requests() {
        let mut m = ChatMessage {
            sender: "discord:43".into(),
            timestamp: 100,
            ..Default::default()
        };
        assert!(valid(&m, "43", 101));
        assert!(!valid(&m, "44", 101));
        assert!(!valid(&m, "43", 200));
        assert!(!valid(&m, "43", 50));
        m.forwarded = true;
        assert!(!valid(&m, "43", 101));
        m.forwarded = false;
        m.edited = true;
        assert!(!valid(&m, "43", 101));
    }
}
