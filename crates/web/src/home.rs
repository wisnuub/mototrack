//! Map screen: riders on the map, everything else in the sheet below it.

use crate::{
    api, catalog, fmt, map, native,
    store::{Sheet, Store, Tab, store},
    ui::*,
};
use leptos::{ev::PointerEvent, html, prelude::*};
use moto_shared::api::*;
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
    logo: Option<String>,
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
        if st.current.get_untracked().is_some() && st.tab.get_untracked() == Tab::Map {
            st.sheet.set(Some(Sheet::Destination(Some((lat, lng)))));
        }
    });
    let follow = Closure::<dyn Fn(String)>::new(move |id| following.set(id));
    map::init("map", untrack(|| st.dark()), &pick, &follow);
    pick.forget();
    follow.forget();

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
        let members = if st.track.with(Option::is_some) {
            vec![]
        } else {
            st.group().map(|g| g.members).unwrap_or_default()
        };
        let pins: Vec<Pin> = members
            .into_iter()
            .filter_map(|m| {
                let l = m.last?;
                Some(Pin {
                    id: m.id,
                    name: fmt::first_name(&m.name).into(),
                    initials: fmt::initials(&m.name),
                    logo: m.bike_brand.as_deref().and_then(catalog::logo_url),
                    lat: l.pos.lat,
                    lng: l.pos.lng,
                    heading: l.pos.heading,
                    speed: l.pos.speed_kmh,
                    me: m.id == me,
                    stale: now - l.at > STALE_MS,
                    sos: m.sos,
                })
            })
            .collect();
        map::riders(&serde_json::to_string(&pins).expect("serializable"));
    });
    Effect::new(move |_| {
        match st
            .group()
            .and_then(|g| g.destination)
            .filter(|_| st.track.with(Option::is_none))
        {
            Some(d) => map::destination(&d.name, d.lat, d.lng),
            None => map::destination("", 0.0, 0.0),
        }
    });
    Effect::new(move |_| {
        st.track.with(|t| match t {
            Some(t) => map::track(&serde_json::to_string(&t.line).expect("serializable")),
            None => map::track(""),
        })
    });
}

#[component]
pub fn MapTab(following: RwSignal<String>) -> impl IntoView {
    let st = store();
    // 0 peek, 1 half, 2 full
    let stop = RwSignal::new(1u8);
    let drag = RwSignal::new(None::<f64>);
    let start = StoredValue::new((0.0, 0.0));
    let panel = NodeRef::<html::Section>::new();
    let down = move |e: PointerEvent| {
        if let Some(p) = panel.get_untracked() {
            let height = p.get_bounding_client_rect().height();
            start.set_value((e.client_y() as f64, height));
            if let Some(t) = e
                .target()
                .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
            {
                let _ = t.set_pointer_capture(e.pointer_id());
            }
            drag.set(Some(height));
        }
    };
    let moved = move |e: PointerEvent| {
        if drag.get_untracked().is_some() {
            let (y, h) = start.get_value();
            drag.set(Some(h + y - e.client_y() as f64));
        }
    };
    let up = move |e: PointerEvent| {
        if drag.get_untracked().is_none() {
            return;
        }
        drag.set(None);
        let dy = start.get_value().0 - e.client_y() as f64;
        stop.update(|s| {
            *s = match dy {
                d if d.abs() < 6.0 => (*s + 1) % 3,
                d if d > 220.0 => 2,
                d if d < -220.0 => 0,
                d if d > 0.0 => (*s + 1).min(2),
                _ => s.saturating_sub(1),
            }
        });
    };
    view! {
        <div class="map-top">
            <button class="group-pill" on:click=move |_| st.sheet.set(Some(Sheet::Groups))>
                <Icon name="users"/>
                <span>{move || st.group().map(|g| g.name).unwrap_or_else(|| "Pilih grup".into())}</span>
                <Icon name="chevron-down"/>
            </button>
            <Show when=move || st.current.get().is_some()>
                <button class="round float" aria-label="Pengaturan grup" on:click=move |_| st.sheet.set(Some(Sheet::GroupSettings))>
                    <Icon name="settings"/>
                </button>
            </Show>
        </div>
        <Show when=move || st.track.with(Option::is_none) fallback=TrackCard>
            <section
                class=move || format!("sheet stop-{}", stop.get())
                class:dragging=move || drag.get().is_some()
                style:height=move || drag.get().map(|h| format!("{h}px")).unwrap_or_default()
                node_ref=panel
            >
                <div class="map-buttons">
                    <button
                        class="round float"
                        class:on=move || following.get() == st.my_id().to_string()
                        aria-label="Ke posisi saya"
                        on:click=move |_| if !map::follow(&st.my_id().to_string()) {
                            st.toast("Posisimu belum terlihat. Mulai riding atau bagikan lokasi dulu.")
                        }
                    ><Icon name="locate-fixed"/></button>
                    <button class="round float" aria-label="Tampilkan semua rider" on:click=move |_| map::fit()><Icon name="users"/></button>
                </div>
                <div class="grip" on:pointerdown=down on:pointermove=moved on:pointerup=up on:pointercancel=up><i></i></div>
                <div class="sheet-body">
                    <Show when=move || st.current.get().is_some() fallback=NoGroup>
                        <SosBanner/>
                        <RidePanel/>
                        <DestinationRow/>
                        <Members following/>
                    </Show>
                </div>
            </section>
        </Show>
    }
}

#[component]
fn NoGroup() -> impl IntoView {
    let st = store();
    view! {
        <div class="empty">
            <h2>"Belum ada grup"</h2>
            <p>"Buat grup untuk teman ridingmu, atau gabung dengan kode yang mereka kirim."</p>
            <button class="btn primary big" on:click=move |_| st.sheet.set(Some(Sheet::NewGroup))>"Buat grup"</button>
            <button class="btn big" on:click=move |_| st.sheet.set(Some(Sheet::JoinGroup))>"Masukkan kode"</button>
        </div>
    }
}

fn my_place(st: Store) -> Option<(f64, f64)> {
    let me = st.me.get_untracked()?.id;
    st.groups.with_untracked(|g| {
        let m = g.iter().flat_map(|g| &g.members).find(|m| m.id == me)?;
        m.last.as_ref().map(|l| (l.pos.lat, l.pos.lng))
    })
}

fn send_sos(st: Store, on: bool) {
    spawn_local(async move {
        let at = my_place(st);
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
                    <a class="btn small" target="_blank" rel="noopener" href=directions(lat, lng)>"Rute"</a>
                })}
            </div>
        }
    };
    view! { <For each=move || who.get() key=|m| (m.id, m.last.is_some()) children=banner/> }
}

fn directions(lat: f64, lng: f64) -> String {
    format!("https://www.google.com/maps/dir/?api=1&destination={lat},{lng}&travelmode=two-wheeler")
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
            } else {
                view! {
                    <button class="btn big" class:primary=move || !sharing.get() on:click=move |_| native::share(st, !sharing.get_untracked())>
                        {move || if sharing.get() { "Berhenti bagikan" } else { "Bagikan lokasi" }}
                    </button>
                }.into_any()
            }}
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
        </div>
        <Show when=move || is_native.get() && !riding.get()>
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
fn DestinationRow() -> impl IntoView {
    let st = store();
    let dest = Memo::new(move |_| st.group().and_then(|g| g.destination));
    let away = move || {
        let d = dest.get()?;
        let me = st.my_id();
        let l = st.group()?.members.into_iter().find(|m| m.id == me)?.last?;
        Some(moto_shared::geo::distance_m((l.pos.lat, l.pos.lng), (d.lat, d.lng)) / 1000.0)
    };
    let edit = move |_| st.sheet.set(Some(Sheet::Destination(None)));
    view! {
        <div class="dest-row">
            <Icon name="flag"/>
            {move || match dest.get() {
                Some(d) => view! {
                    <button class="dest-text" on:click=move |_| map::fly_to(d.lat, d.lng)>
                        <b>{d.name.clone()}</b>
                        <small>{move || away().map(|k| format!("{} km garis lurus", fmt::km(k))).unwrap_or_else(|| "Tujuan grup".into())}</small>
                    </button>
                    <a class="btn small" target="_blank" rel="noopener" href=directions(d.lat, d.lng)>"Rute"</a>
                    <button class="round" aria-label="Ubah tujuan" on:click=edit><Icon name="pencil"/></button>
                }.into_any(),
                None => view! {
                    <button class="dest-text" on:click=edit>
                        <b>"Atur tujuan atau titik kumpul"</b>
                        <small>"Cari nama tempat, atau tahan di peta"</small>
                    </button>
                }.into_any(),
            }}
        </div>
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
    let face = Memo::new(move |_| m.get().map(|m| (m.bike_brand, fmt::initials(&m.name))));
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
                    {move || face.get().map(|(brand, initials)| match brand {
                        Some(b) => view! { <BrandTile id=b/> }.into_any(),
                        None => view! { <b>{initials}</b> }.into_any(),
                    })}
                </span>
                <span class="member-text">
                    <b>
                        {move || m.get().map(|m| m.name)}
                        {move || (id == st.my_id()).then_some(" (kamu)")}
                        <Show when=move || m.get().is_some_and(|m| m.owner)><Icon name="crown"/></Show>
                    </b>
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
        st.tab.set(Tab::Me);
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
                        <div><dt>"Total waktu"</dt><dd>{fmt::duration(r.duration_ms)}</dd></div>
                        <div><dt>"Rata-rata"</dt><dd>{fmt::num(r.avg_speed_kmh as f64, 0)}" km/jam"</dd></div>
                    </dl>
                    {t.line.is_empty().then(|| view! { <p class="hint">"Tidak ada titik GPS yang tercatat."</p> })}
                }
            })}
        </section>
    }
}
