//! Community: what is going on nearby and in my groups, riders' bikes, and
//! the Hall of Fame.

use crate::{
    api, bike, fmt, hof, map, places, planner,
    store::{Sheet, Store, Tab, store},
    ui::*,
};
use leptos::{html, prelude::*};
use moto_shared::{api::*, geo::distance_m};
use uuid::Uuid;
use wasm_bindgen_futures::spawn_local;

const HOUR: i64 = 3_600_000;
const DAYS: [&str; 7] = ["Min", "Sen", "Sel", "Rab", "Kam", "Jum", "Sab"];

/// Icon, name and CSS class of a kind of event.
pub fn kind_info(k: EventKind) -> (&'static str, &'static str, &'static str) {
    match k {
        EventKind::Ride => ("motorbike", "Touring", "k-ride"),
        EventKind::Meet => ("coffee", "Kopdar", "k-meet"),
        EventKind::Info => ("triangle-alert", "Info jalan", "k-info"),
    }
}

/// Like `kind_info`, but road news shows what it is about.
pub fn look(e: &EventSpec) -> (&'static str, &'static str, &'static str) {
    match e.tag {
        Some(t) if e.kind == EventKind::Info => {
            (crate::i18n::tag_icon(t), crate::i18n::tag(t), "k-info")
        }
        _ => kind_info(e.kind),
    }
}

fn span(ms: i64) -> String {
    let m = (ms.max(0) + 59_999) / 60_000;
    match m {
        0..=59 => format!("{m} mnt"),
        60..=1439 if m % 60 == 0 || m >= 600 => format!("{} jam", m / 60),
        60..=1439 => format!("{} j {} mnt", m / 60, m % 60),
        _ => format!("{} hari", m / 1440),
    }
}

fn weekday(at: i64) -> &'static str {
    DAYS[js_sys::Date::new(&(at as f64).into()).get_day() as usize % 7]
}

/// Whether it is on now, and a line saying when.
pub fn when(e: &EventSpec, now: i64) -> (bool, String) {
    if e.starts_at <= now {
        (
            true,
            format!("Berlangsung, selesai {} lagi", span(e.ends_at - now)),
        )
    } else if e.starts_at - now < 12 * HOUR {
        (
            false,
            format!(
                "Mulai {} lagi, {}",
                span(e.starts_at - now),
                fmt::time(e.starts_at)
            ),
        )
    } else {
        (
            false,
            format!(
                "{}, {} {}",
                weekday(e.starts_at),
                fmt::date(e.starts_at),
                fmt::time(e.starts_at)
            ),
        )
    }
}

/// As short as a sticker on the map.
pub fn when_short(e: &EventSpec, now: i64) -> String {
    if e.starts_at <= now {
        format!("sisa {}", span(e.ends_at - now))
    } else if e.starts_at - now < 12 * HOUR {
        format!("{} lagi", span(e.starts_at - now))
    } else {
        format!("{} {}", weekday(e.starts_at), fmt::time(e.starts_at))
    }
}

/// Events within about 100 km of me, plus those of my groups.
async fn near(st: Store) -> api::Res<Vec<Event>> {
    let (lat, lng) = untrack(|| st.at()).unwrap_or_else(map::center);
    let d = 0.9;
    api::get(&format!(
        "/events?s={:.4}&w={:.4}&n={:.4}&e={:.4}",
        (lat - d).max(-89.0),
        (lng - d).max(-179.0),
        (lat + d).min(89.0),
        (lng + d).min(179.0)
    ))
    .await
}

/// Price as people say it.
pub fn price(p: i64) -> String {
    if p == 0 {
        "Gratis".into()
    } else {
        format!("Rp{}", fmt::num(p as f64, 0))
    }
}

/// Where the booking button goes: the link itself, or a WhatsApp chat.
fn booking_url(b: &str) -> String {
    if b.starts_with("https://") {
        b.to_string()
    } else {
        format!("https://wa.me/{b}")
    }
}

pub fn poster_url(id: Uuid) -> String {
    format!("/api/posters/{id}")
}

/// A title won last month, as a small chip.
#[component]
pub fn TitleChip(board: HofBoard) -> impl IntoView {
    board
        .title()
        .map(|t| view! { <span class="title-chip"><Icon name="trophy"/>{t}</span> })
}

/// The mark of an account checked by hand: a blue check for brands, clubs
/// and dealers, a Dev chip for the app's makers.
#[component]
pub fn Mark(badge: Badge) -> impl IntoView {
    match badge {
        Badge::Official => view! {
            <span class="mark-official" title="Akun resmi" role="img" aria-label="Akun resmi"><Icon name="verified"/></span>
        }
        .into_any(),
        Badge::Dev => view! {
            <span class="mark-dev" title="Pembuat MotoTrack"><Icon name="code"/>"Dev"</span>
        }
        .into_any(),
    }
}

const PARTS: [(&str, &str); 4] = [
    ("calendar", "Acara"),
    ("triangle-alert", "Info jalan"),
    ("gauge", "Rawan ngebut"),
    ("trophy", "Hall of Fame"),
];

#[component]
pub fn CommunityTab() -> impl IntoView {
    let part = RwSignal::new(0usize);
    view! {
        <section class="page community">
            <header class="page-head"><h1>"Komunitas"</h1></header>
            <div class="segments">
                {PARTS.into_iter().enumerate().map(|(i, (icon, label))| view! {
                    <button aria-pressed=move || (part.get() == i).to_string() on:click=move |_| part.set(i)><Icon name=icon/>{label}</button>
                }).collect_view()}
            </div>
            {move || match part.get() {
                0 => view! { <Events info=false/> }.into_any(),
                1 => view! { <Events info=true/> }.into_any(),
                2 => view! { <Speeding/> }.into_any(),
                _ => view! { <hof::HofBoards/> }.into_any(),
            }}
        </section>
    }
}

/// Rides and meetups, or road news.
#[component]
fn Events(info: bool) -> impl IntoView {
    let st = store();
    let list = RwSignal::new(None::<Result<Vec<Event>, String>>);
    let filter = RwSignal::new(0usize);
    Effect::new(move |_| {
        st.event_rev.get();
        spawn_local(async move {
            let r = near(st).await.map_err(|e| e.text);
            list.try_set(Some(r));
        });
    });
    let shown = Memo::new(move |_| {
        let f = filter.get();
        list.get().map(|r| {
            r.map(|l| {
                let mut l: Vec<Event> = l
                    .into_iter()
                    .filter(|e| (e.spec.kind == EventKind::Info) == info)
                    .filter(|e| match f {
                        1 => e.spec.group.is_some(),
                        2 => e.spec.group.is_none(),
                        3 => e.by_badge.is_some(),
                        _ => true,
                    })
                    .collect();
                // The newest news first.
                if info {
                    l.sort_by_key(|e| std::cmp::Reverse(e.spec.starts_at));
                }
                l
            })
        })
    });
    let section = move |live: bool| {
        let now = st.now.get();
        shown
            .get()
            .and_then(Result::ok)
            .unwrap_or_default()
            .into_iter()
            .filter(|e| info || (e.spec.starts_at <= now) == live)
            .collect::<Vec<_>>()
    };
    let filters: &[&str] = if info {
        &["Semua", "Grupku", "Publik"]
    } else {
        &["Semua", "Grupku", "Publik", "Resmi"]
    };
    view! {
        {if info {
            view! {
                <button class="btn primary big" on:click=move |_| st.sheet.set(Some(Sheet::NewEvent(None, true)))><Icon name="triangle-alert"/>"Kabarkan info jalan"</button>
                <p class="hint">"Razia, banjir, kecelakaan, jalan rusak. Info yang membantu dapat terima kasih, dan yang paling banyak dapat gelar Pahlawan Jalan bulan depan."</p>
            }.into_any()
        } else {
            view! {
                <button class="btn primary big" on:click=move |_| st.sheet.set(Some(Sheet::NewEvent(None, false)))><Icon name="plus"/>"Buat acara"</button>
            }.into_any()
        }}
        <div class="periods">
            {filters.iter().enumerate().map(|(i, l)| view! {
                <button aria-pressed=move || (filter.get() == i).to_string() on:click=move |_| filter.set(i)>{*l}</button>
            }).collect_view()}
        </div>
        {move || match shown.get() {
            None => view! { <p class="hint">"Memuat"</p> }.into_any(),
            Some(Err(e)) => view! { <p class="hint">{e}</p> }.into_any(),
            Some(Ok(l)) if l.is_empty() => if info {
                view! {
                    <div class="empty">
                        <h3>"Jalan sekitar aman"</h3>
                        <p>"Belum ada info jalan di sekitarmu. Lihat razia atau banjir? Kabarkan, rider lain langsung melihatnya di peta."</p>
                    </div>
                }.into_any()
            } else {
                view! {
                    <div class="empty">
                        <h3>"Belum ada acara di sekitarmu"</h3>
                        <p>"Ajak sunmori, touring atau kopdar. Acara publik tampil di peta semua rider sekitar sampai waktunya habis."</p>
                    </div>
                }.into_any()
            },
            Some(Ok(_)) if info => view! {
                <EventList title="Info terbaru" list=Signal::derive(move || section(true))/>
            }.into_any(),
            Some(Ok(_)) => view! {
                <EventList title="Sedang berlangsung" list=Signal::derive(move || section(true))/>
                <EventList title="Akan datang" list=Signal::derive(move || section(false))/>
            }.into_any(),
        }}
    }
}

#[component]
fn EventList(title: &'static str, list: Signal<Vec<Event>>) -> impl IntoView {
    view! {
        <Show when=move || list.with(|l| !l.is_empty())>
            <h2>{title}</h2>
            <ul class="events">
                <For each=move || list.get() key=|e| (e.id, e.going, e.me_going, e.poster) let:e><EventRow e/></For>
            </ul>
        </Show>
    }
}

#[component]
fn EventRow(e: Event) -> impl IntoView {
    let st = store();
    let (icon, kind, class) = look(&e.spec);
    let id = e.id;
    let spec = e.spec.clone();
    let line = Memo::new(move |_| when(&spec, st.now.get()));
    let far = untrack(|| st.at())
        .map(|at| {
            format!(
                ", {}",
                crate::nav::metres(distance_m(at, (e.spec.place.lat, e.spec.place.lng)))
            )
        })
        .unwrap_or_default();
    let count = if e.spec.kind == EventKind::Info {
        format!("{} terima kasih", e.going)
    } else {
        format!("{} ikut", e.going)
    };
    view! {
        <li>
            <button class="event-row" class:brand=e.by_badge == Some(Badge::Official) on:click=move |_| st.sheet.set(Some(Sheet::Event(id)))>
                {match e.poster {
                    Some(p) => view! { <span class="event-badge poster"><img src=poster_url(p) alt="" loading="lazy"/></span> }.into_any(),
                    None => view! { <span class=format!("event-badge {class}")><Icon name=icon/></span> }.into_any(),
                }}
                <span class="row-text">
                    <b>{e.spec.title.clone()}</b>
                    <small class="when" class:live=move || line.get().0>{move || line.get().1}</small>
                    <small>{e.spec.place.name.clone()}{far}</small>
                    {e.by_badge.map(|b| view! { <small class="by">{e.by_name.clone()}<Mark badge=b/></small> })}
                </span>
                <span class="event-side">
                    {match (&e.group_name, e.spec.kind) {
                        (Some(g), _) => Some(g.clone()),
                        // The road news tab says what it is already.
                        (None, EventKind::Info) => None,
                        (None, _) => Some(kind.to_string()),
                    }.map(|t| view! { <small class="tag">{t}</small> })}
                    {e.spec.price.map(|p| view! { <small class="price">{price(p)}</small> })}
                    <small>{count}</small>
                </span>
            </button>
        </li>
    }
}

/// Asks the map and the lists to fetch again.
pub fn changed(st: Store) {
    st.event_rev.update(|n| *n += 1);
}

#[component]
pub fn EventSheet(id: Uuid) -> impl IntoView {
    let st = store();
    let ev = RwSignal::new(
        st.events
            .with_untracked(|l| l.iter().find(|e| e.id == id).cloned()),
    );
    spawn_local(async move {
        match api::get::<Event>(&format!("/events/{id}")).await {
            Ok(e) => drop(ev.try_set(Some(e))),
            Err(e) => {
                st.failed(e);
                st.sheet.set(None);
            }
        }
    });
    let going = move || {
        let on = !ev.with_untracked(|e| e.as_ref().is_some_and(|e| e.me_going));
        spawn_local(async move {
            match api::put::<Event>(&format!("/events/{id}/going"), &Going { going: on }).await {
                Ok(e) => {
                    ev.try_set(Some(e));
                    changed(st);
                }
                Err(e) => st.failed(e),
            }
        })
    };
    let remove = move || {
        spawn_local(async move {
            match api::delete(&format!("/events/{id}"), &()).await {
                Ok(()) => {
                    st.sheet.set(None);
                    changed(st);
                }
                Err(e) => st.failed(e),
            }
        })
    };
    let report = move || {
        spawn_local(async move {
            match api::post::<()>(&format!("/events/{id}/report"), &()).await {
                Ok(()) => {
                    st.toast("Terima kasih. Acara ini disembunyikan setelah beberapa laporan.");
                    st.sheet.set(None);
                }
                Err(e) => st.failed(e),
            }
        })
    };
    let got_poster = move |v: serde_json::Value| {
        if let Ok(e) = serde_json::from_value::<Event>(v) {
            ev.try_set(Some(e));
            changed(st);
        }
    };
    move || {
        ev.get().map(|e| {
            let (icon, kind, class) = look(&e.spec);
            let info = e.spec.kind == EventKind::Info;
            let spec = e.spec.clone();
            let line = Memo::new(move |_| when(&spec, st.now.get()));
            let place = e.spec.place.clone();
            let p2 = place.clone();
            let ends = format!(
                "{} {}, {} sampai {}{}",
                weekday(e.spec.starts_at),
                fmt::date(e.spec.starts_at),
                fmt::time(e.spec.starts_at),
                if fmt::date(e.spec.ends_at) == fmt::date(e.spec.starts_at) {
                    String::new()
                } else {
                    format!("{} ", fmt::date(e.spec.ends_at))
                },
                fmt::time(e.spec.ends_at)
            );
            let by = e.by;
            let own = by == st.my_id();
            let public = e.spec.group.is_none();
            view! {
                {e.poster.map(|p| view! { <a class="poster" href=poster_url(p) target="_blank"><img src=poster_url(p) alt="Poster acara"/></a> })}
                <div class="event-head">
                    <span class=format!("event-badge big {class}")><Icon name=icon/></span>
                    <div>
                        <small class="tag">{kind}{e.group_name.clone().map(|g| format!(", grup {g}")).unwrap_or_else(|| ", publik".into())}</small>
                        <h3>{e.spec.title.clone()}</h3>
                    </div>
                </div>
                <p class="when big" class:live=move || line.get().0><Icon name="clock"/>{move || line.get().1}</p>
                <p class="hint">{ends}</p>
                <p class="place"><Icon name="map-pin"/>{place.name.clone()}</p>
                {e.spec.price.map(|p| view! {
                    <p class="place"><Icon name="banknote"/>{if p == 0 { "Gratis".to_string() } else { format!("{} per orang", price(p)) }}</p>
                })}
                {e.spec.note.clone().map(|n| view! { <p class="note">{n}</p> })}
                {e.spec.booking.clone().map(|b| {
                    let wa = !b.starts_with("https://");
                    view! {
                        <a class="btn primary big" href=booking_url(&b) target="_blank" rel="noopener nofollow">
                            <Icon name="ticket"/>{if wa { "Reservasi lewat WhatsApp" } else { "Reservasi" }}
                        </a>
                    }
                })}
                <button class="who" on:click=move |_| st.sheet.set(Some(Sheet::Rider(by)))>
                    <span class="avatar"><Face avatar=e.by_avatar name=e.by_name.clone()/></span>
                    <span><small>{if info { "Dikabarkan oleh" } else { "Dibuat oleh" }}</small><b>{e.by_name.clone()}{e.by_badge.map(|b| view! { <Mark badge=b/> })}</b></span>
                    <Icon name="chevron-right"/>
                </button>
                <div class="row-buttons">
                    {if info {
                        view! {
                            <button class="btn big thanks" class:on=e.me_going disabled=own on:click=move |_| going()>
                                <Icon name="heart"/>
                                "Terima kasih"
                                <small>{format!(" ({})", e.going)}</small>
                            </button>
                        }.into_any()
                    } else {
                        view! {
                            <button class="btn big" class:primary=!e.me_going && e.spec.booking.is_none() on:click=move |_| going()>
                                <Icon name=if e.me_going { "check" } else { "plus" }/>
                                {if e.me_going { "Ikut" } else { "Saya ikut" }}
                                <small>{format!(" ({})", e.going)}</small>
                            </button>
                        }.into_any()
                    }}
                    <button class="btn big" on:click=move |_| planner::open(st, Some(place.clone()))><Icon name="route"/>"Rute"</button>
                </div>
                <button class="btn" on:click=move |_| {
                    st.sheet.set(None);
                    st.tab.set(Tab::Map);
                    let (lat, lng) = (p2.lat, p2.lng);
                    set_timeout(move || map::fly_to(lat, lng), std::time::Duration::from_millis(150));
                }><Icon name="map"/>"Lihat di peta"</button>
                {own.then(|| view! {
                    <PhotoPicker
                        path=format!("/events/{id}/poster")
                        class="btn"
                        text=match (e.poster.is_some(), info) {
                            (true, _) => "Ganti foto",
                            (false, true) => "Tambah foto kejadian",
                            (false, false) => "Tambah poster",
                        }
                        done=got_poster
                    />
                })}
                <div class="row-buttons">
                    {e.mine.then(|| view! { <ConfirmButton class="btn small" label=if info { "Hapus info" } else { "Hapus acara" } text="Hapus" action=remove/> })}
                    {(public && !own && e.by_badge.is_none()).then(|| view! {
                        <button class="btn small quiet" on:click=move |_| report()><Icon name="flag"/>"Laporkan"</button>
                    })}
                </div>
            }
        })
    }
}

/// Today in the browser's time zone, `YYYY-MM-DD`, and the next full hour.
fn soon() -> (String, String) {
    let d = js_sys::Date::new(&((fmt::now() + HOUR) as f64).into());
    (
        format!(
            "{}-{:02}-{:02}",
            d.get_full_year(),
            d.get_month() + 1,
            d.get_date()
        ),
        format!("{:02}:00", d.get_hours()),
    )
}

/// A new ride or meetup, or road news when `info`.
#[component]
pub fn NewEventForm(at: Option<Place>, info: bool) -> impl IntoView {
    let st = store();
    let official = st
        .me
        .with_untracked(|m| m.as_ref().is_some_and(|m| m.badge.is_some()));
    let kind = RwSignal::new(if info {
        EventKind::Info
    } else {
        EventKind::Ride
    });
    let title = RwSignal::new(String::new());
    let note = RwSignal::new(String::new());
    // Road news: what it is about. Closed, jammed and flooded roads send live
    // routes around them.
    let tag = RwSignal::new(None::<InfoTag>);
    let place = RwSignal::new(at);
    let query = RwSignal::new(String::new());
    let hits = RwSignal::new(Vec::<places::Hit>::new());
    let (d, t) = soon();
    let day = RwSignal::new(d);
    let time = RwSignal::new(t);
    let hours = RwSignal::new(if info { 2i64 } else { 3 });
    // 0: not said, 1: free, 2: paid.
    let pay = RwSignal::new(0usize);
    let cost = RwSignal::new(String::new());
    let booking = RwSignal::new(String::new());
    let groups = st.groups.get_untracked();
    // Road news helps everyone nearby; a ride is usually for the group.
    let audience = RwSignal::new(
        st.current
            .get_untracked()
            .filter(|_| !info && !groups.is_empty()),
    );
    let busy = RwSignal::new(false);
    // Uploaded once the event exists.
    let picture = StoredValue::new_local(None::<web_sys::File>);
    let picked = RwSignal::new(None::<String>);
    let input = NodeRef::<html::Input>::new();
    let choose = move |_| {
        let f = input
            .get_untracked()
            .and_then(|i| i.files())
            .and_then(|l| l.get(0));
        picked.set(f.as_ref().map(|f| f.name()));
        picture.set_value(f);
    };
    let search = move || {
        let q = query.get_untracked();
        if q.trim().len() < 3 {
            return;
        }
        spawn_local(async move {
            match places::find(&q).await {
                Some(h) if !h.is_empty() => drop(hits.try_set(h)),
                _ => st.toast("Tempat tidak ketemu. Coba nama lain, atau tahan jari di peta."),
            }
        });
    };
    let here = move |_| {
        spawn_local(async move {
            let Some((lat, lng)) = crate::native::locate(st).await else {
                return st.toast("Posisimu belum ketemu. Cek izin lokasi dan GPS.");
            };
            let p = places::name_of(lat, lng)
                .await
                .map(|h| h.0)
                .unwrap_or(Place {
                    name: "Lokasiku".into(),
                    lat,
                    lng,
                });
            place.try_set(Some(Place { lat, lng, ..p }));
        })
    };
    let save = move || {
        let Some(p) = place.get_untracked() else {
            return st.toast("Pilih tempatnya dulu");
        };
        let starts = if info {
            fmt::now()
        } else {
            let at = js_sys::Date::new(
                &format!("{}T{}", day.get_untracked(), time.get_untracked()).into(),
            )
            .get_time();
            if !at.is_finite() {
                return st.toast("Tanggal atau jam belum benar");
            }
            at as i64
        };
        let price = match pay.get_untracked() {
            1 => Some(0),
            2 => match parse_int(&cost.get_untracked()).filter(|c| *c > 0) {
                Some(c) => Some(c as i64),
                None => return st.toast("Isi biayanya, atau pilih Gratis"),
            },
            _ => None,
        };
        let some = |s: RwSignal<String>| Some(s.get_untracked()).filter(|s| !s.trim().is_empty());
        let tag = tag.get_untracked().filter(|_| info);
        // The kind alone says enough: "Jalan ditutup".
        let title = match (title.get_untracked(), tag) {
            (t, Some(x)) if t.trim().is_empty() => crate::i18n::tag(x).to_string(),
            (t, _) => t,
        };
        let b = EventSpec {
            kind: kind.get_untracked(),
            title,
            note: some(note),
            place: p,
            starts_at: starts,
            ends_at: starts + hours.get_untracked() * HOUR,
            group: audience.get_untracked(),
            price,
            booking: some(booking),
            tag,
        };
        busy.set(true);
        spawn_local(async move {
            let r = api::post::<Event>("/events", &b).await;
            if let (Ok(e), Some(f)) = (&r, picture.get_value()) {
                match small_jpeg(&f).await {
                    Some(jpeg) => {
                        if let Err(err) =
                            api::upload::<Event>(&format!("/events/{}/poster", e.id), jpeg).await
                        {
                            st.failed(err);
                        }
                    }
                    None => st.toast("Foto tidak bisa dibaca, acaranya tetap dibuat"),
                }
            }
            busy.try_set(false);
            match r {
                Ok(e) => {
                    changed(st);
                    st.sheet.set(Some(Sheet::Event(e.id)));
                }
                Err(e) => st.failed(e),
            }
        });
    };
    let lengths: Vec<(i64, &'static str)> = if info {
        vec![
            (1, "1 jam"),
            (2, "2 jam"),
            (4, "4 jam"),
            (8, "8 jam"),
            (12, "12 jam"),
        ]
    } else {
        let mut l = vec![
            (2, "2 jam"),
            (3, "3 jam"),
            (6, "6 jam"),
            (12, "12 jam"),
            (24, "1 hari"),
            (48, "2 hari"),
            (72, "3 hari"),
        ];
        if official {
            l.extend([(7 * 24, "7 hari"), (14 * 24, "14 hari")]);
        }
        l
    };
    view! {
        <form class="stack" on:submit=move |e| { e.prevent_default(); if !busy.get_untracked() { save() } }>
            {(!info).then(|| view! {
                <div class="kinds-pick">
                    {[EventKind::Ride, EventKind::Meet].map(|k| {
                        let (icon, label, class) = kind_info(k);
                        view! {
                            <button type="button" class=format!("kind-pick {class}") aria-pressed=move || (kind.get() == k).to_string() on:click=move |_| kind.set(k)>
                                <Icon name=icon/>{label}
                            </button>
                        }
                    })}
                </div>
            })}
            {info.then(|| view! {
                <div class="field">
                    <span>"Jenisnya"</span>
                    <div class="periods wrap tags">
                        {InfoTag::ALL.map(|x| view! {
                            <button type="button" aria-pressed=move || (tag.get() == Some(x)).to_string()
                                on:click=move |_| tag.update(|t| *t = if *t == Some(x) { None } else { Some(x) })>
                                <Icon name=crate::i18n::tag_icon(x)/>{crate::i18n::tag(x)}
                            </button>
                        })}
                    </div>
                    <Show when=move || tag.get().is_some_and(InfoTag::avoid)>
                        <small>"Rider yang sedang navigasi otomatis diarahkan lewat jalan lain."</small>
                    </Show>
                </div>
            })}
            {if info {
                view! { <Field label="Apa yang terjadi?" value=title max=60 hint="Misalnya: Razia di Jalan Raya Bogor, banjir di underpass, jalan berlubang"/> }.into_any()
            } else {
                view! { <Field label="Nama acara" value=title max=60 hint="Misalnya: Sunmori ke Puncak, Kopdar malam Minggu, Launching motor baru"/> }.into_any()
            }}
            <div class="field">
                <span>"Tempat"</span>
                {move || place.get().map(|p| view! {
                    <div class="chosen-place">
                        <Icon name="map-pin"/><b>{p.name}</b>
                        <button type="button" class="round" aria-label="Ganti tempat" on:click=move |_| place.set(None)><Icon name="x"/></button>
                    </div>
                })}
                <Show when=move || place.with(Option::is_none)>
                    <div class="search-row">
                        <input
                            type="search"
                            placeholder="Cari tempat"
                            prop:value=query
                            on:input=move |e| query.set(event_target_value(&e))
                            on:keydown=move |e| if e.key() == "Enter" { e.prevent_default(); search() }
                        />
                        <button type="button" class="btn" on:click=move |_| search()><Icon name="search"/></button>
                        <button type="button" class="btn" on:click=here aria-label="Lokasiku sekarang"><Icon name="locate-fixed"/></button>
                    </div>
                    <ul class="list hits">
                        <For each=move || hits.get() key=|h| (h.0.lat.to_bits(), h.0.lng.to_bits()) let:h>
                            <li><button type="button" class="row" on:click={
                                let p = h.0.clone();
                                move |_| { place.set(Some(p.clone())); hits.set(vec![]); }
                            }><span class="row-text"><b>{h.0.name.clone()}</b><small>{h.1.clone()}</small></span></button></li>
                        </For>
                    </ul>
                    <small>"Atau tahan jari di peta lalu pilih di sana."</small>
                </Show>
            </div>
            {(!info).then(|| view! {
                <div class="two">
                    <Field label="Tanggal" value=day kind="date"/>
                    <Field label="Jam mulai" value=time kind="time"/>
                </div>
            })}
            <div class="field">
                <span>{if info { "Tampil selama" } else { "Lamanya" }}</span>
                <div class="periods wrap">
                    {lengths.into_iter().map(|(h, l)| view! {
                        <button type="button" aria-pressed=move || (hours.get() == h).to_string() on:click=move |_| hours.set(h)>{l}</button>
                    }).collect_view()}
                </div>
            </div>
            {(!info).then(|| view! {
                <div class="field">
                    <span>"Biaya per orang"</span>
                    <div class="periods wrap">
                        {["Tidak disebut", "Gratis", "Berbayar"].into_iter().enumerate().map(|(i, l)| view! {
                            <button type="button" aria-pressed=move || (pay.get() == i).to_string() on:click=move |_| pay.set(i)>{l}</button>
                        }).collect_view()}
                    </div>
                </div>
                <Show when=move || pay.get() == 2>
                    <Field label="Berapa (Rp)" value=cost inputmode="numeric" max=11/>
                </Show>
            })}
            {(!info && official).then(|| view! {
                <Field label="Reservasi (opsional)" value=booking inputmode="url" max=300 hint="Link https:// atau nomor WhatsApp untuk daftar"/>
            })}
            <label class="field">
                <span>"Keterangan (opsional)"</span>
                <textarea maxlength=500 rows=3 prop:value=note on:input=move |e| note.set(event_target_value(&e))></textarea>
            </label>
            <label class="photo-add wide" class:chosen=move || picked.get().is_some()>
                <Icon name="image-plus"/>
                <span>{move || picked.get().unwrap_or_else(|| if info { "Foto kejadian (opsional)".into() } else { "Poster atau banner (opsional)".into() })}</span>
                <input type="file" accept="image/*" node_ref=input on:change=choose/>
            </label>
            <label class="field">
                <span>"Siapa yang bisa lihat"</span>
                <select on:change=move |e| audience.set(event_target_value(&e).parse().ok())>
                    <option value="" selected=move || audience.get().is_none()>"Publik: semua rider sekitar"</option>
                    {groups.into_iter().map(|g| {
                        let id = g.id;
                        view! { <option value=id.to_string() selected=move || audience.get() == Some(id)>{format!("Grup {}", g.name)}</option> }
                    }).collect_view()}
                </select>
            </label>
            <button class="btn primary big" disabled=busy>{if info { "Kabarkan" } else { "Buat acara" }}</button>
        </form>
    }
}

/// What others may see of a rider: face, titles, bikes and modifications.
#[component]
pub fn RiderSheet(id: Uuid) -> impl IntoView {
    let st = store();
    let rider = RwSignal::new(None::<Rider>);
    spawn_local(async move {
        match api::get::<Rider>(&format!("/riders/{id}")).await {
            Ok(r) => drop(rider.try_set(Some(r))),
            Err(e) => {
                st.failed(e);
                st.sheet.set(None);
            }
        }
    });
    move || {
        match rider.get() {
        None => view! { <p class="hint">"Memuat"</p> }.into_any(),
        Some(r) => view! {
            <div class="rider-head">
                <span class="avatar big"><Face avatar=r.avatar name=r.name.clone()/></span>
                <div>
                    <h3>{r.name.clone()}{r.badge.map(|b| view! { <Mark badge=b/> })}</h3>
                    <small>{r.username.clone().map(|u| format!("@{u}"))}</small>
                    {r.verified_km.map(|k| view! { <small><b>{fmt::num(k, 0)}</b>" km terverifikasi"</small> })}
                    {(r.thanks > 0).then(|| view! { <small class="thanks-count"><Icon name="heart"/><b>{r.thanks}</b>" terima kasih untuk info jalannya"</small> })}
                </div>
            </div>
            {(!r.titles.is_empty()).then(|| view! {
                <div class="title-chips">
                    {r.titles.iter().map(|b| view! { <TitleChip board=*b/> }).collect_view()}
                    <small>"Gelar juara 1 bulan lalu"</small>
                </div>
            })}
            {if r.bikes.is_empty() {
                view! { <p class="hint">"Belum ada motor di garasinya."</p> }.into_any()
            } else {
                r.bikes.into_iter().map(|b| view! { <RiderBikeCard b/> }).collect_view().into_any()
            }}
        }
        .into_any(),
    }
    }
}

#[component]
fn RiderBikeCard(b: RiderBike) -> impl IntoView {
    let photos = b.photos.clone();
    let shown = RwSignal::new(photos.first().copied());
    let name = format!(
        "{} {}{}",
        crate::catalog::brand_name(&b.brand),
        b.model,
        b.year.map(|y| format!(" ({y})")).unwrap_or_default()
    );
    view! {
        <article class="rider-bike">
            {move || shown.get().map(|p| view! { <figure class="photo-main"><img src=photo_url(p) alt="Foto motor"/></figure> })}
            {(photos.len() > 1).then(|| view! {
                <div class="photo-strip">
                    {photos.iter().copied().map(|p| view! {
                        <button aria-label="Lihat foto" aria-pressed=move || (shown.get() == Some(p)).to_string() on:click=move |_| shown.set(Some(p))><img src=photo_url(p) alt=""/></button>
                    }).collect_view()}
                </div>
            })}
            <header>
                <BrandTile id=b.brand.clone()/>
                <span><b>{b.nickname.clone().unwrap_or_else(|| name.clone())}</b>{b.nickname.is_some().then(|| view! { <small>{name.clone()}</small> })}</span>
            </header>
            {(!b.mods.is_empty()).then(|| view! {
                <h4>"Modifikasi"</h4>
                <ul class="list">
                    {b.mods.into_iter().map(|m| view! {
                        <li class="row">
                            {m.photo.map(|p| view! { <a class="log-photo" href=photo_url(p) target="_blank"><img src=photo_url(p) alt="Foto hasil" loading="lazy"/></a> })}
                            <span class="row-text">
                                <b>{bike::mod_label(&m.part)}{m.title.map(|t| format!(": {t}"))}</b>
                                <small>{bike::day(&m.day)}</small>
                            </span>
                        </li>
                    }).collect_view()}
                </ul>
            })}
        </article>
    }
}

/// Peak hours as text: "paling sering 22.00 sampai 01.00".
fn peak(hours: &[i64]) -> Option<String> {
    let total: i64 = hours.iter().sum();
    if total == 0 {
        return None;
    }
    // The busiest three hours, wrapping around midnight.
    let best = (0..24)
        .max_by_key(|h| (0..3).map(|k| hours[(h + k) % 24]).sum::<i64>())
        .unwrap_or(0);
    // Without its quiet ends, so it says only the hours that happened.
    let busy = |k: usize| hours[(best + k) % 24] > 0;
    let from = (0..3).find(|&k| busy(k))?;
    let to = (0..3).rev().find(|&k| busy(k))?;
    Some(format!(
        "Paling sering jam {:02}.00 sampai {:02}.00",
        (best + from) % 24,
        (best + to + 1) % 24
    ))
}

/// The road's name and area, or the nearest named place.
async fn spot_name(lat: f64, lng: f64) -> String {
    match places::road_of(lat, lng).await {
        Some(h) => Some(h),
        None => places::name_of(lat, lng).await,
    }
    .map(|(p, area)| {
        if area.is_empty() {
            p.name
        } else {
            format!("{}, {area}", p.name)
        }
    })
    .unwrap_or_else(|| format!("{lat:.3}, {lng:.3}"))
}

/// The worst places around me for speeding: a warning, not a race.
#[component]
fn Speeding() -> impl IntoView {
    let st = store();
    let list = RwSignal::new(None::<Result<Vec<(SpeedSpot, RwSignal<String>)>, String>>);
    spawn_local(async move {
        let (lat, lng) = untrack(|| st.at()).unwrap_or_else(map::center);
        let d = 0.9;
        let r = api::get::<Vec<SpeedSpot>>(&format!(
            "/speeding?s={:.4}&w={:.4}&n={:.4}&e={:.4}",
            lat - d,
            lng - d,
            lat + d,
            lng + d
        ))
        .await;
        let r = r.map(|l| {
            l.into_iter()
                .take(15)
                .map(|s| (s, RwSignal::new(String::new())))
                .collect::<Vec<_>>()
        });
        let names: Vec<_> = r
            .as_ref()
            .map(|l| l.iter().map(|(s, n)| (s.lat, s.lng, *n)).collect())
            .unwrap_or_default();
        list.try_set(Some(r.map_err(|e| e.text)));
        // One by one, the place search is a shared free service.
        for (lat, lng, n) in names {
            let name = spot_name(lat, lng).await;
            if n.try_set(name).is_some() {
                break;
            }
        }
    });
    view! {
        <div class="safety">
            <Icon name="triangle-alert"/>
            <p><b>"Jangan ngebut. Utamakan keselamatan."</b>" Titik di bawah ini tempat rider menyentuh 100 km/jam atau lebih. Pelan-pelan saat lewat, terutama di jam rawannya."</p>
        </div>
        {move || match list.get() {
            None => view! { <p class="hint">"Memuat titik rawan"</p> }.into_any(),
            Some(Err(e)) => view! { <p class="hint">{e}</p> }.into_any(),
            Some(Ok(l)) if l.is_empty() => view! { <p class="hint">"Belum ada titik rawan ngebut di sekitarmu. Semoga tetap begitu."</p> }.into_any(),
            Some(Ok(l)) => view! {
                <ol class="spots">
                    {l.into_iter().enumerate().map(|(i, (s, name))| {
                        let (lat, lng) = (s.lat, s.lng);
                        view! {
                            <li>
                                <button class="spot-row" on:click=move |_| st.sheet.set(Some(Sheet::Spot(lat, lng)))>
                                    <i>{i + 1}</i>
                                    <span class="row-text">
                                        <b>{move || { let n = name.get(); if n.is_empty() { "Mencari nama jalan".to_string() } else { n } }}</b>
                                        <small>{peak(&s.hours).unwrap_or_default()}</small>
                                    </span>
                                    <span class="spot-count"><b>{s.speeders}</b><small>"rider"</small></span>
                                </button>
                            </li>
                        }
                    }).collect_view()}
                </ol>
            }.into_any(),
        }}
    }
}

/// One place where riders speed: the warning, when, and who.
#[component]
pub fn SpotSheet(lat: f64, lng: f64) -> impl IntoView {
    let st = store();
    let data = RwSignal::new(None::<SpotDetail>);
    let name = RwSignal::new(String::new());
    spawn_local(async move {
        match api::get::<SpotDetail>(&format!("/speeding/spot?lat={lat:.5}&lng={lng:.5}")).await {
            Ok(d) => drop(data.try_set(Some(d))),
            Err(e) => {
                st.failed(e);
                st.sheet.set(None);
                return;
            }
        }
        name.try_set(spot_name(lat, lng).await);
    });
    move || {
        data.get().map(|d| {
            let s = d.spot;
            let most = s.hours.iter().copied().max().unwrap_or(0).max(1);
            view! {
                <div class="safety big">
                    <Icon name="triangle-alert"/>
                    <p><b>"Jangan ngebut di sini"</b>"Utamakan keselamatan. Jalan ini sering dilewati dengan kecepatan tinggi."</p>
                </div>
                <p class="place"><Icon name="map-pin"/>{move || { let n = name.get(); if n.is_empty() { "Mencari nama jalan".to_string() } else { n } }}</p>
                <dl class="stats">
                    <div><dt>"Rider ngebut"</dt><dd>{s.speeders}</dd></div>
                    <div><dt>"Kali"</dt><dd>{s.passes}</dd></div>
                    <div><dt>"Tercepat"</dt><dd>{fmt::num(s.top_kmh as f64, 0)}" km/jam"</dd></div>
                </dl>
                {peak(&s.hours).map(|p| view! {
                    <h4>"Jam rawan"</h4>
                    <div class="hours" role="img" aria-label=p.clone()>
                        {s.hours.iter().copied().enumerate().map(|(h, n)| { let hot = n > 0 && n * 2 >= most; view! {
                            <i style=format!("height:{}%", 8 + 92 * n / most) class:hot=hot title=format!("{h:02}.00: {n}")></i>
                        }}).collect_view()}
                    </div>
                    <div class="hours-axis"><span>"00"</span><span>"06"</span><span>"12"</span><span>"18"</span><span>"24"</span></div>
                    <p class="hint">{p}</p>
                })}
                <h4>"Yang pernah ngebut di sini"</h4>
                <ul class="list">
                    {d.riders.into_iter().map(|r| {
                        let id = r.id;
                        let when = r.at.map(|t| format!("{} {}, {}", weekday(t), fmt::date(t), fmt::time(t)));
                        view! {
                            <li>
                                <button class="row" on:click=move |_| st.sheet.set(Some(Sheet::Rider(id)))>
                                    <span class="avatar"><Face avatar=r.avatar brand=r.bike_brand.clone() name=r.name.clone()/></span>
                                    <span class="row-text">
                                        <b>{r.name.clone()}</b>
                                        <small>{[r.bike.clone(), when, (r.passes > 1).then(|| format!("{} kali", r.passes))].into_iter().flatten().collect::<Vec<_>>().join(", ")}</small>
                                    </span>
                                    <strong class="kmh">{fmt::num(r.kmh as f64, 0)}<small>"km/jam"</small></strong>
                                </button>
                            </li>
                        }
                    }).collect_view()}
                </ul>
                {(d.hidden > 0).then(|| view! { <p class="hint">{format!("Ditambah {} rider yang memilih disembunyikan.", d.hidden)}</p> })}
            }
        })
    }
}
