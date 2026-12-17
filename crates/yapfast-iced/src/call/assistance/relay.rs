use iced::futures::{FutureExt, SinkExt, StreamExt, future::select};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{Semaphore, oneshot},
    time::timeout,
};
use tokio_tungstenite::{
    WebSocketStream, accept_async_with_config,
    tungstenite::{Message, protocol::WebSocketConfig},
};
type Ws = WebSocketStream<TcpStream>;
type Rooms = Arc<Mutex<HashMap<Vec<u8>, (u8, oneshot::Sender<Ws>)>>>;
async fn forward(
    mut read: iced::futures::stream::SplitStream<Ws>,
    mut write: iced::futures::stream::SplitSink<Ws, Message>,
) {
    while let Some(Ok(Message::Binary(data))) = read.next().await {
        if data.len() > 512 || write.send(Message::Binary(data)).await.is_err() {
            break;
        }
    }
}
async fn handoff(s: TcpStream, rooms: Rooms) -> anyhow::Result<()> {
    let (socket, id, role) = timeout(Duration::from_secs(8), async {
        let config = WebSocketConfig::default()
            .max_message_size(Some(512))
            .max_frame_size(Some(512));
        let mut ws = accept_async_with_config(s, Some(config)).await.ok()?;
        let Message::Binary(b) = ws.next().await?.ok()? else {
            return None;
        };
        (b.len() == 33 && b[0] < 2).then(|| (ws, b[1..].to_vec(), b[0]))
    })
    .await?
    .ok_or_else(|| anyhow::anyhow!("invalid hello"))?;
    let (tx, rx) = oneshot::channel();
    {
        let mut map = rooms.lock().unwrap();
        if let Some((other, _)) = map.get(&id) {
            if *other != role {
                let _ = map.remove(&id).unwrap().1.send(socket);
            }
            return Ok(());
        }
        map.insert(id.clone(), (role, tx));
    }
    let Ok(Ok(peer)) = timeout(Duration::from_secs(90), rx).await else {
        rooms.lock().unwrap().remove(&id);
        return Ok(());
    };
    socket.get_ref().set_nodelay(true)?;
    peer.get_ref().set_nodelay(true)?;
    let (a, b) = socket.split();
    let (c, d) = peer.split();
    let _ = timeout(
        Duration::from_secs(900),
        select(forward(b, c).boxed(), forward(d, a).boxed()),
    )
    .await;
    Ok(())
}
#[cfg(not(test))]
pub async fn run() -> anyhow::Result<()> {
    let server = TcpListener::bind("127.0.0.1:38765").await?;
    println!("YapFast assistance relay on 127.0.0.1:38765. Ctrl+C to stop.");
    serve(server).await
}

pub async fn serve(server: TcpListener) -> anyhow::Result<()> {
    let slots = Arc::new(Semaphore::new(32));
    let rooms = Rooms::default();
    loop {
        let (s, _) = server.accept().await?;
        let Ok(permit) = slots.clone().try_acquire_owned() else {
            continue;
        };
        let rooms = rooms.clone();
        tokio::spawn(async move {
            let _permit = permit;
            let _ = handoff(s, rooms).await;
        });
    }
}
