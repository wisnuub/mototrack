use crate::{App, attest, auth, meetups, now_ms, rides};
use axum::{
    extract::{
        State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    response::Response,
};
use base64::{Engine, prelude::BASE64_STANDARD as B64};
use futures_util::{SinkExt, StreamExt};
use moto_shared::{
    geo::valid_latlng,
    ws::{ClientKind, ClientMsg, ServerMsg, VOICE_MAX_UP, VOICE_UP_HEADER},
};
use rand::Rng;
use std::time::{Duration, Instant};
use tokio::{sync::mpsc, time::timeout};
use uuid::Uuid;

pub async fn upgrade(State(app): State<App>, ws: WebSocketUpgrade) -> Response {
    ws.max_message_size(16 * 1024)
        .on_upgrade(move |s| async move {
            if let Err(e) = serve(app, s).await {
                tracing::debug!("ws: {e:#}");
            }
        })
}

fn encode(m: &ServerMsg) -> Message {
    Message::Text(serde_json::to_string(m).expect("serializable").into())
}

struct Peer {
    user: Uuid,
    name: String,
    trusted: bool,
    /// The app's background service, not a screen.
    device: bool,
}

async fn authenticate(app: &App, ws: &mut WebSocket) -> anyhow::Result<Option<Peer>> {
    let nonce = hex::encode(rand::rng().random::<[u8; 16]>());
    ws.send(encode(&ServerMsg::Hello {
        nonce: nonce.clone(),
    }))
    .await?;
    let first = timeout(Duration::from_secs(15), ws.recv()).await?;
    let Some(Ok(Message::Text(t))) = first else {
        return Ok(None);
    };
    let Ok(ClientMsg::Auth {
        token,
        kind,
        device,
        sig,
    }) = serde_json::from_str(&t)
    else {
        return Ok(None);
    };
    let Some(user) = auth::user_for_token(app, &token).await? else {
        return Ok(None);
    };
    let mut trusted = false;
    if kind == ClientKind::Device
        && let (Some(d), Some(sig)) = (device, sig)
        && let Some(d) = rides::device(app, user, d).await?
        && let Ok(sig) = B64.decode(sig)
    {
        trusted = d.trusted && attest::verify_signature(&d.key, nonce.as_bytes(), &sig);
    }
    let name = auth::load_me(app, user)
        .await
        .map_err(|_| anyhow::anyhow!("no profile"))?
        .name;
    Ok(Some(Peer {
        user,
        name,
        trusted,
        device: kind == ClientKind::Device,
    }))
}

/// Allows short bursts, then a steady rate.
struct Bucket {
    tokens: f64,
    rate: f64,
    max: f64,
    at: Instant,
}

impl Bucket {
    fn new(rate: f64, max: f64) -> Self {
        Self {
            tokens: max,
            rate,
            max,
            at: Instant::now(),
        }
    }
    fn take(&mut self) -> bool {
        let now = Instant::now();
        self.tokens = (self.tokens + (now - self.at).as_secs_f64() * self.rate).min(self.max);
        self.at = now;
        let ok = self.tokens >= 1.0;
        if ok {
            self.tokens -= 1.0;
        }
        ok
    }
}

async fn serve(app: App, mut ws: WebSocket) -> anyhow::Result<()> {
    let Some(peer) = authenticate(&app, &mut ws).await? else {
        ws.send(encode(&ServerMsg::AuthFailed)).await?;
        return Ok(());
    };
    let (mut out, mut inp) = ws.split();
    out.send(encode(&ServerMsg::Ready { user: peer.user }))
        .await?;

    // About five seconds of audio. Beyond that a slow phone skips ahead.
    let (tx, mut rx) = mpsc::channel::<Message>(256);
    // Weak, so that the hub dropping its sender ends the writer.
    let pong = tx.downgrade();
    let id = app.hub.connect(peer.user, tx);
    app.hub.send_rooms(peer.user);

    let writer = async move {
        while let Some(m) = rx.recv().await {
            // A dead mobile link must not hold the connection for minutes.
            match timeout(Duration::from_secs(20), out.send(m)).await {
                Ok(Ok(())) => {}
                _ => break,
            }
        }
        let _ = out.close().await;
    };
    let (mut control, mut voice) = (Bucket::new(10.0, 40.0), Bucket::new(55.0, 100.0));
    let reader = async {
        // Clients ping every 20 s.
        while let Ok(Some(Ok(m))) = timeout(Duration::from_secs(70), inp.next()).await {
            let t = match m {
                Message::Binary(b) => {
                    if b.len() > VOICE_UP_HEADER && b.len() <= VOICE_MAX_UP && voice.take() {
                        app.hub.voice_frame(id, &b);
                    }
                    continue;
                }
                Message::Text(t) => t,
                Message::Close(_) => break,
                _ => continue,
            };
            if !control.take() {
                continue;
            }
            match serde_json::from_str::<ClientMsg>(&t) {
                Ok(ClientMsg::Pos(p)) if valid_latlng(p.lat, p.lng) => {
                    if app.hub.heard(peer.user, now_ms()) {
                        meetups::back(&app, peer.user);
                    }
                    if app
                        .hub
                        .update_pos(peer.user, p.clone(), peer.trusted, now_ms())
                    {
                        meetups::check(&app, peer.user, &p);
                    }
                }
                Ok(ClientMsg::Hide) => app.hub.hide(peer.user),
                Ok(ClientMsg::VoiceJoin { group }) => {
                    app.hub.voice_join(id, group, peer.name.clone());
                }
                Ok(ClientMsg::VoiceLeave) => app.hub.voice_leave(id),
                Ok(ClientMsg::VoiceMute { muted }) => app.hub.voice_mute(id, muted),
                Ok(ClientMsg::Ping) => {
                    // A riding phone in a tunnel has no fix but still pings.
                    if peer.device && app.hub.heard(peer.user, now_ms()) {
                        meetups::back(&app, peer.user);
                    }
                    if let Some(tx) = pong.upgrade() {
                        let _ = tx.try_send(encode(&ServerMsg::Pong));
                    }
                }
                Ok(ClientMsg::Pos(_) | ClientMsg::Auth { .. }) | Err(_) => {}
            }
        }
    };
    tokio::select! { _ = writer => {}, _ = reader => {} }
    app.hub.close(id);
    Ok(())
}
