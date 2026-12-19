//! Turn-by-turn navigation. The Android service guides on its own, also with
//! the screen off; in a browser the same guide runs here.

use crate::{
    api, fmt, map,
    native::{self, LiveNav},
    store::{Store, store},
    ui::*,
};
use leptos::prelude::*;
use moto_shared::{route::*, ws::LivePos};
use std::cell::RefCell;
use wasm_bindgen_futures::spawn_local;

struct Guiding {
    guide: Navigator,
    /// When a new route was last asked for.
    asked: i64,
    /// When the road ahead was last checked for closures and jams.
    checked: i64,
    /// Spots already gone around.
    dodged: Vec<(f64, f64)>,
}

thread_local! {
    static GUIDING: RefCell<Option<Guiding>> = const { RefCell::new(None) };
}

pub fn start(st: Store, trip: Trip) {
    st.draft.set(None);
    st.route.set(None);
    st.track.set(None);
    st.stop.set(0);
    if native::navigate(&serde_json::to_string(&trip).expect("serializable")) {
        return;
    }
    begin(st, trip);
    native::watch(st);
}

/// Browser only: takes over a new route.
fn begin(st: Store, trip: Trip) {
    let Some(guide) = Navigator::new(trip.clone()) else {
        return st.toast("Rute ini tidak bisa dipakai untuk navigasi");
    };
    let muted = muted(st);
    say(guide.guide(), muted);
    st.trip.set(Some(trip));
    st.phone.update(|p| {
        p.nav = Some(LiveNav {
            id: fmt::now() as u64,
            muted,
            guide: guide.guide().clone(),
            text: guide.next_text(),
        })
    });
    let dodged = GUIDING.with_borrow_mut(|g| g.take().map(|g| g.dodged).unwrap_or_default());
    GUIDING.set(Some(Guiding {
        guide,
        asked: 0,
        checked: fmt::now(),
        dodged,
    }));
}

pub fn stop(st: Store) {
    if native::navigate("") {
        return;
    }
    GUIDING.set(None);
    st.trip.set(None);
    if st.phone.with_untracked(|p| p.nav.is_some()) {
        map::speak("");
        st.phone.update(|p| p.nav = None);
        native::watch(st);
    }
}

fn muted(st: Store) -> bool {
    st.phone
        .with_untracked(|p| p.nav.as_ref().is_some_and(|n| n.muted))
}

fn mute(st: Store, muted: bool) {
    if native::nav_mute(muted) {
        return;
    }
    if muted {
        map::speak("");
    }
    st.phone.update(|p| {
        if let Some(n) = &mut p.nav {
            n.muted = muted;
        }
    });
}

fn say(g: &Guide, muted: bool) {
    if let Some(t) = g.say.as_ref().filter(|_| !muted) {
        map::speak(t);
    }
}

/// Browser only: a new position.
pub fn fix(st: Store, p: &LivePos) {
    let here = (p.lat, p.lng);
    let again = GUIDING.with_borrow_mut(|g| {
        let g = g.as_mut()?;
        let guide = g
            .guide
            .update(here, p.accuracy as f64, p.speed_kmh as f64 / 3.6);
        say(guide, muted(st));
        let (guide, text) = (guide.clone(), g.guide.next_text());
        let (off, passed) = (guide.off, guide.passed);
        st.phone.update(|p| {
            if let Some(n) = &mut p.nav {
                n.guide = guide;
                n.text = text;
            }
        });
        let now = fmt::now();
        // On the route: now and then, look for closures and jams ahead.
        if !off && now - g.checked > 60_000 {
            g.checked = now;
            return Some((false, g.guide.trip().stops[passed..].to_vec()));
        }
        // Off the route: ask for a new one, but not again and again.
        if !off || now - g.asked < 20_000 {
            return None;
        }
        g.asked = now;
        Some((true, g.guide.trip().stops[passed..].to_vec()))
    });
    let Some((lost, stops)) = again else { return };
    spawn_local(async move {
        if !lost && !blocked_ahead(here).await {
            return;
        }
        let points = std::iter::once(here)
            .chain(stops.iter().map(|s| (s.lat, s.lng)))
            .collect();
        let r: api::Res<Route> = api::post("/route", &RouteQuery { points, live: true }).await;
        // Back on the route or finished in the meantime.
        let wanted =
            GUIDING.with_borrow(|g| g.as_ref().is_some_and(|g| g.guide.guide().off == lost));
        if let (Ok(route), true) = (r, wanted) {
            if !lost && !muted(st) {
                map::speak("Ada jalan ditutup atau macet di depan, rute diganti");
            }
            if !lost {
                st.toast("Ada jalan ditutup atau macet di depan, rute diganti");
            }
            begin(st, Trip { route, stops });
        }
    });
}

/// Whether road news says the route ahead is closed or jammed. Such spots
/// count once: the new route already goes around them.
async fn blocked_ahead(here: (f64, f64)) -> bool {
    const BOX: f64 = 0.06;
    let path = format!(
        "/road/avoid?s={}&w={}&n={}&e={}",
        here.0 - BOX,
        here.1 - BOX,
        here.0 + BOX,
        here.1 + BOX
    );
    let Ok(spots) = api::get::<Vec<(f64, f64)>>(&path).await else {
        return false;
    };
    GUIDING.with_borrow_mut(|g| {
        let Some(g) = g.as_mut() else { return false };
        let fresh: Vec<(f64, f64)> = spots
            .into_iter()
            .filter(|p| !g.dodged.contains(p))
            .collect();
        if !g.guide.blocked(&fresh, 5000.0) {
            return false;
        }
        g.dodged.extend(fresh);
        true
    })
}

/// Keeps the map in step with the guide. Called once.
pub fn init(st: Store) {
    let id = Memo::new(move |_| st.phone.with(|p| p.nav.as_ref().map(|n| n.id)));
    Effect::new(move |_| {
        id.get();
        if let Some(t) = native::nav_trip() {
            st.trip.set(serde_json::from_str(&t).ok());
        }
    });
    // Riding or guided: direction of travel up.
    let on = Memo::new(move |_| id.get().is_some() || st.phone.with(|p| p.ride.is_some()));
    Effect::new(move |was: Option<bool>| {
        let on = on.get();
        if was.unwrap_or(false) != on {
            map::drive(on);
            if on {
                st.stop.set(0);
            }
        }
        on
    });
    let placed = Memo::new(move |_| on.get() && st.at().is_some());
    Effect::new(move |_| {
        if placed.get() {
            let me = untrack(|| st.my_id()).to_string();
            set_timeout(
                move || {
                    map::follow(&me);
                },
                std::time::Duration::from_millis(400),
            );
        }
    });
}

pub fn turn_icon(t: Turn) -> &'static str {
    match t {
        Turn::Start | Turn::Straight => "arrow-up",
        Turn::SlightRight | Turn::KeepRight => "arrow-up-right",
        Turn::Right | Turn::SharpRight => "corner-up-right",
        Turn::SlightLeft | Turn::KeepLeft => "arrow-up-left",
        Turn::Left | Turn::SharpLeft => "corner-up-left",
        Turn::UTurn => "undo-2",
        Turn::Roundabout(_) => "rotate-cw",
        Turn::Merge => "merge",
        Turn::Ferry => "ship",
        Turn::Stop(_) => "flag",
    }
}

/// "350 m" or "1,2 km"
pub fn metres(m: f64) -> String {
    if m < 975.0 {
        let step = if m < 100.0 { 10.0 } else { 50.0 };
        format!("{} m", (m / step).round() * step)
    } else {
        format!("{} km", fmt::km(m / 1000.0))
    }
}

fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_lowercase().chain(c).collect())
        .unwrap_or_default()
}

/// The road sign above the map.
#[component]
pub fn NavBanner() -> impl IntoView {
    let st = store();
    let nav = Memo::new(move |_| st.phone.with(|p| p.nav.clone()));
    let on = Memo::new(move |_| nav.with(Option::is_some));
    let off =
        Memo::new(move |_| nav.with(|n| n.as_ref().is_some_and(|n| n.guide.off || n.guide.back)));
    let muted = Memo::new(move |_| nav.with(|n| n.as_ref().is_some_and(|n| n.muted)));
    let step = move |i: usize| {
        st.trip.with(|t| {
            let t = t.as_ref()?;
            let s = t.route.steps.get(i)?;
            Some((turn_icon(s.turn), s.text(&t.stops)))
        })
    };
    let sign = move || {
        let n = nav.get()?;
        let (icon, far, text, then) = if n.guide.back {
            (
                "undo-2",
                None,
                "Putar balik".to_string(),
                Some("Kamu melewatkan belokan".to_string()),
            )
        } else if n.guide.off {
            (
                "route",
                None,
                "Keluar dari rute".to_string(),
                Some("Mencari rute baru dari posisimu".to_string()),
            )
        } else if n.guide.arrived {
            ("flag", None, n.text, None)
        } else {
            (
                step(n.guide.step).map_or("arrow-up", |s| s.0),
                Some(metres(n.guide.to_step_m)),
                n.text,
                step(n.guide.step + 1).map(|s| format!("Lalu {}", lower_first(&s.1))),
            )
        };
        Some(view! {
            <Icon name=icon/>
            <span>
                {far.map(|f| view! { <b class="far">{f}</b> })}
                <b>{text}</b>
                {then.map(|t| view! { <small>{t}</small> })}
            </span>
        })
    };
    view! {
        <Show when=move || on.get()>
            <div class="nav-sign" class:off=off>
                {sign}
                <button
                    class="round"
                    aria-label=move || if muted.get() { "Nyalakan suara" } else { "Matikan suara" }
                    on:click=move |_| mute(st, !muted.get_untracked())
                >
                    {move || view! { <Icon name=if muted.get() { "volume-x" } else { "volume-2" }/> }}
                </button>
            </div>
        </Show>
    }
}

/// Arrival time, then distance and time left.
pub fn left(g: &Guide, now: i64) -> (String, String) {
    if g.arrived {
        return ("Sudah sampai".into(), "Selamat istirahat".into());
    }
    let ms = (g.left_secs * 1000.0) as i64;
    (
        format!("Sampai {}", fmt::time(now + ms)),
        format!("{}, {}", metres(g.left_m), fmt::duration(ms)),
    )
}

/// What is still ahead, in the panel below the map.
#[component]
pub fn NavPanel() -> impl IntoView {
    let st = store();
    let guide = Memo::new(move |_| st.phone.with(|p| p.nav.as_ref().map(|n| n.guide.clone())));
    let on = Memo::new(move |_| guide.with(Option::is_some));
    let from = Memo::new(move |_| guide.with(|g| g.as_ref().map_or(0, |g| g.step)));
    let ahead = move || {
        st.trip.get().map(|t| {
            t.route
                .steps
                .iter()
                .skip(from.get())
                .take(12)
                .map(|s| {
                    view! { <li class="row"><Icon name=turn_icon(s.turn)/><span class="row-text"><b>{s.text(&t.stops)}</b></span></li> }
                })
                .collect_view()
        })
    };
    view! {
        <Show when=move || on.get()>
            <div class="nav-left">
                {move || guide.get().map(|g| {
                    let (at, rest) = left(&g, st.now.get());
                    view! { <span><h2>{at}</h2><small>{rest}</small></span> }
                })}
                <button class="btn danger" on:click=move |_| stop(st)>"Akhiri navigasi"</button>
            </div>
            <details class="turns">
                <summary>"Belokan berikutnya"</summary>
                <ul class="list">{ahead}</ul>
            </details>
        </Show>
    }
}
