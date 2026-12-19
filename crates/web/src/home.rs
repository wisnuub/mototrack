//! Map screen: riders on the map, everything else in the sheet below it.

use crate::{
    api, catalog, community, fmt, map, native,
    nav::{self, NavBanner, NavPanel},
    planner::{self, PlanRow, Planner},
    store::{Sheet, Store, Tab, store},
    ui::*,
    weather::WeatherChip,
};
use leptos::{ev::PointerEvent, html, prelude::*};
use moto_shared::{api::*, route::decode, ws::LivePos};
use serde::Serialize;
use uuid::Uuid;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::spawn_local;

/// After this a position is greyed out.
const STALE_MS: i64 = 120_000;

#[derive(Serialize)]
struct Pin {
    id: Uuid,
    name: String,
    initials: String,
    /// Profile photo, bike photo, or the brand's logo.
    face: Option<String>,
    photo: bool,
    lat: f64,
    lng: f64,
    heading: Option<f32>,
    speed: f32,
    me: bool,
    stale: bool,
    sos: bool,
}

pub fn init_map(st: Store, following: RwSignal<String>) {
    let pick = Closure::<dyn Fn(f64, f64)>::new(move |lat, lng| {
        if st.tab.get_untracked() == Tab::Map {
            planner::held(st, lat, lng);
        }
    });
    let roads = RwSignal::new(Vec::<HeatCell>::new());
    let follow = Closure::<dyn Fn(String)>::new(move |id| following.set(id));
    let moved = Closure::<dyn Fn()>::new(move || {
        load_roads(st, roads, false);
        load_events(st);
    });
    let opened = Closure::<dyn Fn(String)>::new(move |id: String| {
        if let Ok(id) = id.parse() {
            st.sheet.set(Some(Sheet::Event(id)));
        }
    });
    let spotted = Closure::<dyn Fn(f64, f64)>::new(move |lat, lng| {
        st.sheet.set(Some(Sheet::Spot(lat, lng)));
    });
    map::init(
        "map",
        untrack(|| st.dark()),
        &pick,
        &follow,
        &moved,
        &opened,
        &spotted,
    );
    pick.forget();
    follow.forget();
    moved.forget();
    opened.forget();
    spotted.forget();
    nav::init(st);

    Effect::new(move |_| map::theme(st.dark()));
    // Follow the rider from the first fix of a ride; dragging the map stops it.
    let riding = Memo::new(move |_| {
        st.phone
            .with(|p| p.ride.as_ref().is_some_and(|r| r.kmh > 0.0 || r.km > 0.0))
    });
    Effect::new(move |_| {
        if riding.get() {
            let me = untrack(|| st.my_id()).to_string();
            set_timeout(
                move || {
                    map::follow(&me);
                },
                std::time::Duration::from_secs(1),
            );
        }
    });
    Effect::new(move |_| {
        let (me, now) = (st.my_id(), st.now.get());
        // An open ride recording has the map to itself.
        let alone = st.track.with(Option::is_some);
        let members = if alone {
            vec![]
        } else {
            st.group().map(|g| g.members).unwrap_or_default()
        };
        let pin = |m: Option<&Member>, p: &LivePos, at: i64| {
            let name = match m {
                Some(m) => m.name.clone(),
                None => st
                    .me
                    .with(|m| m.as_ref().map(|m| m.name.clone()).unwrap_or_default()),
            };
            // My own dot also before any group knows my face.
            let avatar = match m {
                Some(m) => m.avatar,
                None => st.me.with(|m| m.as_ref().and_then(|m| m.avatar)),
            };
            let photo = avatar
                .map(avatar_url)
                .or_else(|| m.and_then(|m| m.bike_photo).map(photo_url));
            Pin {
                id: m.map_or(me, |m| m.id),
                name: fmt::first_name(&name).into(),
                initials: fmt::initials(&name),
                photo: photo.is_some(),
                face: photo.or_else(|| {
                    let brand = m?.bike_brand.as_deref()?;
                    catalog::logo_url(brand, false)
                }),
                lat: p.lat,
                lng: p.lng,
                heading: p.heading,
                speed: p.speed_kmh,
                me: m.is_none_or(|m| m.id == me),
                // Or the server heard nothing from that phone for a while.
                stale: now - at > STALE_MS
                    || m.is_some_and(|m| st.quiet.with(|q| q.contains(&m.id))),
                sos: m.is_some_and(|m| m.sos),
            }
        };
        let mut pins: Vec<Pin> = members
            .iter()
            .filter(|m| m.id != me)
            .filter_map(|m| m.last.as_ref().map(|l| pin(Some(m), &l.pos, l.at)))
            .collect();
        // My own dot comes from this device, also when nobody else sees it.
        let mine = members.iter().find(|m| m.id == me);
        let here = st.phone.with(|p| p.here.clone());
        let shared = mine.and_then(|m| m.last.as_ref());
        let own = match (here, shared) {
            (Some(p), _) => Some((p, now)),
            (None, Some(l)) => Some((l.pos.clone(), l.at)),
            (None, None) => st.recent_spot().map(|p| (p, now)),
        };
        if let Some((p, at)) = own.filter(|_| !alone) {
            pins.push(pin(mine, &p, at));
        }
        map::riders(&serde_json::to_string(&pins).expect("serializable"));
    });
    draw_routes(st);
    Effect::new(move |_| {
        st.track.with(|t| match t {
            Some(t) => map::track(&serde_json::to_string(&t.line).expect("serializable")),
            None => map::track(""),
        })
    });
    Effect::new(move |_| {
        if st.roads.get() {
            load_roads(st, roads, true);
        } else {
            roads.set(vec![]);
        }
    });
    Effect::new(move |_| {
        roads.with(|r| map::heat(&serde_json::to_string(r).expect("serializable")))
    });
    Effect::new(move |_| {
        st.event_rev.get();
        load_events(st);
    });
    // Stickers on the map; the clock ticks every few seconds, the text once a minute.
    let minute = Memo::new(move |_| st.now.get() / 60_000);
    Effect::new(move |_| {
        let now = minute.get() * 60_000;
        let alone = st.track.with(Option::is_some);
        #[derive(Serialize)]
        struct Sticker {
            id: Uuid,
            kind: &'static str,
            icon: &'static str,
            title: String,
            when: String,
            live: bool,
            official: bool,
            poster: Option<String>,
            lat: f64,
            lng: f64,
        }
        let list: Vec<Sticker> = st.events.with(|l| {
            l.iter()
                // What happens this week; the community page lists the rest.
                .filter(|e| !alone && e.spec.starts_at - now < 7 * 86_400_000)
                .map(|e| {
                    let (icon, _, kind) = community::look(&e.spec);
                    Sticker {
                        id: e.id,
                        kind,
                        icon,
                        title: e.spec.title.clone(),
                        when: community::when_short(&e.spec, now),
                        live: e.spec.starts_at <= now,
                        official: e.by_badge == Some(moto_shared::api::Badge::Official),
                        poster: e.poster.map(community::poster_url),
                        lat: e.spec.place.lat,
                        lng: e.spec.place.lng,
                    }
                })
                .collect()
        });
        map::events(&serde_json::to_string(&list).expect("serializable"));
    });
}

/// Events in view: public ones nearby and my groups' wherever they are.
fn load_events(st: Store) {
    let [s, w, n, e] = map::bounds();
    if n - s > 6.0 || e - w > 6.0 || n == s {
        return;
    }
    spawn_local(async move {
        let path = format!("/events?s={s:.4}&w={w:.4}&n={n:.4}&e={e:.4}");
        if let Ok(l) = api::get::<Vec<Event>>(&path).await {
            st.events.set(l);
        }
    });
}

#[derive(Serialize)]
struct Mark {
    label: String,
    name: String,
    lat: f64,
    lng: f64,
}

/// One route at a time: the one being followed, planned, or shared.
fn draw_routes(st: Store) {
    #[derive(Clone, PartialEq, Default)]
    struct Shown {
        line: String,
        faint: bool,
        stops: Vec<Place>,
        goal: Option<Place>,
    }
    let shown = Memo::new(move |_| {
        if st.track.with(Option::is_some) {
            return Shown::default();
        }
        if let Some(t) = st.trip.get() {
            return Shown {
                line: t.route.line,
                stops: t.stops,
                ..Default::default()
            };
        }
        if let Some(d) = st.draft.get() {
            return Shown {
                line: st.route.get().map(|r| r.route.line).unwrap_or_default(),
                stops: d.stops,
                ..Default::default()
            };
        }
        let Some(g) = st.group() else {
            return Shown::default();
        };
        let (line, mut stops) = g.plan.map(|p| (p.line, p.stops)).unwrap_or_default();
        // The last stop carries the destination's sign.
        stops.pop();
        Shown {
            line,
            faint: true,
            stops,
            goal: g.destination,
        }
    });
    Effect::new(move |_| {
        let s = shown.get();
        let line: Vec<_> = decode(&s.line).iter().map(|p| [p.1, p.0]).collect();
        map::route(&if line.is_empty() {
            String::new()
        } else {
            serde_json::json!({"line": line, "faint": s.faint}).to_string()
        });
        let marks: Vec<_> = s
            .stops
            .into_iter()
            .enumerate()
            .map(|(i, p)| Mark {
                label: (i + 1).to_string(),
                name: p.name,
                lat: p.lat,
                lng: p.lng,
            })
            .collect();
        map::stops(&serde_json::to_string(&marks).expect("serializable"));
        match s.goal {
            Some(d) => map::destination(&d.name, d.lat, d.lng),
            None => map::destination("", 0.0, 0.0),
        }
    });
}

/// Popular roads and where riders speed, in view. `first` explains an empty map.
fn load_roads(st: Store, roads: RwSignal<Vec<HeatCell>>, first: bool) {
    if !st.roads.get_untracked() {
        map::spots("");
        return;
    }
    let [s, w, n, e] = map::bounds();
    if n - s > 3.0 || e - w > 3.0 {
        roads.set(vec![]);
        map::spots("");
        if first {
            st.toast("Perbesar peta untuk melihat jalan populer");
        }
        return;
    }
    spawn_local(async move {
        let path = format!("/heat?s={s:.4}&w={w:.4}&n={n:.4}&e={e:.4}");
        let Ok(r) = api::get::<Vec<HeatCell>>(&path).await else {
            return;
        };
        if first && r.is_empty() {
            st.toast("Belum ada jalan ramai atau rawan ngebut di sini.");
        }
        if st.roads.get_untracked() {
            roads.set(r);
        }
        let Ok(spots) = api::get::<Vec<SpeedSpot>>(&path.replace("/heat", "/speeding")).await
        else {
            return;
        };
        #[derive(Serialize)]
        struct Sign {
            lat: f64,
            lng: f64,
            speeders: i64,
        }
        let signs: Vec<Sign> = spots
            .into_iter()
            .map(|s| Sign {
                lat: s.lat,
                lng: s.lng,
                speeders: s.speeders,
            })
            .collect();
        if st.roads.get_untracked() {
            map::spots(&serde_json::to_string(&signs).expect("serializable"));
        }
    });
}

/// Height of the panel as a pill.
const PILL: f64 = 64.0;

#[component]
pub fn MapTab(following: RwSignal<String>) -> impl IntoView {
    let st = store();
    let panel = NodeRef::<html::Section>::new();
    let body = NodeRef::<html::Div>::new();
    // Top edge of the panel while a finger holds it.
    let drag = RwSignal::new(None::<f64>);
    // Pointer and panel edge when the finger came down; moved far enough.
    let start = StoredValue::new(None::<(f64, f64)>);
    let dragged = StoredValue::new(false);
    let at_top = RwSignal::new(true);
    let height = || {
        window()
            .inner_height()
            .ok()
            .and_then(|h| h.as_f64())
            .unwrap_or(0.0)
    };
    // While dragging, the shape follows the finger.
    let shape = Memo::new(move |_| match drag.get() {
        Some(top) if height() - top < 150.0 => 0,
        Some(_) => st.stop.get().max(1),
        None => st.stop.get(),
    });
    Effect::new(move |_| st.peek.set(shape.get() == 0));
    let down = move |e: PointerEvent| {
        dragged.set_value(false);
        start.set_value(None);
        let held = e
            .target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
            .is_some_and(|t| {
                t.closest(".hold, input, .kinds, .hours")
                    .ok()
                    .flatten()
                    .is_some()
            });
        let Some(p) = panel.get_untracked().filter(|_| !held) else {
            return;
        };
        let wide = window().inner_width().ok().and_then(|w| w.as_f64());
        if wide.is_some_and(|w| w < 900.0) {
            let top = p.get_bounding_client_rect().top();
            start.set_value(Some((e.client_y() as f64, top)));
        }
    };
    let moved = move |e: PointerEvent| {
        let Some((y, top)) = start.get_value() else {
            return;
        };
        let dy = e.client_y() as f64 - y;
        if drag.get_untracked().is_none() {
            if dy.abs() < 8.0 {
                return;
            }
            dragged.set_value(true);
            if let Some(p) = panel.get_untracked() {
                let _ = p.set_pointer_capture(e.pointer_id());
            }
        }
        drag.set(Some((top + dy).clamp(60.0, height() - PILL - 12.0)));
    };
    let up = move |_: PointerEvent| {
        let began = start.get_value();
        start.set_value(None);
        let (Some(top), Some((_, from))) = (drag.get_untracked(), began) else {
            return;
        };
        drag.set(None);
        let h = height();
        let edges = [h - PILL - 12.0, h * 0.54 - 60.0, 66.0];
        let near = |y: f64| {
            (0..3u8)
                .min_by(|a, b| {
                    let d = |i: u8| (edges[i as usize] - y).abs();
                    d(*a).total_cmp(&d(*b))
                })
                .expect("three stops")
        };
        let (was, mut to) = (near(from), near(top));
        // A short flick is enough to reach the next stop.
        if to == was && (top - from).abs() > 36.0 {
            to = if top > from {
                was.saturating_sub(1)
            } else {
                (was + 1).min(2)
            };
        }
        st.stop.set(to);
    };
    // The click that ends a drag is not a tap.
    let tap = move |to: fn(u8) -> u8| {
        if !dragged.get_value() {
            st.stop.update(|s| *s = to(*s));
        }
    };
    let me = move || st.my_id().to_string();
    let to_me = move |_| {
        if map::follow(&me()) {
            return;
        }
        st.toast("Mencari posisimu");
        spawn_local(async move {
            if native::locate(st).await.is_none() {
                return st.toast("Posisimu belum ketemu. Cek izin lokasi dan GPS.");
            }
            set_timeout(
                move || {
                    map::follow(&me());
                },
                std::time::Duration::from_millis(100),
            );
        });
    };
    let navigating = Memo::new(move |_| st.phone.with(|p| p.nav.is_some()));
    let planning = Memo::new(move |_| st.draft.with(Option::is_some));
    view! {
        <div class="map-top">
            <button class="group-pill" on:click=move |_| st.sheet.set(Some(Sheet::Groups))>
                <Icon name="users"/>
                <span>{move || st.group().map(|g| g.name).unwrap_or_else(|| "Pilih grup".into())}</span>
                <Icon name="chevron-down"/>
            </button>
            <span class="map-side">
                <WeatherChip/>
                <Show when=move || st.current.get().is_some()>
                    <button class="round float" aria-label="Pengaturan grup" on:click=move |_| st.sheet.set(Some(Sheet::GroupSettings))>
                        <Icon name="settings"/>
                    </button>
                </Show>
            </span>
        </div>
        <NavBanner/>
        <Show when=move || st.roads.get() && st.track.with(Option::is_none)>
            <div class="heat-legend map-legend">
                <span><i class="busy"></i>"Jalan ramai"</span>
                <span><i class="fast"></i>"Rawan ngebut"</span>
                <strong>"Utamakan keselamatan"</strong>
            </div>
        </Show>
        <Show when=move || st.track.with(Option::is_none) fallback=TrackCard>
            <section
                class=move || {
                    let dragging = if drag.get().is_some() { " dragging" } else { "" };
                    let top = if at_top.get() { " at-top" } else { "" };
                    format!("sheet stop-{}{dragging}{top}", shape.get())
                }
                style:height=move || drag.get().map(|top| format!("calc(100dvh - {top}px - var(--below))")).unwrap_or_default()
                node_ref=panel
                on:pointerdown=down
                on:pointermove=moved
                on:pointerup=up
                on:pointercancel=up
            >
                <div class="map-buttons">
                    <button class="round float" aria-label="Jalan ramai dan rawan ngebut" aria-pressed=move || st.roads.get().to_string() class:on=st.roads on:click=move |_| st.roads.update(|r| *r = !*r)><Icon name="flame"/></button>
                    <button class="round float" aria-label="Tampilkan semua" on:click=move |_| map::fit()><Icon name="maximize"/></button>
                    <button class="round float" class:on=move || following.get() == me() aria-label="Ke posisi saya" on:click=to_me><Icon name="locate-fixed"/></button>
                </div>
                <Pill tap=move || tap(|_| 1)/>
                <button class="grip" aria-label="Besarkan atau kecilkan panel" on:click=move |_| tap(|s| if s == 1 { 2 } else { 1 })><i></i></button>
                <div
                    class="sheet-body"
                    node_ref=body
                    on:scroll=move |_| if let Some(b) = body.get_untracked() { at_top.set(b.scroll_top() <= 0) }
                    on:wheel=move |_| if st.stop.get_untracked() == 1 { st.stop.set(2) }
                >
                    <Show when=move || planning.get() fallback=move || view! {
                        <SosBanner/>
                        <NavPanel/>
                        <RidePanel/>
                        <Show when=move || !navigating.get()><PlanRow/></Show>
                        <Show when=move || st.current.get().is_some() && !navigating.get()><crate::ride_day::MeetupCard/></Show>
                        <Show when=move || st.current.get().is_some()><crate::ride_day::TodayLog/></Show>
                        <Show when=move || st.current.get().is_some() fallback=NoGroup><Members following/></Show>
                    }>
                        <Planner/>
                    </Show>
                </div>
            </section>
        </Show>
    }
}

/// The panel folded away: one line about what matters most right now.
#[component]
fn Pill(tap: impl Fn() + Copy + 'static) -> impl IntoView {
    let st = store();
    let clock = Memo::new(move |_| st.now.get());
    let line = Memo::new(move |_| {
        let (icon, title, sub) = st.phone.with(|p| {
            let group = st.group();
            let seen = |g: &Group| g.members.iter().filter(|m| m.last.is_some()).count();
            if let Some(n) = &p.nav {
                let (at, rest) = nav::left(&n.guide, clock.get());
                return ("navigation", at, rest);
            }
            if let Some(r) = &p.ride {
                let speed = format!("{} km/jam", fmt::num(r.kmh as f64, 0));
                return ("gauge", speed, format!("{} km ditempuh", fmt::km(r.km)));
            }
            if st.draft.with(Option::is_some) {
                return match st.route.get() {
                    Some(r) => (
                        "route",
                        format!("{} km", fmt::km(r.route.km)),
                        fmt::duration((r.route.secs * 1000.0) as i64),
                    ),
                    None => (
                        "route",
                        "Rencana rute".into(),
                        "Tahan jari di peta untuk menaruh titik".into(),
                    ),
                };
            }
            match group {
                Some(g) => {
                    let n = seen(&g);
                    (
                        "users",
                        g.name,
                        format!("{n} dari {} rider di peta", g.members.len()),
                    )
                }
                None => (
                    "navigation",
                    "Ride sendiri".into(),
                    "Geser ke atas untuk mulai riding atau buat grup".into(),
                ),
            }
        });
        (icon, title, sub)
    });
    let navigating = Memo::new(move |_| st.phone.with(|p| p.nav.is_some()));
    view! {
        <div class="pill-row">
            <button class="pill" on:click=move |_| tap()>
                {move || view! { <Icon name=line.get().0/> }}
                <span><b>{move || line.get().1}</b><small>{move || line.get().2}</small></span>
                <Icon name="chevron-up"/>
            </button>
            <Show when=move || navigating.get()>
                <button class="btn small danger" on:click=move |_| nav::stop(st)>"Akhiri"</button>
            </Show>
        </div>
    }
}

#[component]
fn NoGroup() -> impl IntoView {
    let st = store();
    view! {
        <div class="empty">
            <h3>"Ride sendiri atau bareng grup"</h3>
            <p>"Mulai riding untuk merekam ride sendiri: kecepatan, jarak, dan rutenya tersimpan, dan ride asli masuk Hall of Fame. Buat grup kalau mau saling lihat posisi dan ngobrol lewat intercom."</p>
            <div class="row-buttons">
                <button class="btn" on:click=move |_| st.sheet.set(Some(Sheet::NewGroup))><Icon name="plus"/>"Buat grup"</button>
                <button class="btn" on:click=move |_| st.sheet.set(Some(Sheet::JoinGroup))>"Masukkan kode"</button>
            </div>
        </div>
    }
}

fn send_sos(st: Store, on: bool) {
    spawn_local(async move {
        let at = untrack(|| st.at());
        let r = if on {
            api::post::<()>(
                "/sos",
                &SosBody {
                    lat: at.map(|p| p.0),
                    lng: at.map(|p| p.1),
                },
            )
            .await
        } else {
            api::delete("/sos", &()).await
        };
        match r {
            Ok(()) if on && at.is_some() => st.toast("SOS terkirim ke semua grupmu"),
            Ok(()) if on => {
                st.toast("SOS terkirim tanpa lokasi. Bagikan lokasimu supaya mudah ditemukan.")
            }
            Ok(()) => {}
            Err(e) => st.failed(e),
        }
    });
}

#[component]
fn SosBanner() -> impl IntoView {
    let st = store();
    let who = Memo::new(move |_| {
        st.group()
            .map(|g| g.members.into_iter().filter(|m| m.sos).collect::<Vec<_>>())
            .unwrap_or_default()
    });
    let banner = move |m: Member| {
        let me = m.id == st.my_id();
        let at = m.last.as_ref().map(|l| (l.pos.lat, l.pos.lng));
        let text = if me {
            "SOS kamu aktif".to_string()
        } else {
            format!("{} butuh bantuan", m.name)
        };
        view! {
            <div class="sos-banner" role="alert">
                <Icon name="triangle-alert"/>
                <b>{text}</b>
                {me.then(|| view! { <button class="btn small" on:click=move |_| send_sos(st, false)>"Sudah aman"</button> })}
                {at.filter(|_| !me).map(|(lat, lng)| view! {
                    <button class="btn small" on:click=move |_| map::fly_to(lat, lng)>"Lihat"</button>
                    <button class="btn small" on:click={
                        let name = m.name.clone();
                        move |_| planner::open(st, Some(Place { name: name.clone(), lat, lng }))
                    }>"Rute"</button>
                })}
            </div>
        }
    };
    view! { <For each=move || who.get() key=|m| (m.id, m.last.is_some()) children=banner/> }
}

#[component]
fn RidePanel() -> impl IntoView {
    let st = store();
    let ride = Memo::new(move |_| st.phone.with(|p| p.ride.clone()));
    let riding = Memo::new(move |_| ride.with(Option::is_some));
    let is_native = Memo::new(move |_| st.phone.with(|p| p.native));
    let starting = Memo::new(move |_| st.phone.with(|p| p.starting));
    let outdated = RwSignal::new(false);
    if let Some(mine) = untrack(|| st.phone.with(|p| p.version.clone())) {
        spawn_local(async move {
            outdated.set(api::latest_app().await.is_some_and(|v| v != mine));
        });
    }
    let sharing = Memo::new(move |_| st.phone.with(|p| p.sharing));
    let uploading = Memo::new(move |_| st.phone.with(|p| p.uploading > 0));
    // Fastest moment of the ride on screen, from the phone's own readings.
    let top = RwSignal::new(0.0f32);
    Effect::new(move |_| match ride.get() {
        Some(r) => top.update(|t| *t = t.max(r.kmh)),
        None => top.set(0.0),
    });
    // Once a ride is over and uploaded, its summary takes the screen.
    let since = StoredValue::new(None::<i64>);
    let summary = StoredValue::new(None::<i64>);
    Effect::new(move |_| match ride.get() {
        Some(r) => since.set_value(Some(r.since)),
        None => summary.set_value(since.try_update_value(Option::take).flatten()),
    });
    Effect::new(move |_| {
        if uploading.get() || riding.get() {
            return;
        }
        let Some(from) = summary.get_value() else {
            return;
        };
        spawn_local(async move {
            let Ok(rides) = api::get::<Vec<Ride>>("/rides").await else {
                return;
            };
            // The phone and the server start the clock a moment apart.
            let Some(r) = rides
                .into_iter()
                .find(|r| r.finished && r.started_at > from - 120_000)
            else {
                return;
            };
            summary.set_value(None);
            if let Ok(t) = api::get::<RideTrack>(&format!("/rides/{}", r.id)).await {
                st.track_return.set(None);
                st.track.set(Some(t));
            }
        });
    });
    let clock = RwSignal::new(fmt::now());
    let tick = set_interval_with_handle(
        move || clock.set(fmt::now()),
        std::time::Duration::from_secs(1),
    )
    .ok();
    on_cleanup(move || {
        if let Some(t) = tick {
            t.clear()
        }
    });
    let in_voice = move || st.phone.with(|p| p.voice.is_some());
    let in_room = move || {
        st.current
            .get()
            .and_then(|g| st.rooms.with(|r| r.get(&g).map(Vec::len)))
            .unwrap_or(0)
    };
    let occupied = move || in_room() > 0;
    let grouped = Memo::new(move |_| st.current.get().is_some());
    view! {
        {move || st.phone.with(|p| p.problem.clone()).map(|t| view! {
            <button class="notice warn" on:click=move |_| native::fix_problem()>
                <Icon name="triangle-alert"/><span>{t}</span><Icon name="chevron-right"/>
            </button>
        })}
        <Show when=move || outdated.get() && !riding.get()>
            <a class="notice" href="/mototrack.apk"><Icon name="download"/><span>"Versi baru MotoTrack tersedia. Ketuk untuk memasang."</span></a>
        </Show>
        <Show when=move || riding.get()>
            <div class="hud">
                <div class="hud-speed">
                    <b>{move || ride.get().map(|r| fmt::num(r.kmh as f64, 0))}</b><span>"km/jam"</span>
                </div>
                <dl>
                    <div><dt>"Jarak"</dt><dd>{move || ride.get().map(|r| fmt::km(r.km))}" km"</dd></div>
                    <div><dt>"Waktu"</dt><dd>{move || ride.get().map(|r| fmt::clock(clock.get() - r.since))}</dd></div>
                    <div><dt>"Tercepat"</dt><dd>{move || fmt::num(top.get() as f64, 0)}" km/jam"</dd></div>
                </dl>
            </div>
            <Show when=move || ride.get().is_some_and(|r| r.mock)>
                <p class="notice bad"><Icon name="shield-alert"/><span>"Lokasi palsu terdeteksi. Ride ini tidak akan dihitung."</span></p>
            </Show>
        </Show>
        <div class="actions">
            {move || if riding.get() {
                view! {
                    <HoldButton class="btn big dark" label="Tahan untuk selesai" action=native::stop_ride>
                        <Icon name="square"/>"Tahan untuk selesai"
                    </HoldButton>
                }.into_any()
            } else if is_native.get() {
                view! { <button class="btn primary big" disabled=starting on:click=move |_| native::start_ride()><Icon name="navigation"/>{move || if starting.get() { "Menyiapkan" } else { "Mulai riding" }}</button> }.into_any()
            } else if grouped.get() {
                view! {
                    <button class="btn big" class:primary=move || !sharing.get() on:click=move |_| native::share(st, !sharing.get_untracked())>
                        {move || if sharing.get() { "Berhenti bagikan" } else { "Bagikan lokasi" }}
                    </button>
                }.into_any()
            } else {
                ().into_any()
            }}
            <Show when=move || grouped.get()>
                <button
                    class="btn big square"
                    class:live=in_voice
                    aria-label="Intercom"
                    on:click=move |_| st.sheet.set(Some(Sheet::Intercom))
                >
                    <Icon name="headphones"/>
                    <Show when=occupied><em>{in_room}</em></Show>
                </button>
                <HoldButton class="btn big square sos" ms=1500 label="Tahan untuk kirim SOS" action=move || send_sos(st, true)>"SOS"</HoldButton>
            </Show>
        </div>
        <Show when=move || is_native.get() && !riding.get() && grouped.get()>
            <Toggle
                label="Bagikan lokasi"
                hint="Tampil di peta grup walau tidak sedang riding"
                on=sharing
                set=move |on| native::share(st, on)
            />
        </Show>
        <Show when=move || uploading.get()>
            <p class="notice"><Icon name="route"/><span>"Ride terakhir sedang dikirim. Tetap aman walau sinyal hilang."</span></p>
        </Show>
        <Show when=move || !is_native.get()>
            <p class="hint">"Rekam ride, intercom dengan layar mati, dan Hall of Fame butuh "<a href="/mototrack.apk" download>"aplikasi Android"</a>"."</p>
        </Show>
    }
}

#[component]
fn Members(following: RwSignal<String>) -> impl IntoView {
    let st = store();
    let ids = Memo::new(move |_| {
        let me = st.my_id();
        let mut m = st.group().map(|g| g.members).unwrap_or_default();
        // Help first, then me, then whoever is visible.
        m.sort_by_key(|m| (!m.sos, m.id != me, m.last.is_none(), m.name.clone()));
        m.into_iter().map(|m| m.id).collect::<Vec<_>>()
    });
    view! {
        <h3>"Rider "<small>{move || ids.with(Vec::len)}</small></h3>
        <ul class="members">
            <For each=move || ids.get() key=|id| *id let:id><MemberRow id following/></For>
        </ul>
        <button class="btn" on:click=move |_| share_code(st)><Icon name="share-2"/>"Undang teman"</button>
    }
}

#[component]
fn MemberRow(id: Uuid, following: RwSignal<String>) -> impl IntoView {
    let st = store();
    let m = Memo::new(move |_| {
        st.group()
            .and_then(|g| g.members.into_iter().find(|m| m.id == id))
    });
    let last = Memo::new(move |_| m.get().and_then(|m| m.last));
    let face = Memo::new(move |_| {
        m.get()
            .map(|m| (m.avatar, m.bike_photo, m.bike_brand, m.name))
    });
    let talking = move || {
        st.phone.with(|p| {
            p.voice.as_ref().is_some_and(|v| {
                if id == st.my_id() {
                    v.mic
                } else {
                    v.talking.contains(&id)
                }
            })
        })
    };
    let status = Memo::new(move |_| match last.get() {
        None => ("Lokasi tidak dibagikan".to_string(), false),
        Some(l) if st.now.get() - l.at > STALE_MS => (
            format!("Terakhir terlihat {}", fmt::ago(l.at, st.now.get())),
            false,
        ),
        Some(l) if l.pos.speed_kmh >= 5.0 => (
            format!("{} km/jam", fmt::num(l.pos.speed_kmh as f64, 0)),
            true,
        ),
        Some(l) if l.pos.riding => ("Berhenti sebentar".into(), true),
        Some(_) => ("Diam di tempat".into(), false),
    });
    let battery = Memo::new(move |_| {
        last.get()
            .and_then(|l| l.pos.battery.map(|b| (b, l.pos.charging)))
    });
    let verified = Memo::new(move |_| last.get().map(|l| l.verified));
    view! {
        <li>
            <button
                class="member"
                class:sos=move || m.get().is_some_and(|m| m.sos)
                class:followed=move || following.get() == id.to_string()
                on:click=move |_| if !map::follow(&id.to_string()) { st.toast("Rider ini sedang tidak membagikan lokasi") }
            >
                <span class="avatar" class:talking=talking>
                    {move || face.get().map(|(avatar, bike_photo, brand, name)| view! { <Face avatar bike_photo brand name/> })}
                </span>
                <span class="member-text">
                    <b>
                        {move || m.get().map(|m| m.name)}
                        {move || (id == st.my_id()).then_some(" (kamu)")}
                        {move || m.get().and_then(|m| m.badge).map(|b| view! { <crate::community::Mark badge=b/> })}
                        <Show when=move || m.get().is_some_and(|m| m.owner)><Icon name="crown"/></Show>
                    </b>
                    {move || m.get().and_then(|m| m.titles.first().copied()).map(|b| view! { <crate::community::TitleChip board=b/> })}
                    <small>{move || m.get().and_then(|m| m.bike_model)}</small>
                    <small class="state" class:moving=move || status.get().1>{move || status.get().0}</small>
                </span>
                <span class="member-side">
                    {move || m.get().and_then(|m| m.plate).map(|p| view! { <Plate text=p/> })}
                    <span class="member-meta">
                        {move || verified.get().map(|ok| {
                            let (class, icon, title) = if ok { ("ok", "shield-check", "Lokasi terverifikasi") } else { ("unsure", "shield-alert", "Lokasi belum terverifikasi") };
                            view! { <span class=class title=title role="img" aria-label=title><Icon name=icon/></span> }
                        })}
                        {move || battery.get().map(|(b, charging)| {
                            let icon = if charging { "battery-charging" } else if b <= 20 { "battery-low" } else { "battery" };
                            view! { <span class:low=b <= 20><Icon name=icon/>{b}"%"</span> }
                        })}
                    </span>
                </span>
            </button>
        </li>
    }
}

pub fn share_code(st: Store) {
    let Some(g) = untrack(|| st.group()) else {
        return;
    };
    let origin = window().location().origin().unwrap_or_default();
    let text = format!(
        "Gabung grup riding \"{}\" di MotoTrack. Kode: {}\n{origin}/?kode={}",
        g.name, g.code, g.code
    );
    if native::share_text(&text) {
        return;
    }
    let nav = window().navigator();
    let data = js_sys::Object::new();
    js_sys::Reflect::set(&data, &"text".into(), &text.clone().into()).ok();
    if let Some(f) = js_sys::Reflect::get(&nav, &"share".into())
        .ok()
        .and_then(|f| f.dyn_into::<js_sys::Function>().ok())
    {
        let _ = f.call1(&nav, &data);
        return;
    }
    spawn_local(async move {
        let copied = wasm_bindgen_futures::JsFuture::from(
            window().navigator().clipboard().write_text(&text),
        )
        .await;
        st.toast(if copied.is_ok() {
            "Undangan disalin".into()
        } else {
            format!("Kode grup: {}", g.code)
        });
    });
}

/// Shown instead of the sheet while looking at a recorded ride.
#[component]
fn TrackCard() -> impl IntoView {
    let st = store();
    let close = move |_| {
        st.track.set(None);
        if let Some(t) = st.track_return.get_untracked() {
            st.tab.set(t);
        }
    };
    view! {
        <section class="sheet track-card">
            {move || st.track.get().map(|t| {
                let r = t.ride;
                view! {
                    <header>
                        <div><h2>{fmt::km(r.distance_km)}" km"</h2><small>{fmt::date(r.started_at)}", "{fmt::time(r.started_at)}</small></div>
                        <button class="round" aria-label="Tutup" on:click=close><Icon name="x"/></button>
                    </header>
                    <dl class="stats">
                        <div><dt>"Waktu jalan"</dt><dd>{fmt::duration(r.moving_ms)}</dd></div>
                        <div><dt>"Rata-rata"</dt><dd>{fmt::num(r.avg_speed_kmh as f64, 0)}" km/jam"</dd></div>
                        <div><dt>"Tercepat"</dt><dd>{fmt::num(r.max_speed_kmh as f64, 0)}" km/jam"</dd></div>
                    </dl>
                    <p class=format!("verdict {}", match r.verdict { moto_shared::trust::Verdict::Verified => "ok", moto_shared::trust::Verdict::Unranked => "unsure", _ => "bad" })>
                        {r.verdict.label()}
                    </p>
                    {t.line.is_empty().then(|| view! { <p class="hint">"Tidak ada titik GPS yang tercatat."</p> })}
                }
            })}
        </section>
    }
}
