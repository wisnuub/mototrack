use crate::{
    Event, Host, b64,
    net::{Api, Fail},
    ride::{self, Recorder},
    voice::Voice,
};
use futures_util::{SinkExt, StreamExt};
use moto_shared::{
    api::*,
    geo::valid_latlng,
    route::{Navigator, Route, RouteQuery, Trip, decode, distance_to_line},
    trust::Sample,
    ws::*,
};
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU32, Ordering::Relaxed},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    runtime::Runtime,
    sync::{Notify, mpsc},
    time::{Instant, interval, sleep, timeout},
};
use tokio_tungstenite::{connect_async, tungstenite::Message};
use uuid::Uuid;

/// Survives restarts.
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    token: Option<String>,
    device: Option<DeviceStatus>,
    sharing: bool,
    /// The server has yet to confirm that it forgot our last position.
    hide: bool,
}

#[derive(Default)]
struct Inner {
    saved: Saved,
    ride: Option<Recorder>,
    starting: bool,
    uploading: u32,
    voice: Option<Room>,
    live: Option<LivePos>,
    /// Newest fix, for the rider's own screen only.
    here: Option<LivePos>,
    nav: Option<Nav>,
    me: Option<Uuid>,
    /// Present while the connection is signed in.
    out: Option<mpsc::Sender<Message>>,
    /// Fields only Kotlin knows: problem, outputs, output.
    host: serde_json::Map<String, serde_json::Value>,
    /// Routes of today's group rides: riding along one starts a ride.
    auto: Vec<Vec<(f64, f64)>>,
    /// Fixes in a row moving along one of them.
    on_plan: u8,
    /// A ride stopped by hand: no automatic start for a while.
    auto_off: Option<Instant>,
}

/// Moving along a planned route, fixes in a row (ten seconds apart while only
/// sharing), before a ride starts by itself.
const AUTO_FIXES: u8 = 3;
/// Close enough to the planned route, metres.
const AUTO_NEAR_M: f64 = 40.0;
/// Faster than walking or pushing the bike, m/s.
const AUTO_SPEED: f32 = 4.0;
const AUTO_PAUSE: Duration = Duration::from_secs(2 * 3600);

struct Nav {
    guide: Navigator,
    /// Changes with every new route, so the UI knows when to fetch it.
    id: u32,
    muted: bool,
    /// When a new route was last asked for.
    asked: Option<Instant>,
    /// When the road ahead was last checked for closures.
    checked: Option<Instant>,
    /// Closures already routed around.
    dodged: Vec<(f64, f64)>,
}

struct Room {
    group: Uuid,
    muted: bool,
    mic: bool,
}

impl Inner {
    /// Whether the phone has a reason to stay connected.
    fn active(&self) -> bool {
        self.linked() || self.nav.is_some()
    }
    /// Navigation alone runs without telling the server anything.
    fn linked(&self) -> bool {
        self.saved.token.is_some()
            && (self.saved.sharing || self.ride.is_some() || self.voice.is_some())
    }
    /// Vanishes from the group's map: at once when connected, and for certain
    /// once the server has confirmed it.
    fn vanish(&mut self) {
        self.live = None;
        self.saved.hide = true;
        self.send(&ClientMsg::Hide);
    }
    fn send(&self, m: &ClientMsg) {
        if let Some(tx) = &self.out {
            let _ = tx.try_send(encode(m));
        }
    }
    /// An enrolled key, as opposed to a phone without secure hardware.
    fn device(&self) -> Option<Uuid> {
        self.saved
            .device
            .as_ref()
            .map(|d| d.id)
            .filter(|d| !d.is_nil())
    }
}

fn encode(m: &ClientMsg) -> Message {
    Message::Text(serde_json::to_string(m).expect("serializable").into())
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

const VOICE_QUEUE: usize = 256;

pub struct Core {
    host: Arc<dyn Host>,
    api: Api,
    ws: String,
    dir: PathBuf,
    version: String,
    rt: Runtime,
    s: Mutex<Inner>,
    voice: Voice,
    last: Mutex<String>,
    ticks: AtomicU32,
    /// Connection needs a look: wanted, unwanted or different account.
    link: Notify,
    /// Something to enrol or upload.
    work: Notify,
    uploads: tokio::sync::Mutex<()>,
}

impl Core {
    pub fn start(host: Arc<dyn Host>, dir: PathBuf, server: &str, version: &str) -> Arc<Self> {
        #[allow(deprecated)] // pure Rust and C without CMake, which the NDK build needs
        let _ = rustls::crypto::ring::default_provider().install_default();
        let rides = dir.join("rides");
        let _ = std::fs::create_dir_all(&rides);
        let s = Inner {
            saved: ride::read(&dir.join("session.json")).unwrap_or_default(),
            ride: Recorder::resume(&rides, now()),
            ..Default::default()
        };
        let me = Arc::new(Self {
            host,
            api: Api::new(server),
            ws: format!(
                "{}/ws",
                server.trim_end_matches('/').replacen("http", "ws", 1)
            ),
            dir,
            version: version.into(),
            rt: tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .expect("runtime"),
            s: Mutex::new(s),
            voice: Voice::default(),
            last: Mutex::default(),
            ticks: AtomicU32::new(0),
            link: Notify::new(),
            work: Notify::new(),
            uploads: tokio::sync::Mutex::new(()),
        });
        me.rt.spawn(me.clone().keep_linked());
        me.rt.spawn(me.clone().keep_working());
        me
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.s.lock().unwrap()
    }
    fn rides(&self) -> PathBuf {
        self.dir.join("rides")
    }
    fn save(&self, s: &Inner) {
        let _ = ride::write(
            &self.dir.join("session.json"),
            &serde_json::to_vec(&s.saved).expect("serializable"),
        );
    }
    fn toast(&self, text: impl Into<String>) {
        self.host.event(&Event::Toast { text: text.into() });
    }

    // ---- State for the UI and the notification ----

    pub fn state(&self) -> String {
        let s = self.lock();
        let mut v = serde_json::json!({
            "native": true,
            "sharing": s.saved.sharing,
            "starting": s.starting,
            "ride": s.ride.as_ref().map(|r| serde_json::json!({
                "since": r.meta.since, "km": r.meta.km, "kmh": r.kmh, "mock": r.mock,
            })),
            "uploading": s.uploading,
            "device": s.saved.device,
            "voice": s.voice.as_ref().map(|v| serde_json::json!({
                "group": v.group, "muted": v.muted, "mic": v.mic,
                "talking": self.voice.talking(), "connected": s.out.is_some(),
            })),
            "here": s.here,
            "nav": s.nav.as_ref().map(|n| serde_json::json!({
                "id": n.id, "muted": n.muted, "guide": n.guide.guide(), "text": n.guide.next_text(),
            })),
            "version": self.version,
            "active": s.active(),
        });
        let o = v.as_object_mut().expect("object");
        o.extend(s.host.clone());
        v.to_string()
    }

    fn changed(&self) {
        // Held across the callback, so states arrive in order.
        let mut last = self.last.lock().unwrap();
        let now = self.state();
        if *last != now {
            self.host.state(&now);
            *last = now;
        }
    }

    /// Fields only Kotlin knows, merged into the state.
    pub fn set_host(&self, json: &str) {
        if let Ok(m) = serde_json::from_str(json) {
            self.lock().host = m;
            self.changed();
        }
    }

    // ---- Account ----

    pub fn session(&self, token: &str) {
        let token = Some(token).filter(|t| !t.is_empty()).map(String::from);
        let ride = {
            let mut s = self.lock();
            if s.saved.token == token {
                return;
            }
            let out = token.is_none();
            let same_user = !out && s.saved.token.is_some();
            s.saved.token = token;
            if out {
                s.saved = Saved::default();
                s.voice = None;
                s.live = None;
                s.here = None;
                s.nav = None;
                s.me = None;
            } else if !same_user {
                s.saved.device = None;
            }
            self.save(&s);
            if out { s.ride.take() } else { None }
        };
        if let Some(r) = ride {
            r.finish(|m| self.host.sign(m));
        }
        self.voice.reset();
        self.link.notify_one();
        self.work.notify_one();
        self.changed();
    }

    // ---- Position and recording ----

    pub fn share(&self, on: bool) {
        {
            let mut s = self.lock();
            s.saved.sharing = on;
            if on {
                s.saved.hide = false;
            } else if s.ride.is_none() {
                if s.nav.is_none() {
                    s.here = None;
                }
                s.vanish();
            }
            self.save(&s);
        }
        self.work.notify_one();
        self.link.notify_one();
        self.changed();
    }

    pub fn fix(self: &Arc<Self>, f: Sample, battery: Option<u8>, charging: bool) {
        if !valid_latlng(f.lat, f.lng) {
            return;
        }
        let full = {
            let mut s = self.lock();
            let seen = s.ride.is_some() || s.saved.sharing;
            if !seen && s.nav.is_none() {
                return;
            }
            let live = LivePos {
                lat: f.lat,
                lng: f.lng,
                speed_kmh: if f.spd > 0.8 { f.spd * 3.6 } else { 0.0 },
                heading: f.brg.filter(|_| f.spd > 1.5),
                accuracy: f.acc,
                battery,
                charging,
                riding: s.ride.is_some(),
                mock: f.mock,
            };
            if seen {
                s.send(&ClientMsg::Pos(live.clone()));
                s.live = Some(live.clone());
            }
            s.here = Some(live);
            self.steer(&mut s, &f);
            let go = Self::along_plan(&mut s, &f);
            let full = s
                .ride
                .as_mut()
                .is_some_and(|r| r.push(f, now(), |m| self.host.sign(m)));
            (full, go)
        };
        let (full, go) = full;
        if full {
            self.work.notify_one();
        }
        if go {
            self.start_ride();
            let text = "Riding dimulai otomatis, kamu sudah di rute rencana";
            self.toast(text);
            self.host.event(&Event::Speak { text: text.into() });
        }
        self.changed();
    }

    /// Whether this fix completes a run of fixes moving along a planned route.
    fn along_plan(s: &mut Inner, f: &Sample) -> bool {
        let paused = s.auto_off.is_some_and(|t| t.elapsed() < AUTO_PAUSE);
        if s.ride.is_some() || s.starting || s.saved.token.is_none() || s.auto.is_empty() || paused
        {
            s.on_plan = 0;
            return false;
        }
        let on = f.spd >= AUTO_SPEED
            && f.acc <= 30.0
            && s.auto
                .iter()
                .any(|l| distance_to_line((f.lat, f.lng), l) <= AUTO_NEAR_M);
        s.on_plan = if on { s.on_plan.saturating_add(1) } else { 0 };
        if s.on_plan >= AUTO_FIXES {
            s.on_plan = 0;
            return true;
        }
        false
    }

    /// Routes of today's group rides, as a JSON list of encoded lines.
    pub fn autostart(&self, json: &str) {
        let lines: Vec<String> = serde_json::from_str(json).unwrap_or_default();
        let mut s = self.lock();
        s.auto = lines
            .iter()
            .map(|l| decode(l))
            .filter(|l| l.len() >= 2)
            .collect();
        s.on_plan = 0;
    }

    // ---- Navigation ----

    /// Starts following a route given as a `Trip` in JSON, or stops.
    pub fn navigate(&self, json: &str) {
        let guide = serde_json::from_str::<Trip>(json)
            .ok()
            .and_then(Navigator::new);
        {
            let mut s = self.lock();
            match guide {
                Some(guide) => {
                    let muted = s.nav.as_ref().is_some_and(|n| n.muted);
                    self.speak(&guide, muted);
                    s.nav = Some(Nav {
                        guide,
                        id: self.ticks.fetch_add(1, Relaxed) + 1,
                        muted,
                        asked: None,
                        checked: None,
                        dodged: vec![],
                    });
                }
                None => {
                    s.nav = None;
                    if s.ride.is_none() && !s.saved.sharing {
                        s.here = None;
                    }
                }
            }
        }
        self.changed();
    }

    pub fn nav_mute(&self, muted: bool) {
        if let Some(n) = &mut self.lock().nav {
            n.muted = muted;
        }
        self.changed();
    }

    /// The route being followed, as JSON. Empty without one.
    pub fn nav_trip(&self) -> String {
        self.lock()
            .nav
            .as_ref()
            .map(|n| serde_json::to_string(n.guide.trip()).expect("serializable"))
            .unwrap_or_default()
    }

    fn speak(&self, g: &Navigator, muted: bool) {
        if let Some(text) = g.guide().say.clone().filter(|_| !muted) {
            self.host.event(&Event::Speak { text });
        }
    }

    fn steer(self: &Arc<Self>, s: &mut Inner, f: &Sample) {
        let token = s.saved.token.clone().unwrap_or_default();
        let Some(n) = &mut s.nav else { return };
        n.guide.update((f.lat, f.lng), f.acc as f64, f.spd as f64);
        self.speak(&n.guide, n.muted);
        // Off the route: ask for a new one, but not again and again.
        if n.guide.guide().off {
            if n.asked
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(20))
            {
                n.asked = Some(Instant::now());
                self.reroute(n, token, (f.lat, f.lng), None);
            }
            return;
        }
        if n.checked
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(60))
        {
            n.checked = Some(Instant::now());
            self.look_ahead(n.id, token, (f.lat, f.lng));
        }
    }

    /// A new live route from here to the stops still ahead. `why` is said
    /// first; without it the route was left and is only taken while still off.
    fn reroute(
        self: &Arc<Self>,
        n: &Nav,
        token: String,
        here: (f64, f64),
        why: Option<&'static str>,
    ) {
        let stops: Vec<Place> = n.guide.trip().stops[n.guide.guide().passed..].to_vec();
        let points = std::iter::once(here)
            .chain(stops.iter().map(|p| (p.lat, p.lng)))
            .collect();
        let (me, id) = (self.clone(), n.id);
        self.rt.spawn_blocking(move || {
            let q = RouteQuery { points, live: true };
            let Ok(route) = me.api.post::<Route>("/route", &token, &q) else {
                return;
            };
            let Some(guide) = Navigator::new(Trip { route, stops }) else {
                return;
            };
            {
                let mut s = me.lock();
                // Back on the route or finished in the meantime.
                let Some(n) = s
                    .nav
                    .as_mut()
                    .filter(|n| n.id == id && (why.is_some() || n.guide.guide().off))
                else {
                    return;
                };
                match why {
                    Some(why) if !n.muted => {
                        let then = guide.guide().say.clone().unwrap_or_default();
                        me.host.event(&Event::Speak {
                            text: format!("{why}. {then}"),
                        });
                    }
                    _ => me.speak(&guide, n.muted),
                }
                n.guide = guide;
                n.id = me.ticks.fetch_add(1, Relaxed) + 1;
            }
            me.changed();
        });
    }

    /// Looks for roads reported closed, jammed or flooded on the route ahead,
    /// and goes around them without asking.
    fn look_ahead(self: &Arc<Self>, id: u32, token: String, here: (f64, f64)) {
        const BOX: f64 = 0.06;
        let me = self.clone();
        self.rt.spawn_blocking(move || {
            let path = format!(
                "/road/avoid?s={}&w={}&n={}&e={}",
                here.0 - BOX,
                here.1 - BOX,
                here.0 + BOX,
                here.1 + BOX
            );
            let Ok(spots) = me.api.get::<Vec<(f64, f64)>>(&path, &token) else {
                return;
            };
            let mut s = me.lock();
            let at = s.here.as_ref().map_or(here, |h| (h.lat, h.lng));
            let Some(n) = s.nav.as_mut().filter(|n| n.id == id) else {
                return;
            };
            let fresh: Vec<(f64, f64)> = spots
                .into_iter()
                .filter(|p| !n.dodged.contains(p))
                .collect();
            if !n.guide.blocked(&fresh, 5000.0) {
                return;
            }
            n.dodged.extend(fresh);
            me.reroute(
                n,
                token,
                at,
                Some("Ada jalan ditutup atau macet di depan, rute diganti"),
            );
        });
    }

    pub fn start_ride(self: &Arc<Self>) {
        {
            let mut s = self.lock();
            if s.ride.is_some() || s.starting || s.saved.token.is_none() {
                return;
            }
            s.starting = true;
        }
        self.changed();
        let me = self.clone();
        self.rt.spawn(async move {
            let r = me.clone().begin().await;
            me.lock().starting = false;
            if let Err(e) = r {
                me.toast(match e.status {
                    0 => "Butuh sinyal sebentar untuk mulai ride. Coba lagi.".into(),
                    _ => e.text,
                });
            }
            me.link.notify_one();
            me.changed();
        });
    }

    async fn begin(self: Arc<Self>) -> Result<(), Fail> {
        // The server closes an open ride when a new one starts, so the last
        // one has to be complete first.
        self.clone().upload().await?;
        for attempt in 0..2 {
            let me = self.clone();
            let r = self
                .rt
                .spawn_blocking(move || {
                    let (token, device) = {
                        let s = me.lock();
                        (s.saved.token.clone().unwrap_or_default(), s.device())
                    };
                    let b = StartRide { device, bike: None };
                    me.api
                        .post::<RideStarted>("/rides", &token, &b)
                        .map(|r| (r, device.is_some()))
                })
                .await
                .expect("not cancelled");
            match r {
                // This account does not know our key (any more).
                Err(e) if e.status == 410 && attempt == 0 => {
                    self.lock().saved.device = None;
                    self.clone().enroll().await?;
                }
                Err(e) => return Err(e),
                Ok((r, signed)) => {
                    let rec =
                        Recorder::start(&self.rides(), r, signed, now()).map_err(|_| Fail {
                            status: 507,
                            text: "Penyimpanan HP penuh".into(),
                        })?;
                    let mut s = self.lock();
                    s.ride = Some(rec);
                    s.saved.hide = false;
                    self.save(&s);
                    return Ok(());
                }
            }
        }
        unreachable!("the second attempt always returns")
    }

    pub fn stop_ride(&self) {
        let Some(r) = self.lock().ride.take() else {
            return;
        };
        self.lock().auto_off = Some(Instant::now());
        r.finish(|m| self.host.sign(m));
        {
            let mut s = self.lock();
            if !s.saved.sharing {
                if s.nav.is_none() {
                    s.here = None;
                }
                s.vanish();
                self.save(&s);
            }
            s.uploading = self.unfinished();
        }
        self.work.notify_one();
        self.link.notify_one();
        self.changed();
    }

    fn unfinished(&self) -> u32 {
        ride::rides(&self.rides())
            .iter()
            .filter(|(_, m)| m.finished)
            .count() as u32
    }

    // ---- Enrolment and upload ----

    async fn keep_working(self: Arc<Self>) {
        let mut wait = 10;
        loop {
            let ready = {
                let mut s = self.lock();
                s.uploading = self.unfinished();
                s.saved.token.is_some()
            };
            let done = ready
                && async {
                    self.clone().hide().await?;
                    if self.lock().saved.device.is_none() {
                        self.clone().enroll().await?;
                    }
                    self.clone().upload().await
                }
                .await
                .is_ok();
            self.lock().uploading = self.unfinished();
            self.changed();
            if done || !ready {
                wait = 10;
                self.work.notified().await;
            } else {
                // New work must not count as a failed wait, or every batch sealed
                // in a dead zone would push the next try further away.
                let woken = timeout(Duration::from_secs(wait), self.work.notified()).await;
                wait = if woken.is_ok() {
                    10
                } else {
                    (wait * 2).min(300)
                };
            }
        }
    }

    async fn hide(self: Arc<Self>) -> Result<(), Fail> {
        let me = self.clone();
        self.rt
            .spawn_blocking(move || {
                let token = {
                    let s = me.lock();
                    let Some(t) = s.saved.token.clone().filter(|_| s.saved.hide) else {
                        return Ok(());
                    };
                    t
                };
                if let Err(e) = me.api.send("/me/hide", &token, None, b"")
                    && e.temporary()
                {
                    return Err(e);
                }
                let mut s = me.lock();
                s.saved.hide = false;
                me.save(&s);
                Ok(())
            })
            .await
            .expect("not cancelled")
    }

    async fn enroll(self: Arc<Self>) -> Result<(), Fail> {
        let me = self.clone();
        self.rt
            .spawn_blocking(move || {
                // A new key would break the signatures of a running ride.
                if me.lock().ride.is_some() {
                    return Ok(());
                }
                let token = me.lock().saved.token.clone().unwrap_or_default();
                let c: Challenge = me.api.post("/devices/challenge", &token, &())?;
                let chain = me
                    .host
                    .attest(&hex::decode(&c.challenge).unwrap_or_default());
                let model = me
                    .lock()
                    .host
                    .get("model")
                    .and_then(|m| m.as_str())
                    .unwrap_or("Android")
                    .to_string();
                let status = match chain {
                    Some(chain) => {
                        let b = Enroll {
                            challenge_id: c.id,
                            model: model.clone(),
                            chain,
                        };
                        match me.api.post::<DeviceStatus>("/devices", &token, &b) {
                            Err(e) if !e.temporary() => Err(e.text),
                            r => Ok(r?),
                        }
                    }
                    None => Err("HP ini tidak punya chip keamanan yang dibutuhkan".into()),
                };
                let status = status.unwrap_or_else(|problem| DeviceStatus {
                    id: Uuid::nil(),
                    model,
                    trusted: false,
                    problem: Some(problem),
                });
                let mut s = me.lock();
                if s.saved.token.as_deref() == Some(&token) {
                    s.saved.device = Some(status);
                    me.save(&s);
                }
                drop(s);
                me.link.notify_one();
                Ok(())
            })
            .await
            .expect("not cancelled")
    }

    async fn upload(self: Arc<Self>) -> Result<(), Fail> {
        let _one = self.uploads.lock().await;
        let me = self.clone();
        self.rt
            .spawn_blocking(move || me.upload_all())
            .await
            .expect("not cancelled")
    }

    fn upload_all(&self) -> Result<(), Fail> {
        let token = self.lock().saved.token.clone().unwrap_or_default();
        for (dir, meta) in ride::rides(&self.rides()) {
            let mut refused = false;
            for path in ride::batches(&dir) {
                if !refused && let Some((sig, body)) = ride::load_batch(&path) {
                    let sig = Some(sig.as_str()).filter(|s| !s.is_empty());
                    let to = format!("/rides/{}/batches", meta.id);
                    match self.api.send(&to, &token, sig, &body) {
                        Ok(_) => {}
                        Err(e) if e.temporary() => return Err(e),
                        // The rest of the chain cannot be accepted either.
                        Err(_) => refused = true,
                    }
                }
                let _ = std::fs::remove_file(path);
            }
            if meta.finished {
                let b = FinishRide {
                    batches: meta.batches,
                };
                let r = self
                    .api
                    .post::<Ride>(&format!("/rides/{}/finish", meta.id), &token, &b);
                if let Err(e) = r
                    && e.temporary()
                {
                    return Err(e);
                }
                let _ = std::fs::remove_dir_all(dir);
            }
        }
        Ok(())
    }

    // ---- Intercom ----

    pub fn voice_join(&self, group: &str) {
        let Ok(group) = group.parse() else { return };
        self.voice.reset();
        {
            let mut s = self.lock();
            s.voice = Some(Room {
                group,
                muted: false,
                mic: false,
            });
            s.send(&ClientMsg::VoiceJoin { group });
        }
        self.link.notify_one();
        self.changed();
    }

    pub fn voice_leave(&self) {
        {
            let mut s = self.lock();
            if s.voice.take().is_none() {
                return;
            }
            s.send(&ClientMsg::VoiceLeave);
        }
        self.voice.reset();
        self.link.notify_one();
        self.changed();
    }

    pub fn voice_mute(&self, muted: bool) {
        {
            let mut s = self.lock();
            let Some(v) = &mut s.voice else { return };
            v.muted = muted;
            s.send(&ClientMsg::VoiceMute { muted });
        }
        self.changed();
    }

    /// Called by the recording thread.
    pub fn mic(&self, pcm: &[i16]) {
        let (muted, out) = {
            let s = self.lock();
            let Some(v) = &s.voice else { return };
            (v.muted, s.out.clone())
        };
        let on = self.voice.capture(pcm, muted, |p| {
            // With a stalled connection old speech is dropped, not queued.
            if let Some(tx) = out.as_ref().filter(|tx| tx.capacity() > VOICE_QUEUE - 25) {
                let _ = tx.try_send(Message::Binary(p.into()));
            }
        });
        if let Some(v) = &mut self.lock().voice {
            v.mic = on;
        }
        // Five times a second is enough for the talking rings.
        if self.ticks.fetch_add(1, Relaxed).is_multiple_of(10) {
            self.changed();
        }
    }

    /// Called by the playback thread.
    pub fn speaker(&self, pcm: &mut [i16]) {
        self.voice.mix(pcm);
    }

    // ---- Realtime connection ----

    async fn keep_linked(self: Arc<Self>) {
        let mut wait = 1;
        loop {
            if !self.lock().linked() {
                self.link.notified().await;
                continue;
            }
            let ready = self.connection().await.unwrap_or(false);
            self.lock().out = None;
            self.changed();
            wait = if ready { 1 } else { (wait * 2).min(20) };
            let _ = timeout(Duration::from_secs(wait), self.link.notified()).await;
        }
    }

    /// Returns whether it got as far as signing in.
    async fn connection(self: &Arc<Self>) -> Option<bool> {
        let (ws, _) = timeout(Duration::from_secs(15), connect_async(&self.ws))
            .await
            .ok()?
            .ok()?;
        let (mut sink, mut stream) = ws.split();
        let (tx, mut rx) = mpsc::channel(VOICE_QUEUE);
        let (token, device) = {
            let s = self.lock();
            (s.saved.token.clone()?, s.device())
        };
        let mut ready = false;
        // Every 5 s while riding, so the group notices a phone that died;
        // every 20 s otherwise.
        let mut ping = interval(Duration::from_secs(5));
        let mut pinged = Instant::now();
        let mut heard = Instant::now();
        loop {
            tokio::select! {
                m = stream.next() => match m {
                    Some(Ok(Message::Text(t))) => {
                        heard = Instant::now();
                        match serde_json::from_str::<ServerMsg>(&t) {
                            Ok(ServerMsg::Hello { nonce }) => {
                                let me = self.clone();
                                let sig = self.rt.spawn_blocking(move || {
                                    device.and_then(|_| me.host.sign(nonce.as_bytes())).map(|s| b64(&s))
                                }).await.ok()?;
                                sink.send(encode(&ClientMsg::Auth { token: token.clone(), kind: ClientKind::Device, device, sig })).await.ok()?;
                            }
                            Ok(ServerMsg::Ready { user }) => {
                                ready = true;
                                self.signed_in(user, tx.clone());
                            }
                            // The UI finds out by itself and signs out.
                            Ok(ServerMsg::AuthFailed) => {
                                sleep(Duration::from_secs(10)).await;
                                return Some(false);
                            }
                            Ok(m) => self.receive(m),
                            Err(_) => {}
                        }
                    }
                    Some(Ok(Message::Binary(b))) => self.voice.receive(&b),
                    Some(Ok(_)) => {}
                    _ => return Some(ready),
                },
                Some(m) = rx.recv() => {
                    if !matches!(timeout(Duration::from_secs(15), sink.send(m)).await, Ok(Ok(()))) {
                        return Some(ready);
                    }
                }
                _ = ping.tick() => {
                    if heard.elapsed() > Duration::from_secs(50) {
                        return Some(ready);
                    }
                    let riding = self.lock().ride.is_some();
                    if ready && (riding || pinged.elapsed() >= Duration::from_secs(20)) {
                        pinged = Instant::now();
                        sink.send(encode(&ClientMsg::Ping)).await.ok()?;
                    }
                }
                _ = self.link.notified() => {
                    let keep = {
                        let s = self.lock();
                        s.linked() && s.saved.token.as_deref() == Some(&token) && s.device() == device
                    };
                    if !keep {
                        // Deliver what is queued, above all "hide me".
                        self.lock().out = None;
                        while let Ok(m) = rx.try_recv() {
                            sink.send(m).await.ok()?;
                        }
                        let _ = timeout(Duration::from_secs(3), sink.close()).await;
                        self.link.notify_one();
                        return Some(true);
                    }
                }
            }
        }
    }

    fn signed_in(&self, user: Uuid, tx: mpsc::Sender<Message>) {
        {
            let mut s = self.lock();
            s.me = Some(user);
            s.out = Some(tx);
            if let Some(v) = &s.voice {
                let (group, muted) = (v.group, v.muted);
                s.send(&ClientMsg::VoiceJoin { group });
                if muted {
                    s.send(&ClientMsg::VoiceMute { muted });
                }
            }
            if let Some(p) = s.live.clone() {
                s.send(&ClientMsg::Pos(p));
            }
        }
        self.changed();
    }

    fn receive(&self, m: ServerMsg) {
        let me = self.lock().me;
        match m {
            ServerMsg::Chat(m)
                if Some(m.user) != me
                    && m.kind != MessageKind::System
                    && m.kind != MessageKind::Sos =>
            {
                self.host.event(&Event::Chat {
                    group: m.group.to_string(),
                    name: m.name,
                    body: m.body,
                })
            }
            ServerMsg::Sos { user, name, .. } if Some(user) != me => self.host.event(&Event::Sos {
                user: user.to_string(),
                name,
            }),
            ServerMsg::SosEnd { user, .. } => self.host.event(&Event::SosEnd {
                user: user.to_string(),
            }),
            ServerMsg::RideLog { entry: e, .. } if Some(e.user) != me => {
                let (title, text, quiet) = match e.kind {
                    RideLogKind::Arrived => (
                        format!("{} sudah sampai di titik kumpul", e.name),
                        "Buka peta untuk melihat siapa saja yang sudah datang".to_string(),
                        false,
                    ),
                    RideLogKind::Lost => (
                        format!("{} terdisconnect", e.name),
                        match e.battery {
                            Some(b) => format!(
                                "Baterai terakhir {b}%. Posisi terakhirnya ada di status ride hari ini."
                            ),
                            None => "Posisi terakhirnya ada di status ride hari ini.".to_string(),
                        },
                        true,
                    ),
                    RideLogKind::Back => (
                        format!("{} tersambung lagi", e.name),
                        "Sudah muncul lagi di peta".to_string(),
                        true,
                    ),
                };
                self.host.event(&Event::Rider {
                    user: e.user.to_string(),
                    title,
                    text,
                    quiet,
                });
            }
            ServerMsg::VoiceKicked => {
                self.voice_leave();
                self.toast("Intercom pindah ke perangkat lain");
            }
            _ => {}
        }
    }
}
