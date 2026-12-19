//! App-wide state and the realtime connection.

use crate::{
    api::{self, Failure},
    fmt, map, native,
    planner::{Draft, Routed, Slot},
    weather::Local,
};
use futures::{SinkExt, StreamExt, channel::mpsc, select};
use gloo_net::websocket::{Message, futures::WebSocket};
use gloo_storage::{LocalStorage, Storage};
use gloo_timers::future::TimeoutFuture;
use leptos::prelude::*;
use moto_shared::{api::*, route::Trip, ws::*};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;
use wasm_bindgen_futures::spawn_local;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Map,
    Chat,
    Garage,
    /// Events and the Hall of Fame.
    Community,
    Me,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Sheet {
    Groups,
    NewGroup,
    JoinGroup,
    GroupSettings,
    /// The destination or route the group shares.
    Goal,
    /// A spot held on the map.
    Point(f64, f64),
    /// Search for a place to put into the planner.
    Pick(Slot),
    Weather,
    Intercom,
    Event(Uuid),
    /// A new event, maybe at a spot held on the map. True for road news.
    NewEvent(Option<Place>, bool),
    /// What others may see of a rider.
    Rider(Uuid),
    /// A place where riders speed.
    Spot(f64, f64),
    /// Where the group meets, maybe a spot held on the map.
    Meetup(Option<Place>),
}

/// All fields are signals, so the store itself is freely copyable.
#[derive(Clone, Copy)]
pub struct Store {
    pub me: RwSignal<Option<Me>>,
    /// False until the stored session was checked.
    pub booted: RwSignal<bool>,
    pub groups: RwSignal<Vec<Group>>,
    pub current: RwSignal<Option<Uuid>>,
    pub tab: RwSignal<Tab>,
    pub sheet: RwSignal<Option<Sheet>>,
    pub chat: RwSignal<HashMap<Uuid, Vec<ChatMessage>>>,
    pub rooms: RwSignal<HashMap<Uuid, Vec<VoicePeer>>>,
    pub phone: RwSignal<native::Phone>,
    pub online: RwSignal<bool>,
    pub track: RwSignal<Option<RideTrack>>,
    /// Where closing the ride on the map goes back to.
    pub track_return: RwSignal<Option<Tab>>,
    /// Height of the map panel: 0 pill, 1 half, 2 full.
    pub stop: RwSignal<u8>,
    /// The panel is a pill right now, also halfway through a drag.
    pub peek: RwSignal<bool>,
    /// The route being planned and its result.
    pub draft: RwSignal<Option<Draft>>,
    pub route: RwSignal<Option<Routed>>,
    /// The route being followed.
    pub trip: RwSignal<Option<Trip>>,
    /// Where this device was when last asked, and when that was.
    pub spot: RwSignal<Option<(i64, LivePos)>>,
    pub weather: RwSignal<Option<Local>>,
    /// Popular roads on the map.
    pub roads: RwSignal<bool>,
    /// Events in the map's view.
    pub events: RwSignal<Vec<Event>>,
    /// Bumped when events changed, so lists and the map fetch again.
    pub event_rev: RwSignal<u32>,
    pub toasts: RwSignal<Vec<(u32, String)>>,
    /// Riding members whose phone went quiet: shown greyed out.
    pub quiet: RwSignal<HashSet<Uuid>>,
    /// The current group's ride log of today, newest first.
    pub today: RwSignal<Vec<RideLogEntry>>,
    /// Advances every few seconds so "2 mnt lalu" stays right.
    pub now: RwSignal<i64>,
    /// None follows the system.
    pub theme: RwSignal<Option<String>>,
    pub out: StoredValue<Option<mpsc::UnboundedSender<Message>>>,
}

pub fn store() -> Store {
    expect_context()
}

impl Store {
    pub fn new() -> Self {
        Self {
            me: RwSignal::new(None),
            booted: RwSignal::new(false),
            groups: RwSignal::new(vec![]),
            current: RwSignal::new(LocalStorage::get("moto.group").ok()),
            tab: RwSignal::new(Tab::Map),
            sheet: RwSignal::new(None),
            chat: RwSignal::default(),
            rooms: RwSignal::default(),
            phone: RwSignal::default(),
            online: RwSignal::new(true),
            track: RwSignal::new(None),
            track_return: RwSignal::new(None),
            stop: RwSignal::new(1),
            peek: RwSignal::new(false),
            draft: RwSignal::new(None),
            route: RwSignal::new(None),
            trip: RwSignal::new(None),
            spot: RwSignal::new(None),
            weather: RwSignal::new(None),
            roads: RwSignal::new(false),
            events: RwSignal::new(vec![]),
            event_rev: RwSignal::new(0),
            toasts: RwSignal::new(vec![]),
            quiet: RwSignal::default(),
            today: RwSignal::default(),
            now: RwSignal::new(fmt::now()),
            theme: RwSignal::new(LocalStorage::get("moto.theme").ok()),
            out: StoredValue::new(None),
        }
    }

    pub fn boot(self) {
        native::init(self);
        crate::ride_day::init(self);
        set_interval(
            move || self.now.set(fmt::now()),
            std::time::Duration::from_secs(5),
        );
        spawn_local(async move {
            if api::token().is_some() {
                loop {
                    match api::get::<Me>("/me").await {
                        Ok(me) => {
                            self.enter(me);
                            break;
                        }
                        Err(Failure { status: 401, .. }) => {
                            self.leave();
                            break;
                        }
                        // No signal yet: keep the session and try again.
                        Err(_) => {
                            self.online.set(false);
                            TimeoutFuture::new(3_000).await;
                        }
                    }
                }
            }
            self.booted.set(true);
        });
    }

    pub fn signed_in(self, s: Session) {
        api::set_token(Some(&s.token));
        self.enter(s.user);
    }

    fn enter(self, me: Me) {
        let token = api::token().unwrap_or_default();
        native::session(Some(&token));
        self.me.set(Some(me));
        spawn_local(self.live(token));
    }

    /// Forgets everything about the account on this device.
    pub fn leave(self) {
        if self.phone.with_untracked(|p| p.voice.is_some()) {
            native::voice_leave(self);
        }
        if self.phone.with_untracked(|p| p.sharing) {
            native::share(self, false);
        }
        crate::nav::stop(self);
        native::session(None);
        api::set_token(None);
        self.out.set_value(None);
        self.me.set(None);
        self.groups.set(vec![]);
        self.chat.set(HashMap::new());
        self.rooms.set(HashMap::new());
        self.track.set(None);
        self.draft.set(None);
        self.route.set(None);
        self.spot.set(None);
        self.stop.set(1);
        self.sheet.set(None);
        self.tab.set(Tab::Map);
        self.select(None);
        map::riders("[]");
    }

    pub fn toast(self, text: impl Into<String>) {
        let text = text.into();
        let id = js_sys::Math::random().to_bits() as u32;
        self.toasts.update(|t| {
            t.retain(|(_, x)| *x != text);
            t.push((id, text));
        });
        set_timeout(
            move || self.toasts.update(|t| t.retain(|x| x.0 != id)),
            std::time::Duration::from_secs(5),
        );
    }

    /// Shows the failure; an expired session goes back to the sign-in page.
    pub fn failed(self, e: Failure) {
        if e.status == 401 && self.me.with_untracked(Option::is_some) {
            self.leave();
        }
        self.toast(e.text);
    }

    pub fn my_id(self) -> Uuid {
        self.me
            .with(|m| m.as_ref().map(|m| m.id).unwrap_or_default())
    }

    /// My position as far as this device knows: its own GPS, then what my other
    /// device shares, then the last time it was asked for.
    pub fn at(self) -> Option<(f64, f64)> {
        if let Some(p) = self.phone.with(|p| p.here.as_ref().map(|h| (h.lat, h.lng))) {
            return Some(p);
        }
        let (me, now) = (self.my_id(), self.now.get());
        let shared = self.groups.with(|g| {
            let m = g.iter().flat_map(|g| &g.members).find(|m| m.id == me)?;
            let l = m.last.as_ref().filter(|l| now - l.at < 600_000)?;
            Some((l.pos.lat, l.pos.lng))
        });
        shared.or_else(|| self.recent_spot().map(|p| (p.lat, p.lng)))
    }

    pub fn recent_spot(self) -> Option<LivePos> {
        let now = self.now.get();
        self.spot
            .get()
            .filter(|(at, _)| now - at < 600_000)
            .map(|s| s.1)
    }

    // ---- Groups ----

    pub fn select(self, id: Option<Uuid>) {
        if self.current.get_untracked() == id {
            return;
        }
        match id {
            Some(id) => LocalStorage::set("moto.group", id).unwrap_or_default(),
            None => LocalStorage::delete("moto.group"),
        }
        map::reset();
        self.current.set(id);
    }

    pub fn group(self) -> Option<Group> {
        let id = self.current.get()?;
        self.groups.with(|g| g.iter().find(|g| g.id == id).cloned())
    }

    pub fn put_group(self, g: Group) {
        self.groups
            .update(|all| match all.iter_mut().find(|x| x.id == g.id) {
                Some(x) => *x = g,
                None => all.push(g),
            });
    }

    pub async fn load_groups(self) {
        match api::get::<Vec<Group>>("/groups").await {
            Ok(g) => {
                let cur = self.current.get_untracked();
                if !g.iter().any(|x| Some(x.id) == cur) {
                    self.select(g.first().map(|x| x.id));
                }
                if self.groups.get_untracked() != g {
                    self.groups.set(g);
                }
            }
            Err(e) if e.status == 401 => self.failed(e),
            Err(_) => {}
        }
    }

    pub async fn load_chat(self, group: Uuid) {
        match api::get::<Vec<ChatMessage>>(&format!("/groups/{group}/messages")).await {
            Ok(m) => self.chat.update(|c| {
                c.insert(group, m);
            }),
            Err(e) => self.failed(e),
        }
    }

    pub fn mark_read(self, group: Uuid) {
        let unread = self
            .groups
            .with_untracked(|g| g.iter().any(|g| g.id == group && g.unread > 0));
        if !unread {
            return;
        }
        self.groups.update(|all| {
            all.iter_mut()
                .filter(|g| g.id == group)
                .for_each(|g| g.unread = 0)
        });
        spawn_local(async move {
            let _ = api::post::<()>(&format!("/groups/{group}/read"), &()).await;
        });
    }

    fn member(self, group: Option<Uuid>, user: Uuid, f: impl Fn(&mut Member)) {
        self.groups.update(|all| {
            all.iter_mut()
                .filter(|g| group.is_none_or(|id| id == g.id))
                .flat_map(|g| g.members.iter_mut())
                .filter(|m| m.id == user)
                .for_each(f)
        });
    }

    // ---- Realtime ----

    pub fn send(self, m: &ClientMsg) {
        self.push(Message::Text(
            serde_json::to_string(m).expect("serializable"),
        ));
    }
    pub fn send_voice(self, frame: Vec<u8>) {
        self.push(Message::Bytes(frame));
    }
    fn push(self, m: Message) {
        self.out.with_value(|o| {
            if let Some(tx) = o {
                let _ = tx.unbounded_send(m);
            }
        });
    }

    /// Runs until the session ends, reconnecting whenever the link drops.
    async fn live(self, token: String) {
        let loc = window().location();
        let scheme = if loc.protocol().is_ok_and(|p| p == "https:") {
            "wss"
        } else {
            "ws"
        };
        let url = format!("{scheme}://{}/ws", loc.host().unwrap_or_default());
        let mut wait = 1_000;
        while api::token().as_deref() == Some(&token) {
            self.load_groups().await;
            if let Ok(ws) = WebSocket::open(&url)
                && self.connection(ws, &token).await
            {
                wait = 1_000;
            }
            self.online.set(false);
            self.out.set_value(None);
            TimeoutFuture::new(wait).await;
            wait = (wait * 2).min(15_000);
        }
    }

    /// Returns whether the connection got as far as signing in.
    async fn connection(self, ws: WebSocket, token: &str) -> bool {
        let (mut sink, stream) = ws.split();
        let mut stream = stream.fuse();
        let (tx, mut rx) = mpsc::unbounded();
        let auth = ClientMsg::Auth {
            token: token.into(),
            kind: ClientKind::Ui,
            device: None,
            sig: None,
        };
        if sink
            .send(Message::Text(serde_json::to_string(&auth).unwrap()))
            .await
            .is_err()
        {
            return false;
        }
        let mut ready = false;
        let mut ping = gloo_timers::future::IntervalStream::new(20_000).fuse();
        // Two missed pongs mean the link is dead even if the browser disagrees.
        let mut silent = 0;
        loop {
            select! {
                m = stream.next() => match m {
                    Some(Ok(Message::Text(t))) => {
                        silent = 0;
                        match serde_json::from_str::<ServerMsg>(&t) {
                            Ok(ServerMsg::Ready { .. }) => {
                                ready = true;
                                self.out.set_value(Some(tx.clone()));
                                self.online.set(true);
                                self.resume();
                            }
                            Ok(ServerMsg::AuthFailed) => {
                                self.leave();
                                return false;
                            }
                            Ok(m) => self.receive(m),
                            Err(_) => {}
                        }
                    }
                    Some(Ok(Message::Bytes(b))) => native::voice_receive(&b),
                    _ => return ready,
                },
                m = rx.next() => if let Some(m) = m && sink.send(m).await.is_err() { return ready },
                _ = ping.next() => {
                    silent += 1;
                    let p = Message::Text(serde_json::to_string(&ClientMsg::Ping).unwrap());
                    if silent > 2 || api::token().as_deref() != Some(token) || sink.send(p).await.is_err() {
                        return ready;
                    }
                }
            }
        }
    }

    /// After a reconnect the server has forgotten this socket's voice room.
    fn resume(self) {
        self.rooms.set(HashMap::new());
        if let Some(g) = self.current.get_untracked()
            && self.chat.with_untracked(|c| c.contains_key(&g))
        {
            spawn_local(self.load_chat(g));
        }
        self.phone.with_untracked(|p| {
            if let Some(v) = p.voice.as_ref().filter(|_| !p.native) {
                self.send(&ClientMsg::VoiceJoin { group: v.group });
                if v.muted {
                    self.send(&ClientMsg::VoiceMute { muted: true });
                }
            }
        });
    }

    fn receive(self, m: ServerMsg) {
        match m {
            ServerMsg::Pos(p) => {
                self.calm(p.user);
                self.member(None, p.user, |m| m.last = Some(p.clone()))
            }
            ServerMsg::Hidden { user } => {
                self.calm(user);
                self.member(None, user, |m| m.last = None)
            }
            ServerMsg::Stale { user } => self.quiet.update(|q| {
                q.insert(user);
            }),
            ServerMsg::RideLog { group, entry } => self.logged(group, entry),
            ServerMsg::Chat(m) => {
                let reading = self.tab.get_untracked() == Tab::Chat
                    && self.current.get_untracked() == Some(m.group)
                    && !document().hidden();
                if m.kind != MessageKind::System
                    && m.user
                        != self
                            .me
                            .with_untracked(|u| u.as_ref().map(|u| u.id).unwrap_or_default())
                {
                    self.groups.update(|all| {
                        all.iter_mut()
                            .filter(|g| g.id == m.group)
                            .for_each(|g| g.unread += 1)
                    });
                }
                if reading {
                    self.mark_read(m.group);
                }
                self.chat.update(|c| {
                    if let Some(list) = c.get_mut(&m.group)
                        && list.iter().all(|x| x.id != m.id)
                    {
                        list.push(m);
                    }
                });
            }
            ServerMsg::Voice { group, peers } => self.rooms.update(|r| {
                r.insert(group, peers);
            }),
            ServerMsg::VoiceKicked => {
                native::voice_leave(self);
                self.toast("Intercom pindah ke perangkat lain");
            }
            ServerMsg::Sos {
                group, user, name, ..
            } => {
                self.member(Some(group), user, |m| m.sos = true);
                if user
                    != self
                        .me
                        .with_untracked(|u| u.as_ref().map(|u| u.id).unwrap_or_default())
                {
                    self.select(Some(group));
                    self.tab.set(Tab::Map);
                    self.stop.update(|s| *s = (*s).max(1));
                    self.toast(format!("{name} butuh bantuan!"));
                }
            }
            ServerMsg::SosEnd { group, user } => self.member(Some(group), user, |m| m.sos = false),
            ServerMsg::GroupChanged { .. } => spawn_local(self.load_groups()),
            ServerMsg::Hello { .. }
            | ServerMsg::Ready { .. }
            | ServerMsg::AuthFailed
            | ServerMsg::Pong => {}
        }
    }

    fn calm(self, user: Uuid) {
        if self.quiet.with_untracked(|q| q.contains(&user)) {
            self.quiet.update(|q| {
                q.remove(&user);
            });
        }
    }

    /// A new entry in a group's ride log: noted, and said once for others.
    fn logged(self, group: Uuid, e: RideLogEntry) {
        if self.current.get_untracked() != Some(group) {
            return;
        }
        if self
            .today
            .with_untracked(|t| t.iter().any(|x| x.id == e.id))
        {
            return;
        }
        let mine = self
            .me
            .with_untracked(|m| m.as_ref().is_some_and(|m| m.id == e.user));
        if !mine {
            self.toast(crate::i18n::log_line(&e));
        }
        self.today.update(|t| t.insert(0, e));
    }

    pub async fn load_today(self, group: Uuid) {
        if let Ok(t) = api::get::<Vec<RideLogEntry>>(&format!("/groups/{group}/today")).await
            && self.current.get_untracked() == Some(group)
        {
            self.today.set(t);
        }
    }

    pub fn dark(self) -> bool {
        match self.theme.get().as_deref() {
            Some("dark") => true,
            Some(_) => false,
            None => window()
                .match_media("(prefers-color-scheme: dark)")
                .ok()
                .flatten()
                .is_some_and(|m| m.matches()),
        }
    }

    pub fn set_theme(self, t: Option<&str>) {
        let root = document().document_element().expect("html element");
        match t {
            Some(t) => {
                LocalStorage::set("moto.theme", t).unwrap_or_default();
                root.set_attribute("data-theme", t).ok();
            }
            None => {
                LocalStorage::delete("moto.theme");
                root.remove_attribute("data-theme").ok();
            }
        }
        self.theme.set(t.map(Into::into));
    }
}
