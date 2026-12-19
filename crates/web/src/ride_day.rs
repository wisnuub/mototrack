//! The day of a group ride: where and when to meet, who comes, who is there
//! already, and what happened to riders on the way.

use crate::{
    api, fmt,
    i18n::{self, t},
    map, native, places,
    store::{Sheet, Store, store},
    ui::*,
};
use leptos::prelude::*;
use moto_shared::api::*;
use wasm_bindgen_futures::spawn_local;

const HOUR: i64 = 3_600_000;

/// App-wide effects. Called once.
pub fn init(st: Store) {
    // Today's log follows the group on screen.
    Effect::new(move |_| {
        st.today.set(vec![]);
        if let Some(g) = st.current.get() {
            spawn_local(st.load_today(g));
        }
    });
    // Routes of group rides happening around now: riding along one starts a
    // ride on the phone by itself.
    let lines = Memo::new(move |_| {
        let now = st.now.get();
        st.groups.with(|all| {
            all.iter()
                .filter_map(|g| {
                    let m = g.meetup.as_ref()?;
                    let p = g.plan.as_ref()?;
                    (m.spec.at - 6 * HOUR..=m.spec.at + 12 * HOUR)
                        .contains(&now)
                        .then(|| p.line.clone())
                })
                .collect::<Vec<String>>()
        })
    });
    Effect::new(move |_| {
        native::autostart(&serde_json::to_string(&lines.get()).expect("serializable"));
    });
}

fn answer_icon(a: Answer) -> &'static str {
    match a {
        Answer::Yes => "check",
        Answer::No => "x",
        Answer::Maybe => "clock",
    }
}

fn reply(st: Store, a: Answer) {
    let Some(id) = st.current.get_untracked() else {
        return;
    };
    let me = st.my_id();
    // Shown at once; the server confirms with a refetch.
    st.groups.update(|all| {
        if let Some(m) = all
            .iter_mut()
            .find(|g| g.id == id)
            .and_then(|g| g.meetup.as_mut())
        {
            match m.answers.iter_mut().find(|x| x.user == me) {
                Some(x) => x.answer = Some(a),
                None => m.answers.push(MeetupAnswer {
                    user: me,
                    answer: Some(a),
                    arrived: None,
                }),
            }
        }
    });
    spawn_local(async move {
        let r = api::put::<()>(
            &format!("/groups/{id}/meetup/answer"),
            &AnswerBody { answer: a },
        )
        .await;
        if let Err(e) = r {
            st.failed(e);
            st.load_groups().await;
        }
    });
}

/// "besok, 06.00" or "21 Des, 06.00", to follow "Kumpul".
fn when(at: i64) -> String {
    let tomorrow = js_sys::Date::new(&((fmt::now() + 24 * HOUR) as f64).into()).to_date_string();
    let day = if js_sys::Date::new(&(at as f64).into()).to_date_string() == tomorrow {
        t("besok", "tomorrow").to_string()
    } else {
        match fmt::day(at).as_str() {
            "Hari ini" => t("hari ini", "today").to_string(),
            d => d.to_string(),
        }
    };
    format!("{day}, {}", fmt::time(at))
}

/// The meeting point of the group's next ride, and who comes.
#[component]
pub fn MeetupCard() -> impl IntoView {
    let st = store();
    let meetup = Memo::new(move |_| st.group().and_then(|g| g.meetup));
    move || {
        match meetup.get() {
        None => view! {
            <div class="dest-row">
                <Icon name="map-pin"/>
                <button class="dest-text" on:click=move |_| st.sheet.set(Some(Sheet::Meetup(None)))>
                    <b>{t("Atur titik kumpul", "Set a meeting point")}</b>
                    <small>{t("Tempat dan jam ketemu sebelum riding bareng", "Where and when to meet before the ride")}</small>
                </button>
                <Icon name="chevron-right"/>
            </div>
        }
        .into_any(),
        Some(m) => view! { <MeetupView m/> }.into_any(),
    }
    }
}

#[component]
fn MeetupView(m: Meetup) -> impl IntoView {
    let st = store();
    let me = st.my_id();
    let mine = m
        .answers
        .iter()
        .find(|a| a.user == me)
        .and_then(|a| a.answer);
    let names = st.group().map(|g| g.members).unwrap_or_default();
    let name = |u| {
        names
            .iter()
            .find(|x| x.id == u)
            .map(|x| fmt::first_name(&x.name).to_string())
    };
    let arrived: Vec<String> = m
        .answers
        .iter()
        .filter(|a| a.arrived.is_some())
        .filter_map(|a| name(a.user))
        .collect();
    let coming: Vec<String> = m
        .answers
        .iter()
        .filter(|a| a.arrived.is_none() && a.answer == Some(Answer::Yes))
        .filter_map(|a| name(a.user))
        .collect();
    let count = |x: Answer| m.answers.iter().filter(|a| a.answer == Some(x)).count();
    let Place {
        name: spot,
        lat,
        lng,
    } = m.spec.place.clone();
    view! {
        <div class="meetup">
            <div class="dest-row">
                <Icon name="map-pin"/>
                <button class="dest-text" on:click=move |_| map::fly_to(lat, lng)>
                    <b>{spot}</b>
                    <small>{format!("{} {}", t("Kumpul", "Meet"), when(m.spec.at))}</small>
                </button>
                <button class="round" aria-label=t("Ubah titik kumpul", "Change meeting point") on:click=move |_| st.sheet.set(Some(Sheet::Meetup(None)))>
                    <Icon name="pencil"/>
                </button>
            </div>
            <div class="answers" role="group" aria-label=t("Kamu ikut?", "Are you coming?")>
                {[Answer::Yes, Answer::No, Answer::Maybe].map(|a| view! {
                    <button type="button" class=format!("answer a-{}", a.as_str()) aria-pressed=(mine == Some(a)).to_string() on:click=move |_| reply(st, a)>
                        <Icon name=answer_icon(a)/>
                        <b>{count(a)}</b>
                        <span>{i18n::answer(a)}</span>
                    </button>
                })}
            </div>
            {(!arrived.is_empty()).then(|| view! {
                <small class="going there"><Icon name="map-pin"/>{format!("{} {}", t("Sudah sampai:", "Arrived:"), arrived.join(", "))}</small>
            })}
            {(!coming.is_empty()).then(|| view! {
                <small class="going">{format!("{} {}", t("Ikut:", "Going:"), coming.join(", "))}</small>
            })}
        </div>
    }
}

/// What happened to riders today. Folded, so it never gets in the way.
#[component]
pub fn TodayLog() -> impl IntoView {
    let st = store();
    view! {
        <Show when=move || !st.today.with(Vec::is_empty)>
            <details class="today">
                <summary>
                    <Icon name="clock"/>
                    <span>{t("Status ride hari ini", "Today's ride status")}</span>
                    <small>{move || st.today.with(Vec::len)}</small>
                </summary>
                <ul class="list">
                    <For each=move || st.today.get() key=|e| e.id let:e>
                        <li class="row">
                            <Icon name=match e.kind {
                                RideLogKind::Arrived => "map-pin",
                                RideLogKind::Lost => "wifi-off",
                                RideLogKind::Back => "wifi",
                            }/>
                            <span class="row-text">
                                <b>{i18n::log_line(&e)}</b>
                                <small>{fmt::time(e.at)}</small>
                            </span>
                            {e.lat.zip(e.lng).map(|(lat, lng)| view! {
                                <button class="btn small" on:click=move |_| map::fly_to(lat, lng)>{t("Posisi terakhir", "Last position")}</button>
                            })}
                        </li>
                    </For>
                </ul>
            </details>
        </Show>
    }
}

/// Date and time inputs for a moment: "2026-12-21", "06:00".
fn inputs(at: i64) -> (String, String) {
    let d = js_sys::Date::new(&(at as f64).into());
    (
        format!(
            "{}-{:02}-{:02}",
            d.get_full_year(),
            d.get_month() + 1,
            d.get_date()
        ),
        format!("{:02}:{:02}", d.get_hours(), d.get_minutes()),
    )
}

/// Tomorrow at six, the usual start of a Sunday morning ride.
fn tomorrow_morning() -> i64 {
    let d = js_sys::Date::new(&((fmt::now() + 24 * HOUR) as f64).into());
    d.set_hours(6);
    d.set_minutes(0);
    d.set_seconds(0);
    d.get_time() as i64
}

/// Sets or changes the meeting point, maybe one held on the map.
#[component]
pub fn MeetupForm(at: Option<Place>) -> impl IntoView {
    let st = store();
    let g = st.group();
    let old = g.as_ref().and_then(|g| g.meetup.clone());
    let start = g
        .as_ref()
        .and_then(|g| g.plan.as_ref())
        .and_then(|p| p.stops.first().cloned());
    let place = RwSignal::new(at.or_else(|| old.as_ref().map(|m| m.spec.place.clone())));
    let (d, h) = inputs(old.as_ref().map_or_else(tomorrow_morning, |m| m.spec.at));
    let (day, time) = (RwSignal::new(d), RwSignal::new(h));
    let query = RwSignal::new(String::new());
    let hits = RwSignal::new(Vec::<places::Hit>::new());
    let busy = RwSignal::new(false);
    let search = move || {
        let q = query.get_untracked();
        if q.trim().len() < 3 {
            return;
        }
        spawn_local(async move {
            match places::find(&q).await {
                Some(h) if !h.is_empty() => drop(hits.try_set(h)),
                _ => st.toast(t(
                    "Tempat tidak ketemu. Coba nama lain.",
                    "No such place. Try another name.",
                )),
            }
        });
    };
    let here = move |_| {
        spawn_local(async move {
            let Some((lat, lng)) = native::locate(st).await else {
                return st.toast(t("Posisimu belum ketemu", "Your position is not known yet"));
            };
            let p = places::name_of(lat, lng).await.map(|h| h.0);
            let name = p.map_or_else(|| t("Lokasiku", "My location").to_string(), |p| p.name);
            place.try_set(Some(Place { name, lat, lng }));
        })
    };
    let save = move || {
        let (Some(p), Some(id)) = (place.get_untracked(), st.current.get_untracked()) else {
            return st.toast(t("Pilih tempatnya dulu", "Choose the place first"));
        };
        let at =
            js_sys::Date::new(&format!("{}T{}", day.get_untracked(), time.get_untracked()).into())
                .get_time();
        if !at.is_finite() {
            return st.toast(t("Tanggal atau jam belum benar", "Check the date and time"));
        }
        busy.set(true);
        spawn_local(async move {
            let b = MeetupSpec {
                place: p,
                at: at as i64,
            };
            let r = api::put::<()>(&format!("/groups/{id}/meetup"), &b).await;
            busy.try_set(false);
            match r {
                Ok(()) => {
                    st.load_groups().await;
                    st.sheet.set(None);
                }
                Err(e) => st.failed(e),
            }
        });
    };
    let remove = move |_| {
        let Some(id) = st.current.get_untracked() else {
            return;
        };
        spawn_local(async move {
            match api::delete(&format!("/groups/{id}/meetup"), &()).await {
                Ok(()) => {
                    st.load_groups().await;
                    st.sheet.set(None);
                }
                Err(e) => st.failed(e),
            }
        });
    };
    view! {
        <form class="stack" on:submit=move |e| { e.prevent_default(); if !busy.get_untracked() { save() } }>
            <div class="field">
                <span>{t("Tempat kumpul", "Where to meet")}</span>
                {move || place.get().map(|p| view! {
                    <div class="chosen-place">
                        <Icon name="map-pin"/><b>{p.name}</b>
                        <button type="button" class="round" aria-label=t("Ganti tempat", "Change place") on:click=move |_| place.set(None)><Icon name="x"/></button>
                    </div>
                })}
                <Show when=move || place.with(Option::is_none)>
                    {start.clone().map(|s| view! {
                        <button type="button" class="btn" on:click=move |_| place.set(Some(s.clone()))>
                            <Icon name="flag"/>{t("Titik awal rute grup", "Start of the group route")}
                        </button>
                    })}
                    <div class="search-row">
                        <input
                            type="search"
                            placeholder=t("Cari tempat, misalnya SPBU atau minimarket", "Search a place, e.g. a petrol station")
                            prop:value=query
                            on:input=move |e| query.set(event_target_value(&e))
                            on:keydown=move |e| if e.key() == "Enter" { e.prevent_default(); search() }
                        />
                        <button type="button" class="btn" on:click=move |_| search()><Icon name="search"/></button>
                        <button type="button" class="btn" on:click=here aria-label=t("Lokasiku sekarang", "My location")><Icon name="locate-fixed"/></button>
                    </div>
                    <ul class="list hits">
                        <For each=move || hits.get() key=|h| (h.0.lat.to_bits(), h.0.lng.to_bits()) let:h>
                            <li><button type="button" class="row" on:click={
                                let p = h.0.clone();
                                move |_| { place.set(Some(p.clone())); hits.set(vec![]); }
                            }><span class="row-text"><b>{h.0.name.clone()}</b><small>{h.1.clone()}</small></span></button></li>
                        </For>
                    </ul>
                    <small>{t("Atau tahan jari di peta lalu pilih Jadikan titik kumpul.", "Or hold a spot on the map and choose Meeting point.")}</small>
                </Show>
            </div>
            <div class="two">
                <Field label=t("Tanggal", "Date") value=day kind="date"/>
                <Field label=t("Jam kumpul", "Time") value=time kind="time"/>
            </div>
            <p class="hint">{t(
                "Grup dapat kabar saat ada yang sampai di titik kumpul. Kalau rute grup sudah ada, riding dimulai sendiri begitu kamu jalan di rute itu.",
                "The group hears when someone arrives. With a group route, riding starts by itself once you ride along it.",
            )}</p>
            <button class="btn primary big" disabled=busy>{t("Simpan titik kumpul", "Save meeting point")}</button>
            {old.is_some().then(|| view! {
                <button type="button" class="btn plain" on:click=remove>{t("Hapus titik kumpul", "Remove meeting point")}</button>
            })}
        </form>
    }
}
