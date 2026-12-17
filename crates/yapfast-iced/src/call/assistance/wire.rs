use super::Packet;
use anyhow::{Context, Result, ensure};
use iced::futures::{SinkExt, StreamExt, channel::mpsc::Sender};
use ring::{
    aead::{self, Aad, LessSafeKey, Nonce, UnboundKey},
    digest::{SHA256, digest},
    rand::{SecureRandom, SystemRandom},
};
use rustls_platform_verifier::ConfigVerifierExt;
use std::{sync::Arc, time::Duration};
use tokio::{sync::mpsc::Receiver, time::timeout};
use tokio_tungstenite::{
    Connector, connect_async_tls_with_config,
    tungstenite::{Message, protocol::WebSocketConfig},
};

pub(super) fn invite(server: &str) -> Result<String> {
    endpoint(server)?;
    let mut key = [0u8; 32];
    SystemRandom::new()
        .fill(&mut key)
        .map_err(|_| anyhow::anyhow!("random"))?;
    use std::fmt::Write;
    let mut s = format!("yf1:{server}:");
    for b in key {
        write!(s, "{b:02x}")?
    }
    Ok(s)
}
pub(super) fn endpoint(server: &str) -> Result<String> {
    #[cfg(test)]
    if let Some(port) = server.strip_prefix("test-") {
        return Ok(format!("ws://127.0.0.1:{}/", port.parse::<u16>()?));
    }
    if server == "local" {
        return Ok("ws://127.0.0.1:38765/".into());
    }
    ensure!(
        server.len() < 128
            && server
                .split('.')
                .all(|x| !x.is_empty() && x.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-'))
            && server.contains('.')
    );
    Ok(format!("wss://{server}/"))
}
struct BoxKey {
    key: LessSafeKey,
    number: u64,
    role: u8,
}
impl BoxKey {
    fn new(secret: &[u8], role: u8) -> Self {
        Self {
            key: LessSafeKey::new(
                UnboundKey::new(&aead::CHACHA20_POLY1305, secret).expect("32 bytes"),
            ),
            number: 0,
            role,
        }
    }
    fn nonce(&mut self) -> Nonce {
        let mut bytes = [0; 12];
        bytes[0] = self.role;
        bytes[4..].copy_from_slice(&self.number.to_be_bytes());
        self.number += 1;
        Nonce::assume_unique_for_key(bytes)
    }
    fn seal(&mut self, p: &Packet) -> Result<Message> {
        let mut data = serde_json::to_vec(p)?;
        let nonce = self.nonce();
        self.key
            .seal_in_place_append_tag(nonce, Aad::empty(), &mut data)
            .map_err(|_| anyhow::anyhow!("seal"))?;
        Ok(Message::Binary(data.into()))
    }
    fn open(&mut self, b: &[u8]) -> Result<Packet> {
        let mut data = b.to_vec();
        let nonce = self.nonce();
        let clear = self
            .key
            .open_in_place(nonce, Aad::empty(), &mut data)
            .map_err(|_| anyhow::anyhow!("authentication"))?;
        Ok(serde_json::from_slice(clear)?)
    }
}
pub(super) async fn run(
    code: String,
    binding: String,
    host: bool,
    mut commands: Receiver<Packet>,
    mut ui: Sender<Packet>,
) -> Result<()> {
    let (name, secret) = code
        .strip_prefix("yf1:")
        .and_then(|s| s.split_once(':'))
        .context("invite")?;
    ensure!(secret.len() == 64 && secret.bytes().all(|c| c.is_ascii_hexdigit()));
    let mut key = [0; 32];
    for (i, b) in key.iter_mut().enumerate() {
        *b = u8::from_str_radix(&secret[i * 2..i * 2 + 2], 16)?
    }
    let role = u8::from(!host);
    let mut hello = vec![role];
    hello.extend_from_slice(digest(&SHA256, &key).as_ref());
    let connector = Connector::Rustls(Arc::new(rustls::ClientConfig::with_platform_verifier()?));
    let cfg = WebSocketConfig::default()
        .max_message_size(Some(512))
        .max_frame_size(Some(512));
    let (mut ws, _) = timeout(
        Duration::from_secs(10),
        connect_async_tls_with_config(endpoint(name)?, Some(cfg), true, Some(connector)),
    )
    .await??;
    ws.send(Message::Binary(hello.into())).await?;
    // Independent challenges prevent replay, including when a pasted invitation is reused.
    let mut ours = [0; 32];
    SystemRandom::new()
        .fill(&mut ours)
        .map_err(|_| anyhow::anyhow!("random"))?;
    ws.send(Message::Binary(ours.to_vec().into())).await?;
    let Message::Binary(theirs) = timeout(Duration::from_secs(95), ws.next())
        .await?
        .context("closed")??
    else {
        anyhow::bail!("challenge")
    };
    ensure!(theirs.len() == 32);
    let mut context = binding.into_bytes();
    if host {
        context.extend(ours);
        context.extend_from_slice(&theirs)
    } else {
        context.extend_from_slice(&theirs);
        context.extend(ours)
    }
    let session = ring::hmac::sign(
        &ring::hmac::Key::new(ring::hmac::HMAC_SHA256, &key),
        &context,
    );
    let mut tx = BoxKey::new(session.as_ref(), role);
    let mut rx = BoxKey::new(session.as_ref(), 1 - role);
    ws.send(tx.seal(&Packet::Hello)?).await?;
    let Message::Binary(proof) = timeout(Duration::from_secs(5), ws.next())
        .await?
        .context("closed")??
    else {
        anyhow::bail!("proof")
    };
    ensure!(matches!(rx.open(&proof)?, Packet::Hello));
    let digest = ring::hmac::sign(
        &ring::hmac::Key::new(ring::hmac::HMAC_SHA256, session.as_ref()),
        b"verify",
    );
    let pin = u32::from_be_bytes(digest.as_ref()[..4].try_into().unwrap()) % 1000000;
    ui.send(Packet::Verified(pin)).await?;
    let mut heart = tokio::time::interval(Duration::from_secs(2));
    let mut last = tokio::time::Instant::now();
    let mut granted = false;
    loop {
        let out = tokio::select! {
            cmd = commands.recv() => cmd.context("stopped")?,
            _ = heart.tick() => {
                ensure!(last.elapsed() < Duration::from_secs(8));
                Packet::Pulse
            }
            received = ws.next() => {
                let Message::Binary(data) = received.context("closed")?? else {
                    anyhow::bail!("closed")
                };
                let packet = rx.open(&data)?;
                last = tokio::time::Instant::now();
                match packet {
                    Packet::Pulse => {},
                    Packet::Allow if !host && !granted => {
                        granted = true;
                        ui.send(packet).await?;
                    },
                    Packet::Click(..) | Packet::Write(_) if host && granted => ui.send(packet).await?,
                    _ => anyhow::bail!("unexpected packet")
                }
                continue
            }
        };
        match out {
            Packet::Allow if host && !granted => granted = true,
            Packet::Click(..) | Packet::Write(_) if !host && granted => {}
            Packet::Pulse => {}
            _ => anyhow::bail!("no permission"),
        }
        timeout(Duration::from_secs(3), ws.send(tx.seal(&out)?)).await??;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn two_clients_require_permission_and_disconnect() {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = format!("test-{}", listener.local_addr().unwrap().port());
        let relay = tokio::spawn(super::super::relay::serve(listener));
        timeout(Duration::from_secs(8), async {
            for allow in [false, true] {
                let code = invite(&server).unwrap();
                let (host, hr) = tokio::sync::mpsc::channel(8);
                let (viewer, vr) = tokio::sync::mpsc::channel(8);
                let (hu, mut he) = iced::futures::channel::mpsc::channel(8);
                let (vu, mut ve) = iced::futures::channel::mpsc::channel(8);
                let h = tokio::spawn(run(code.clone(), "room/host/viewer".into(), true, hr, hu));
                let v = tokio::spawn(run(code, "room/host/viewer".into(), false, vr, vu));
                let Some(Packet::Verified(a)) = he.next().await else {
                    panic!("host handshake")
                };
                let Some(Packet::Verified(b)) = ve.next().await else {
                    panic!("viewer handshake")
                };
                assert_eq!(a, b);
                if allow {
                    host.send(Packet::Allow).await.unwrap();
                    assert!(matches!(ve.next().await, Some(Packet::Allow)));
                }
                viewer.send(Packet::Click(300, 120)).await.unwrap();
                if allow {
                    assert!(matches!(he.next().await, Some(Packet::Click(300, 120))));
                    viewer.send(Packet::Write("hello".into())).await.unwrap();
                    assert!(matches!(he.next().await,Some(Packet::Write(s)) if s=="hello"));
                }
                drop(viewer);
                assert!(he.next().await.is_none());
                let _ = v.await.unwrap();
                let _ = h.await.unwrap();
            }
        })
        .await
        .unwrap();
        relay.abort();
    }
    #[test]
    fn rejects_replay_and_wrong_direction() {
        let mut a = BoxKey::new(&[8; 32], 0);
        let mut b = BoxKey::new(&[8; 32], 0);
        let packet = a.seal(&Packet::Allow).unwrap().into_data();
        assert!(BoxKey::new(&[8; 32], 1).open(&packet).is_err());
        assert!(matches!(b.open(&packet), Ok(Packet::Allow)));
        assert!(b.open(&packet).is_err());
        assert!(invite("unsafe.com/path").is_err());
    }
}
