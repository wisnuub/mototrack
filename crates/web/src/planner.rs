//! Route planner: several stops, riding time, weather on the way, and from
//! there into navigation, the group or the saved routes.

use crate::{
    api, fmt, map, native, nav,
    places::{self, Hit, KINDS},
    store::{Sheet, Store, Tab, store},
    ui::*,
    weather::{self, Forecast},
};
use leptos::prelude::*;
use moto_shared::{api::*, geo::distance_m, route::*};
use uuid::Uuid;
use wasm_bindgen_futures::spawn_local;

type Point = (f64, f64);

/// A route being put together.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Draft {
    /// None starts at the rider.
    pub from: Option<Place>,
    pub stops: Vec<Place>,
    /// None leaves now.
    pub depart: Option<i64>,
}

/// What a computed route depends on: the fixed start, if any, and the stops.
type Key = (Option<Point>, Vec<Point>);

#[derive(Debug, Clone, PartialEq)]
pub struct Routed {
    key: Key,
    pub route: Route,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    From,
    Stop,
}

fn spot(p: &Place) -> Point {
    (p.lat, p.lng)
}

impl Draft {
    fn key(&self) -> Key {
        (
            self.from.as_ref().map(spot),
            self.stops.iter().map(spot).collect(),
        )
    }
    fn name(&self) -> String {
        let short = |p: &Place| p.name.chars().take(26).collect::<String>();
        match (self.from.as_ref().or(self.stops.first()), self.stops.last()) {
            (Some(a), Some(b)) if a != b => format!("{} ke {}", short(a), short(b)),
            (_, Some(b)) => format!("Ke {}", short(b)),
            _ => "Rute".into(),
        }
    }
}

/// Opens the planner, optionally with a destination already in it.
pub fn open(st: Store, to: Option<Place>) {
    st.draft.set(Some(Draft {
        stops: to.into_iter().collect(),
        ..Default::default()
    }));
    show(st);
}

fn open_plan(st: Store, p: Plan, from_me: bool) {
    let mut stops = p.stops;
    let from = (!from_me && stops.len() > 1).then(|| stops.remove(0));
    st.draft.set(Some(Draft {
        from,
        stops,
        depart: None,
    }));
    show(st);
}

fn show(st: Store) {
    st.track.set(None);
    st.sheet.set(None);
    st.tab.set(Tab::Map);
    st.stop.set(1);
}

fn close(st: Store) {
    st.draft.set(None);
    st.route.set(None);
}

fn add(st: Store, slot: Slot, p: Place) {
    let full = st.draft.with_untracked(|d| {
        slot == Slot::Stop && d.as_ref().is_some_and(|d| d.stops.len() + 1 >= MAX_STOPS)
    });
    if full {
        return st.toast("Sudah maksimal. Hapus satu titik dulu.");
    }
    st.draft.update(|d| {
        let d = d.get_or_insert_default();
        match slot {
            Slot::From => d.from = Some(p),
            Slot::Stop => d.stops.push(p),
        }
    });
    st.sheet.set(None);
}

/// A finger held on the map: another stop while planning, a menu otherwise.
pub fn held(st: Store, lat: f64, lng: f64) {
    if st.draft.with_untracked(Option::is_none) {
        st.sheet.set(Some(Sheet::Point(lat, lng)));
        return;
    }
    spawn_local(async move {
        let p = named(lat, lng).await.0;
        st.toast(format!("{} ditambahkan", p.name));
        add(st, Slot::Stop, p);
    });
}

async fn named(lat: f64, lng: f64) -> Hit {
    places::name_of(lat, lng).await.unwrap_or_else(|| {
        let name = "Titik di peta".into();
        (Place { name, lat, lng }, String::new())
    })
}

/// Computes the route whenever the stops change. `error` says why not.
async fn compute(st: Store, key: Key, error: RwSignal<Option<String>>) {
    let start = match key.0 {
        Some(p) => Some(p),
        None => native::locate(st).await,
    };
    let current = || st.draft.with_untracked(|d| d.as_ref().map(Draft::key)) == Some(key.clone());
    if !current() {
        return;
    }
    let Some(start) = start else {
        st.route.set(None);
        error.try_set(Some(
            "Posisimu tidak ketemu. Nyalakan GPS, atau ketuk \"Lokasi saya\" untuk pilih titik awal."
                .into(),
        ));
        return;
    };
    let points = std::iter::once(start).chain(key.1.clone()).collect();
    let r: api::Res<Route> = api::post(
        "/route",
        &RouteQuery {
            points,
            live: false,
        },
    )
    .await;
    if !current() {
        return;
    }
    match r {
        Ok(route) => {
            error.try_set(None);
            st.route.set(Some(Routed { key, route }));
            set_timeout(map::fit, std::time::Duration::from_millis(80));
        }
        Err(e) => {
            st.route.set(None);
            error.try_set(Some(e.text));
        }
    }
}

fn google_maps(route: &Route, stops: &[Place]) -> String {
    let start = decode(&route.line).first().copied().unwrap_or_default();
    let (last, via) = stops.split_last().expect("has stops");
    let mut url = format!(
        "https://www.google.com/maps/dir/?api=1&travelmode=two-wheeler&origin={},{}&destination={},{}",
        start.0, start.1, last.lat, last.lng
    );
    if !via.is_empty() {
        let via: Vec<_> = via.iter().map(|p| format!("{},{}", p.lat, p.lng)).collect();
        url += &format!("&waypoints={}", via.join("%7C"));
    }
    url
}

/// Local time for `<input type="datetime-local">`, and back.
fn to_input(at: i64) -> String {
    let d = js_sys::Date::new(&(at as f64).into());
    format!(
        "{}-{:02}-{:02}T{:02}:{:02}",
        d.get_full_year(),
        d.get_month() + 1,
        d.get_date(),
        d.get_hours(),
        d.get_minutes()
    )
}
fn from_input(s: &str) -> Option<i64> {
    let at = js_sys::Date::parse(s);
    at.is_finite().then_some(at as i64)
}

#[component]
pub fn Planner() -> impl IntoView {
    let st = store();
    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let key = Memo::new(move |_| st.draft.with(|d| d.as_ref().map(Draft::key)));
    Effect::new(move |_| {
        let Some(key) = key.get().filter(|k| !k.1.is_empty()) else {
            error.set(None);
            return st.route.set(None);
        };
        if st
            .route
            .with_untracked(|r| r.as_ref().is_some_and(|r| r.key == key))
        {
            return;
        }
        busy.set(true);
        spawn_local(async move {
            let mine = Some(key.clone());
            compute(st, key, error).await;
            // A newer change is still being worked on.
            if st.draft.with_untracked(|d| d.as_ref().map(Draft::key)) == mine {
                busy.try_set(false);
            }
        });
    });

    let sky = RwSignal::new(Vec::<Forecast>::new());
    let legs = Memo::new(move |_| {
        st.route
            .with(|r| r.as_ref().map(|r| (r.key.1.clone(), r.route.legs.clone())))
    });
    Effect::new(move |_| {
        sky.set(vec![]);
        if let Some((points, _)) = legs.get() {
            spawn_local(async move {
                if let Some(f) = weather::forecast(&points).await {
                    sky.try_set(f);
                }
            });
        }
    });
    let leaving = Memo::new(move |_| {
        st.draft
            .with(|d| d.as_ref().and_then(|d| d.depart))
            .unwrap_or_else(|| st.now.get())
    });
    // Arrival and weather at each stop.
    let due = Memo::new(move |_| {
        let (_, legs) = legs.get()?;
        let mut at = leaving.get();
        Some(
            legs.iter()
                .enumerate()
                .map(|(i, l)| {
                    at += (l.secs * 1000.0) as i64;
                    let hour = sky.with(|s| s.get(i).and_then(|f| weather::at(f, at)));
                    (at, hour)
                })
                .collect::<Vec<_>>(),
        )
    });
    let empty = Memo::new(move |_| key.with(|k| k.as_ref().is_none_or(|k| k.1.is_empty())));
    let pick = move |s: Slot| st.sheet.set(Some(Sheet::Pick(s)));
    let edit = move |f: &dyn Fn(&mut Draft)| {
        st.draft.update(|d| {
            if let Some(d) = d {
                f(d)
            }
        })
    };
    let names = Memo::new(move |_| {
        st.draft
            .with(|d| d.as_ref().map(|d| d.stops.clone()))
            .unwrap_or_default()
    });
    let row = move |(i, p): (usize, Place)| {
        let many = names.with(Vec::len) > 1;
        let when = move || {
            let (at, hour) = due.get()?.get(i).copied()?;
            Some(view! {
                <small class="due">
                    {fmt::time(at)}
                    {hour.map(|h| view! { <span class:wet=h.wet()><Icon name=h.icon()/>{fmt::num(h.temp, 0)}"°"{h.wet().then(|| format!(", hujan {}%", h.rain))}</span> })}
                </small>
            })
        };
        view! {
            <li>
                <i>{i + 1}</i>
                <span class="row-text"><b>{p.name}</b>{when}</span>
                {(many && i > 0).then(|| view! {
                    <button class="round" aria-label="Naikkan" on:click=move |_| edit(&|d| d.stops.swap(i, i - 1))><Icon name="chevron-up"/></button>
                })}
                <button class="round" aria-label="Hapus titik" on:click=move |_| edit(&|d| { d.stops.remove(i); })><Icon name="x"/></button>
            </li>
        }
    };
    let rain = move || {
        let (i, at, h) = due
            .get()?
            .into_iter()
            .enumerate()
            .filter_map(|(i, (at, h))| Some((i, at, h?)))
            .find(|(_, _, h)| h.wet())?;
        let name = names.with(|n| n.get(i).map(|p| p.name.clone()))?;
        Some(view! {
            <p class="notice warn"><Icon name="cloud-rain"/><span>{format!("Kemungkinan hujan {}% di {name} sekitar {}. Siapkan jas hujan.", h.rain, fmt::time(at))}</span></p>
        })
    };
    let summary = move || {
        let r = st.route.get()?.route;
        let arrive = leaving.get() + (r.secs * 1000.0) as i64;
        Some(view! {
            <div class="trip">
                <b>{fmt::km(r.km)}" km"</b>
                <span>{fmt::duration((r.secs * 1000.0) as i64)}<small>"Sampai "{fmt::time(arrive)}", tanpa tol"</small></span>
            </div>
        })
    };
    view! {
        <header class="plan-head">
            <h2>"Rencana rute"</h2>
            <button class="round" aria-label="Tutup rencana rute" on:click=move |_| close(st)><Icon name="x"/></button>
        </header>
        <ol class="stops">
            <li>
                <i class="me"></i>
                <button class="row-text" on:click=move |_| pick(Slot::From)>
                    <b>{move || st.draft.with(|d| d.as_ref().and_then(|d| d.from.as_ref()).map_or("Lokasi saya".to_string(), |f| f.name.clone()))}</b>
                </button>
            </li>
            {move || names.get().into_iter().enumerate().map(row).collect_view()}
            <li>
                <i class="add"><Icon name="plus"/></i>
                <button class="row-text" on:click=move |_| pick(Slot::Stop)>
                    <b class="ask">{move || if empty.get() { "Mau ke mana?" } else { "Tambah titik" }}</b>
                </button>
            </li>
        </ol>
        <Show when=move || busy.get()><p class="hint" role="status">"Mencari rute"</p></Show>
        {move || error.get().filter(|_| !busy.get()).map(|e| view! { <p class="notice warn"><Icon name="triangle-alert"/><span>{e}</span></p> })}
        {summary}
        {rain}
        <Show when=move || st.route.with(Option::is_some)><Actions/></Show>
        <Show when=move || empty.get()><Saved/></Show>
    }
}

/// What to do with the finished route.
#[component]
fn Actions() -> impl IntoView {
    let st = store();
    let busy = RwSignal::new(false);
    let is_native = Memo::new(move |_| st.phone.with(|p| p.native));
    let riding = Memo::new(move |_| st.phone.with(|p| p.ride.is_some()));
    let record = RwSignal::new(true);
    let now = move || Some((st.draft.get_untracked()?, st.route.get_untracked()?.route));
    let go = move |_| {
        let Some((draft, route)) = now() else { return };
        busy.set(true);
        spawn_local(async move {
            let r = trip_from_here(st, draft, route).await;
            busy.try_set(false);
            match r {
                Ok(t) => {
                    nav::start(st, t);
                    if is_native.get_untracked()
                        && record.get_untracked()
                        && !riding.get_untracked()
                    {
                        native::start_ride();
                    }
                }
                Err(e) => st.toast(e),
            }
        });
    };
    let share = move |_| {
        let (Some((draft, _)), Some(g)) = (now(), st.current.get_untracked()) else {
            return;
        };
        busy.set(true);
        spawn_local(async move {
            let name = draft.name();
            let mut stops: Vec<Place> = draft.from.into_iter().chain(draft.stops).collect();
            let r: api::Res<Group> = if stops.len() > 1 {
                let b = NewPlan { name, stops };
                api::put(&format!("/groups/{g}/plan"), &b).await
            } else {
                let b = GroupPatch {
                    destination: Some(stops.pop()),
                    ..Default::default()
                };
                api::patch(&format!("/groups/{g}"), &b).await
            };
            busy.try_set(false);
            match r {
                Ok(g) => {
                    st.toast(format!("Rute dibagikan ke {}", g.name));
                    st.put_group(g);
                    close(st);
                }
                Err(e) => st.failed(e),
            }
        });
    };
    let save = move |_| {
        let Some((draft, route)) = now() else { return };
        busy.set(true);
        spawn_local(async move {
            let name = draft.name();
            // A saved route keeps its own start, so it looks the same later.
            let from = match draft.from {
                Some(f) => f,
                None => {
                    let at = decode(&route.line).first().copied().unwrap_or_default();
                    named(at.0, at.1).await.0
                }
            };
            let stops = std::iter::once(from).chain(draft.stops).collect();
            let r: api::Res<Plan> = api::post("/plans", &NewPlan { name, stops }).await;
            busy.try_set(false);
            match r {
                Ok(p) => st.toast(format!("Tersimpan: {}", p.name)),
                Err(e) => st.failed(e),
            }
        });
    };
    let depart = move || {
        st.draft
            .with(|d| d.as_ref().and_then(|d| d.depart))
            .map(to_input)
            .unwrap_or_default()
    };
    let set_depart = move |v: Option<i64>| {
        st.draft.update(|d| {
            if let Some(d) = d {
                d.depart = v
            }
        })
    };
    view! {
        <button class="btn primary big" disabled=busy on:click=go><Icon name="navigation"/>"Mulai navigasi"</button>
        <Show when=move || is_native.get() && !riding.get()>
            <Toggle label="Rekam sebagai ride" hint="Masuk riwayat, jarak motor, dan Hall of Fame" on=record set=move |on| record.set(on)/>
        </Show>
        <div class="row-buttons">
            <Show when=move || st.current.get().is_some()>
                <button class="btn" disabled=busy on:click=share><Icon name="users"/>"Bagikan ke grup"</button>
            </Show>
            <button class="btn" disabled=busy on:click=save><Icon name="bookmark"/>"Simpan"</button>
            {move || now().filter(|n| !n.0.stops.is_empty()).map(|(d, r)| view! {
                <a class="btn" target="_blank" rel="noopener" href=google_maps(&r, &d.stops)><Icon name="external-link"/>"Google Maps"</a>
            })}
        </div>
        <label class="field">
            <span>"Waktu berangkat"</span>
            <span class="depart">
                <input type="datetime-local" prop:value=depart on:input=move |e| set_depart(from_input(&event_target_value(&e)))/>
                <Show when=move || !depart().is_empty()><button class="btn" on:click=move |_| set_depart(None)>"Sekarang"</button></Show>
            </span>
            <small>"Untuk jam sampai dan cuaca di tiap titik. Kosong berarti berangkat sekarang."</small>
        </label>
    }
}

/// Navigation starts where the rider is, whatever start was planned.
async fn trip_from_here(st: Store, d: Draft, route: Route) -> Result<Trip, String> {
    let me = native::locate(st)
        .await
        .ok_or("Posisimu belum ketemu. Nyalakan GPS lalu coba lagi.")?;
    let stops: Vec<Place> = d
        .from
        .into_iter()
        .filter(|f| distance_m(me, spot(f)) > 150.0)
        .chain(d.stops.iter().cloned())
        .collect();
    let start = decode(&route.line).first().copied().unwrap_or_default();
    if stops.len() == d.stops.len() && distance_m(me, start) < 100.0 {
        return Ok(Trip { route, stops });
    }
    let points = std::iter::once(me).chain(stops.iter().map(spot)).collect();
    let route: api::Res<Route> = api::post(
        "/route",
        &RouteQuery {
            points,
            live: false,
        },
    )
    .await;
    route.map(|route| Trip { route, stops }).map_err(|e| e.text)
}

#[component]
fn Saved() -> impl IntoView {
    let st = store();
    let plans = RwSignal::new(None::<Vec<Plan>>);
    spawn_local(async move {
        if let Ok(p) = api::get("/plans").await {
            plans.try_set(Some(p));
        }
    });
    let forget = move |id: Uuid| {
        spawn_local(async move {
            match api::delete(&format!("/plans/{id}"), &()).await {
                Ok(()) => drop(plans.try_update(|p| {
                    if let Some(p) = p {
                        p.retain(|p| p.id != id)
                    }
                })),
                Err(e) => st.failed(e),
            }
        })
    };
    let row = move |p: Plan| {
        let (id, name) = (p.id, p.name.clone());
        let detail = format!(
            "{} km, {}",
            fmt::km(p.km),
            fmt::duration((p.secs * 1000.0) as i64)
        );
        let p = StoredValue::new(p);
        view! {
            <li class="row">
                <Icon name="bookmark"/>
                <button class="row-text" on:click=move |_| open_plan(st, p.get_value(), false)><b>{name}</b><small>{detail}</small></button>
                <ConfirmButton class="round" label="Hapus rute" action=move || forget(id)/>
            </li>
        }
    };
    view! {
        <p class="hint">"Cari tempat, atau tahan jari di peta untuk menaruh titik."</p>
        {move || plans.get().filter(|p| !p.is_empty()).map(|p| view! {
            <h3>"Rute tersimpan"</h3>
            <ul class="list">{p.into_iter().map(row).collect_view()}</ul>
        })}
    }
}

// ---- Dialogs ----

#[component]
pub fn PickPlace(which: Slot) -> impl IntoView {
    let st = store();
    let query = RwSignal::new(String::new());
    let kind = RwSignal::new(None::<usize>);
    let found = RwSignal::new(None::<Vec<Hit>>);
    let busy = RwSignal::new(false);
    // Only the newest search may answer.
    let turn = StoredValue::new(0u32);
    let run = move || {
        turn.update_value(|t| *t += 1);
        let (mine, q) = (turn.get_value(), query.get_untracked().trim().to_string());
        let k = kind.get_untracked();
        if k.is_none() && q.chars().count() < 3 {
            busy.set(false);
            return found.set(None);
        }
        busy.set(true);
        spawn_local(async move {
            // Wait for a pause in typing.
            gloo_timers::future::TimeoutFuture::new(if k.is_some() { 0 } else { 400 }).await;
            if turn.try_get_value() != Some(mine) {
                return;
            }
            let r = match k {
                Some(k) => places::nearby(k).await,
                None => places::find(&q).await,
            };
            if turn.try_get_value() != Some(mine) {
                return;
            }
            busy.set(false);
            if r.is_none() {
                st.toast("Pencarian tempat sedang tidak bisa dipakai. Tahan di peta untuk memilih titik.");
            }
            found.set(r);
        });
    };
    let row = move |(p, area): Hit| {
        let (title, place) = (p.name.clone(), StoredValue::new(p));
        view! {
            <li><button class="row" on:click=move |_| add(st, which, place.get_value())>
                <Icon name="map-pin"/><span class="row-text"><b>{title}</b><small>{area}</small></span>
            </button></li>
        }
    };
    view! {
        <label class="search">
            <Icon name="search"/>
            <input type="search" placeholder="Nama tempat atau jalan" aria-label="Cari tempat" autocomplete="off" autofocus
                prop:value=query
                on:input=move |e| { query.set(event_target_value(&e)); kind.set(None); run() }/>
        </label>
        {(which == Slot::From).then(|| view! {
            <button class="row" on:click=move |_| { st.draft.update(|d| if let Some(d) = d { d.from = None }); st.sheet.set(None) }>
                <Icon name="locate-fixed"/><span class="row-text"><b>"Lokasi saya"</b></span>
            </button>
        })}
        <div class="kinds">
            {KINDS.iter().enumerate().map(|(i, (label, icon, _))| view! {
                <button aria-pressed=move || (kind.get() == Some(i)).to_string() on:click=move |_| { kind.set(Some(i)); query.set(String::new()); run() }>
                    <Icon name=icon/>{*label}
                </button>
            }).collect_view()}
        </div>
        <Show when=move || busy.get()><p class="hint" role="status">"Mencari"</p></Show>
        <ul class="list">
            {move || found.get().map(|f| match f.is_empty() {
                true => view! { <li class="hint">"Tidak ketemu. Coba nama lain, atau tahan jari di peta."</li> }.into_any(),
                false => f.into_iter().map(row).collect_view().into_any(),
            })}
        </ul>
        <Show when=move || kind.get().is_some() && found.get().is_some()>
            <p class="hint">"Jarak dihitung dari tengah peta."</p>
        </Show>
    }
}

/// Menu for a spot held on the map.
#[component]
pub fn PointMenu(lat: f64, lng: f64) -> impl IntoView {
    let st = store();
    let name = RwSignal::new(String::new());
    let area = RwSignal::new(String::new());
    spawn_local(async move {
        let (p, a) = named(lat, lng).await;
        // Unless something was typed in the meantime.
        if name.try_with_untracked(String::is_empty) == Some(true) {
            name.set(p.name);
            area.set(a);
        }
    });
    let place = move || Place {
        name: Some(name.get_untracked().trim().to_string())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "Titik di peta".into()),
        lat,
        lng,
    };
    view! {
        <Field label="Nama titik" value=name max=80/>
        <p class="hint">{area}</p>
        <button class="btn primary big" on:click=move |_| open(st, Some(place()))><Icon name="route"/>"Rute ke sini"</button>
        <Show when=move || st.current.get().is_some()>
            <button class="btn big" on:click=move |_| set_goal(st, Some(place()))><Icon name="flag"/>"Jadikan tujuan grup"</button>
            <button class="btn big" on:click=move |_| st.sheet.set(Some(Sheet::Meetup(Some(place()))))><Icon name="map-pin"/>{crate::i18n::t("Jadikan titik kumpul", "Make it the meeting point")}</button>
        </Show>
        <div class="row-buttons">
            <button class="btn big" on:click=move |_| st.sheet.set(Some(Sheet::NewEvent(Some(place()), false)))><Icon name="calendar"/>"Buat acara"</button>
            <button class="btn big" on:click=move |_| st.sheet.set(Some(Sheet::NewEvent(Some(place()), true)))><Icon name="triangle-alert"/>"Info jalan"</button>
        </div>
    }
}

fn set_goal(st: Store, d: Option<Place>) {
    let Some(id) = st.current.get_untracked() else {
        return;
    };
    spawn_local(async move {
        let b = GroupPatch {
            destination: Some(d),
            ..Default::default()
        };
        match api::patch::<Group>(&format!("/groups/{id}"), &b).await {
            Ok(g) => {
                st.put_group(g);
                st.sheet.set(None);
            }
            Err(e) => st.failed(e),
        }
    })
}

/// The group's destination, or an invitation to plan something.
#[component]
pub fn PlanRow() -> impl IntoView {
    let st = store();
    let goal = Memo::new(move |_| st.group().and_then(|g| Some((g.destination?, g.plan))));
    let away = move |d: &Place| {
        let me = st.at()?;
        Some(format!(
            "{} garis lurus",
            nav::metres(distance_m(me, spot(d)))
        ))
    };
    view! {
        <div class="dest-row">
            {move || match goal.get() {
                Some((d, plan)) => {
                    let detail = plan.as_ref().map(|p| format!("{} km, {} titik", fmt::km(p.km), p.stops.len()))
                        .or_else(|| away(&d)).unwrap_or_else(|| "Tujuan grup".into());
                    let v = StoredValue::new((d.clone(), plan));
                    view! {
                        <Icon name="flag"/>
                        <button class="dest-text" on:click=move |_| if v.with_value(|v| v.1.is_some()) { map::fit() } else { map::fly_to(d.lat, d.lng) }>
                            <b>{d.name.clone()}</b><small>{detail}</small>
                        </button>
                        <button class="btn small" on:click=move |_| match v.get_value() {
                            (_, Some(p)) => open_plan(st, p, true),
                            (d, None) => open(st, Some(d)),
                        }>"Rute"</button>
                        <button class="round" aria-label="Ubah tujuan" on:click=move |_| st.sheet.set(Some(Sheet::Goal))><Icon name="pencil"/></button>
                    }.into_any()
                }
                None => view! {
                    <Icon name="route"/>
                    <button class="dest-text" on:click=move |_| open(st, None)>
                        <b>"Rencanakan rute"</b>
                        <small>"Titik mampir, jam sampai, dan cuaca di jalan"</small>
                    </button>
                    <Icon name="chevron-right"/>
                }.into_any(),
            }}
        </div>
    }
}

#[component]
pub fn GoalMenu() -> impl IntoView {
    let st = store();
    view! {
        {move || st.group().and_then(|g| g.plan).map(|p| view! {
            <ol class="stops">{p.stops.into_iter().enumerate().map(|(i, s)| view! { <li><i>{i + 1}</i><span class="row-text"><b>{s.name}</b></span></li> }).collect_view()}</ol>
        })}
        <button class="btn big" on:click=move |_| open(st, None)><Icon name="route"/>"Rencanakan rute lain"</button>
        <button class="btn danger big" on:click=move |_| set_goal(st, None)><Icon name="trash-2"/>"Hapus tujuan grup"</button>
    }
}
