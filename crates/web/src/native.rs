//! Location and audio. Inside the Android app these calls go to the native
//! service; in a browser the same features run on web APIs, minus recording.

use crate::{fmt, nav, store::Store};
use gloo_storage::{LocalStorage, Storage};
use leptos::prelude::*;
use moto_shared::{api::DeviceStatus, route::Guide, ws::*};
use serde::Deserialize;
use uuid::Uuid;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::spawn_local;

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Phone {
    /// Running inside the Android app.
    pub native: bool,
    pub sharing: bool,
    /// Waiting for the server to open a ride.
    pub starting: bool,
    pub ride: Option<LiveRide>,
    /// Finished rides still waiting for a connection.
    pub uploading: u32,
    pub device: Option<DeviceStatus>,
    /// Something the rider has to fix, e.g. a missing permission.
    pub problem: Option<String>,
    pub voice: Option<LiveVoice>,
    pub outputs: Vec<AudioOut>,
    pub output: Option<i32>,
    pub version: Option<String>,
    /// Own position, whether or not anyone else can see it.
    pub here: Option<LivePos>,
    pub nav: Option<LiveNav>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct LiveNav {
    /// Changes with every new route.
    pub id: u64,
    pub muted: bool,
    pub guide: Guide,
    /// The next instruction.
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct LiveRide {
    pub since: i64,
    pub km: f64,
    pub kmh: f32,
    /// A mock location app was noticed during this ride.
    #[serde(default)]
    pub mock: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct LiveVoice {
    pub group: Uuid,
    pub muted: bool,
    #[serde(default)]
    pub talking: Vec<Uuid>,
    /// My own microphone is transmitting right now.
    #[serde(default)]
    pub mic: bool,
    #[serde(default)]
    pub connected: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct AudioOut {
    pub id: i32,
    pub name: String,
    /// bluetooth, wired, speaker or earpiece
    pub kind: String,
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(thread_local_v2, js_name = MotoNative)]
    static BRIDGE: Option<Bridge>;
    pub type Bridge;
    #[wasm_bindgen(method)]
    fn session(this: &Bridge, token: &str);
    #[wasm_bindgen(method)]
    fn state(this: &Bridge) -> String;
    #[wasm_bindgen(method, js_name = startRide)]
    fn start_ride(this: &Bridge);
    #[wasm_bindgen(method, js_name = stopRide)]
    fn stop_ride(this: &Bridge);
    #[wasm_bindgen(method)]
    fn share(this: &Bridge, on: bool);
    #[wasm_bindgen(method, js_name = voiceJoin)]
    fn voice_join(this: &Bridge, group: &str);
    #[wasm_bindgen(method, js_name = voiceLeave)]
    fn voice_leave(this: &Bridge);
    #[wasm_bindgen(method, js_name = voiceMute)]
    fn voice_mute(this: &Bridge, muted: bool);
    #[wasm_bindgen(method, js_name = setOutput)]
    fn set_output(this: &Bridge, id: i32);
    #[wasm_bindgen(method)]
    fn fix(this: &Bridge);
    #[wasm_bindgen(method, js_name = shareText)]
    fn share_text(this: &Bridge, text: &str);
    #[wasm_bindgen(method)]
    fn navigate(this: &Bridge, trip: &str);
    #[wasm_bindgen(method, js_name = navMute)]
    fn nav_mute(this: &Bridge, muted: bool);
    #[wasm_bindgen(method, js_name = navTrip)]
    fn nav_trip(this: &Bridge) -> String;
    // Missing in apps older than 2.2, hence the catch.
    #[wasm_bindgen(method, catch)]
    fn autostart(this: &Bridge, lines: &str) -> Result<(), JsValue>;

    #[wasm_bindgen(js_namespace = MotoVoice, js_name = supported)]
    fn web_voice_supported() -> bool;
    #[wasm_bindgen(js_namespace = MotoVoice, js_name = start, catch)]
    async fn web_voice_start(send: &Closure<dyn Fn(Vec<u8>)>) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(js_namespace = MotoVoice, js_name = stop)]
    async fn web_voice_stop();
    #[wasm_bindgen(js_namespace = MotoVoice, js_name = receive)]
    fn web_voice_receive(id: &str, opus: &[u8]);
    #[wasm_bindgen(js_namespace = MotoVoice, js_name = mute)]
    fn web_voice_mute(m: bool);
    #[wasm_bindgen(js_namespace = MotoVoice, js_name = talking)]
    fn web_voice_talking() -> String;
    #[wasm_bindgen(js_namespace = MotoVoice, js_name = micActive)]
    fn web_voice_mic() -> bool;
}

fn bridge<R>(f: impl FnOnce(&Bridge) -> R) -> Option<R> {
    BRIDGE.with(|b| b.as_ref().map(f))
}

/// Connects the native side to the store. Called once.
pub fn init(st: Store) {
    let update = Closure::<dyn Fn(String)>::new(move |json: String| {
        if let Ok(p) = serde_json::from_str::<Phone>(&json)
            && st.phone.get_untracked() != p
        {
            st.phone.set(p);
        }
    });
    let w = window();
    js_sys::Reflect::set(&w, &"motoState".into(), update.as_ref()).ok();
    update.forget();
    if let Some(s) = bridge(|b| b.state()) {
        if let Ok(p) = serde_json::from_str(&s) {
            st.phone.set(p);
        }
        return;
    }
    // Browser: keep the talking indicators moving.
    set_interval(
        move || {
            if st.phone.with_untracked(|p| p.voice.is_none()) {
                return;
            }
            let talking: Vec<Uuid> = serde_json::from_str(&web_voice_talking()).unwrap_or_default();
            let mic = web_voice_mic();
            let same = st.phone.with_untracked(|p| {
                p.voice
                    .as_ref()
                    .is_some_and(|v| v.talking == talking && v.mic == mic)
            });
            if !same {
                st.phone.update(|p| {
                    if let Some(v) = &mut p.voice {
                        v.talking = talking;
                        v.mic = mic;
                    }
                });
            }
        },
        std::time::Duration::from_millis(250),
    );
    if LocalStorage::get("moto.share").unwrap_or(false) {
        share(st, true);
    }
}

pub fn session(token: Option<&str>) {
    bridge(|b| b.session(token.unwrap_or("")));
}
pub fn start_ride() {
    bridge(|b| b.start_ride());
}
pub fn stop_ride() {
    bridge(|b| b.stop_ride());
}
/// Opens the right system screen for `Phone::problem`.
pub fn fix_problem() {
    bridge(|b| b.fix());
}
/// Android's share sheet. False in a browser.
pub fn share_text(text: &str) -> bool {
    bridge(|b| b.share_text(text)).is_some()
}
pub fn set_output(id: i32) {
    bridge(|b| b.set_output(id));
}

/// Hands a `Trip` to the phone, which guides with the screen off too. An empty
/// string stops. False in a browser.
pub fn navigate(trip: &str) -> bool {
    bridge(|b| b.navigate(trip)).is_some()
}
pub fn nav_mute(muted: bool) -> bool {
    bridge(|b| b.nav_mute(muted)).is_some()
}
pub fn nav_trip() -> Option<String> {
    bridge(|b| b.nav_trip())
}
/// Routes of today's group rides, as a JSON list of encoded lines. Riding
/// along one starts a ride on the phone.
pub fn autostart(lines: &str) {
    bridge(|b| b.autostart(lines).ok());
}

// ---- Location ----

thread_local! {
    static WATCH: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
}

pub fn share(st: Store, on: bool) {
    if bridge(|b| b.share(on)).is_some() {
        return;
    }
    LocalStorage::set("moto.share", on).ok();
    st.phone.update(|p| p.sharing = on);
    if !on {
        st.send(&ClientMsg::Hide);
    }
    watch(st);
}

/// Starts or stops the browser's GPS, depending on whether anything needs it.
pub fn watch(st: Store) {
    let need = st
        .phone
        .with_untracked(|p| !p.native && (p.sharing || p.nav.is_some()));
    if need == WATCH.get().is_some() {
        return;
    }
    let Ok(geo) = window().navigator().geolocation() else {
        return st.toast("Browser ini tidak mendukung lokasi");
    };
    if !need {
        if let Some(id) = WATCH.take() {
            geo.clear_watch(id);
        }
        return st.phone.update(|p| p.here = None);
    }
    let last = std::cell::Cell::new(0);
    let ok = Closure::<dyn Fn(web_sys::Position)>::new(move |p: web_sys::Position| {
        let p = live(&p);
        nav::fix(st, &p);
        let now = fmt::now();
        if st.phone.with_untracked(|p| p.sharing) && now - last.get() >= 1500 {
            last.set(now);
            st.send(&ClientMsg::Pos(p.clone()));
        }
        st.phone.update(|s| s.here = Some(p));
    });
    let fail = Closure::<dyn Fn(web_sys::PositionError)>::new(move |e: web_sys::PositionError| {
        if e.code() == web_sys::PositionError::PERMISSION_DENIED {
            nav::stop(st);
            share(st, false);
            st.toast("Izin lokasi ditolak. Aktifkan lewat pengaturan browser.");
        }
    });
    let opts = web_sys::PositionOptions::new();
    opts.set_enable_high_accuracy(true);
    let id = geo.watch_position_with_error_callback_and_options(
        ok.as_ref().unchecked_ref(),
        Some(fail.as_ref().unchecked_ref()),
        &opts,
    );
    ok.forget();
    fail.forget();
    WATCH.set(id.ok());
}

fn live(p: &web_sys::Position) -> LivePos {
    let c = p.coords();
    LivePos {
        lat: c.latitude(),
        lng: c.longitude(),
        speed_kmh: c.speed().unwrap_or(0.0) as f32 * 3.6,
        heading: c.heading().filter(|h| h.is_finite()).map(|h| h as f32),
        accuracy: c.accuracy() as f32,
        ..Default::default()
    }
}

/// Where the rider is right now. Asks the device when nothing is running.
pub async fn locate(st: Store) -> Option<(f64, f64)> {
    let known = st
        .phone
        .with_untracked(|p| p.here.as_ref().map(|h| (h.lat, h.lng)));
    if known.is_some() {
        return known;
    }
    let found = ask().await;
    if let Some(p) = &found {
        st.spot.set(Some((fmt::now(), p.clone())));
    }
    found
        .map(|p| (p.lat, p.lng))
        .or_else(|| untrack(|| st.at()))
}

async fn ask() -> Option<LivePos> {
    let geo = window().navigator().geolocation().ok()?;
    let (tx, rx) = futures::channel::oneshot::channel();
    let tx = std::rc::Rc::new(std::cell::Cell::new(Some(tx)));
    let answer = move |p: Option<LivePos>| {
        if let Some(tx) = tx.take() {
            let _ = tx.send(p);
        }
    };
    let failed = answer.clone();
    let ok = Closure::<dyn Fn(web_sys::Position)>::new(move |p| answer(Some(live(&p))));
    let fail = Closure::<dyn Fn(web_sys::PositionError)>::new(move |_| failed(None));
    let opts = web_sys::PositionOptions::new();
    opts.set_enable_high_accuracy(true);
    // Includes the time spent reading the permission dialog.
    opts.set_timeout(25_000);
    opts.set_maximum_age(20_000);
    geo.get_current_position_with_error_callback_and_options(
        ok.as_ref().unchecked_ref(),
        Some(fail.as_ref().unchecked_ref()),
        &opts,
    )
    .ok()?;
    rx.await.ok().flatten()
}

// ---- Intercom ----

type Sender = Closure<dyn Fn(Vec<u8>)>;

thread_local! {
    static SENDER: std::cell::RefCell<Option<Sender>> = const { std::cell::RefCell::new(None) };
}

pub fn voice_join(st: Store, group: Uuid) {
    if bridge(|b| b.voice_join(&group.to_string())).is_some() {
        return;
    }
    if !web_voice_supported() {
        return st
            .toast("Browser ini belum mendukung intercom. Pakai Chrome atau aplikasi Android.");
    }
    st.phone.update(|p| {
        p.voice = Some(LiveVoice {
            group,
            muted: false,
            talking: vec![],
            mic: false,
            connected: true,
        })
    });
    spawn_local(async move {
        let send = Closure::<dyn Fn(Vec<u8>)>::new(move |b: Vec<u8>| st.send_voice(b));
        match web_voice_start(&send).await {
            Ok(_) => {
                SENDER.set(Some(send));
                st.send(&ClientMsg::VoiceJoin { group });
            }
            Err(_) => {
                voice_leave(st);
                st.toast("Mikrofon tidak bisa dipakai. Cek izin mikrofon.");
            }
        }
    });
}

pub fn voice_leave(st: Store) {
    if bridge(|b| b.voice_leave()).is_some() {
        return;
    }
    st.phone.update(|p| p.voice = None);
    st.send(&ClientMsg::VoiceLeave);
    spawn_local(async {
        web_voice_stop().await;
        SENDER.set(None);
    });
}

pub fn voice_mute(st: Store, muted: bool) {
    if bridge(|b| b.voice_mute(muted)).is_some() {
        return;
    }
    web_voice_mute(muted);
    st.send(&ClientMsg::VoiceMute { muted });
    st.phone.update(|p| {
        if let Some(v) = &mut p.voice {
            v.muted = muted;
        }
    });
}

pub fn voice_receive(frame: &[u8]) {
    if let Some((id, _, opus)) = parse_voice_down(frame) {
        web_voice_receive(&id.to_string(), opus);
    }
}
