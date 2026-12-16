//! Panels for groups and the destination.

use crate::{
    api,
    home::share_code,
    intercom::Intercom,
    map,
    store::{Sheet, Store, Tab, store},
    ui::*,
};
use leptos::prelude::*;
use moto_shared::api::*;
use serde::Deserialize;
use uuid::Uuid;
use wasm_bindgen_futures::spawn_local;

#[component]
pub fn Sheets() -> impl IntoView {
    let st = store();
    let close = move || st.sheet.set(None);
    move || {
        st.sheet.get().map(|s| match s {
            Sheet::Groups => {
                view! { <Modal title="Grup" on_close=close><Switcher/></Modal> }.into_any()
            }
            Sheet::NewGroup => {
                view! { <Modal title="Buat grup" on_close=close><NewGroupForm/></Modal> }.into_any()
            }
            Sheet::JoinGroup => {
                view! { <Modal title="Gabung grup" on_close=close><JoinForm/></Modal> }.into_any()
            }
            Sheet::GroupSettings => {
                view! { <Modal title="Pengaturan grup" on_close=close><Settings/></Modal> }
                    .into_any()
            }
            Sheet::Destination(at) => {
                view! { <Modal title="Tujuan grup" on_close=close><DestinationForm at/></Modal> }
                    .into_any()
            }
            Sheet::Intercom => {
                view! { <Modal title="Intercom" on_close=close><Intercom/></Modal> }.into_any()
            }
        })
    }
}

#[component]
fn Switcher() -> impl IntoView {
    let st = store();
    view! {
        <ul class="list">
            <For each=move || st.groups.get() key=|g| (g.id, g.name.clone(), g.unread, g.members.len()) let:g>
                <li>
                    <button class="row" class:selected=move || st.current.get() == Some(g.id) on:click=move |_| { st.select(Some(g.id)); st.sheet.set(None) }>
                        <span class="row-text"><b>{g.name.clone()}</b><small>{g.members.len()}" rider"</small></span>
                        {(g.unread > 0).then(|| view! { <em class="badge">{g.unread}</em> })}
                        <Show when=move || st.current.get() == Some(g.id)><Icon name="check"/></Show>
                    </button>
                </li>
            </For>
        </ul>
        <div class="stack">
            <button class="btn big" on:click=move |_| st.sheet.set(Some(Sheet::NewGroup))><Icon name="plus"/>"Buat grup"</button>
            <button class="btn big" on:click=move |_| st.sheet.set(Some(Sheet::JoinGroup))>"Masukkan kode"</button>
        </div>
    }
}

/// Shows the group that was just created or joined.
fn opened(st: Store, r: api::Res<Group>) -> bool {
    match r {
        Ok(g) => {
            let id = g.id;
            st.put_group(g);
            st.select(Some(id));
            st.tab.set(Tab::Map);
            true
        }
        Err(e) => {
            st.failed(e);
            false
        }
    }
}

#[component]
fn NewGroupForm() -> impl IntoView {
    let st = store();
    let name = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    view! {
        <form class="stack" on:submit=move |e| {
            e.prevent_default();
            busy.set(true);
            spawn_local(async move {
                let ok = opened(st, api::post("/groups", &NewGroup { name: name.get_untracked() }).await);
                busy.set(false);
                if ok { st.sheet.set(Some(Sheet::GroupSettings)) }
            });
        }>
            <Field label="Nama grup" value=name max=40 hint="Misalnya: Sunmori Bogor"/>
            <button class="btn primary big" disabled=move || busy.get() || name.with(|n| n.trim().is_empty())>"Buat grup"</button>
        </form>
    }
}

#[component]
fn JoinForm() -> impl IntoView {
    let st = store();
    let code = RwSignal::new(invited_code().unwrap_or_default());
    let busy = RwSignal::new(false);
    view! {
        <form class="stack" on:submit=move |e| {
            e.prevent_default();
            busy.set(true);
            spawn_local(async move {
                let ok = opened(st, api::post("/groups/join", &JoinGroup { code: code.get_untracked() }).await);
                busy.set(false);
                if ok { st.sheet.set(None) }
            });
        }>
            <label class="field">
                <span>"Kode grup"</span>
                <input class="code" maxlength="8" autocapitalize="characters" autocomplete="off" spellcheck="false"
                    prop:value=code on:input=move |e| code.set(event_target_value(&e).to_uppercase())/>
                <small>"6 huruf dan angka dari temanmu"</small>
            </label>
            <button class="btn primary big" disabled=move || busy.get() || code.with(|c| c.trim().len() < 6)>"Gabung"</button>
        </form>
    }
}

/// `?kode=ABC123` from an invitation link.
pub fn invited_code() -> Option<String> {
    let q = window().location().search().ok()?;
    let c: String = q
        .split_once("kode=")?
        .1
        .chars()
        .take_while(char::is_ascii_alphanumeric)
        .take(8)
        .collect();
    (c.len() >= 6).then_some(c)
}

#[component]
fn Settings() -> impl IntoView {
    let st = store();
    let Some(first) = untrack(|| st.group()) else {
        return ().into_any();
    };
    let id = first.id;
    let g = Memo::new(move |_| st.group());
    let mine = Memo::new(move |_| g.get().is_some_and(|g| g.owner == st.my_id()));
    let name = RwSignal::new(first.name);
    let leaving = RwSignal::new(false);
    let patch = move |b: GroupPatch| {
        spawn_local(async move {
            match api::patch::<Group>(&format!("/groups/{id}"), &b).await {
                Ok(g) => st.put_group(g),
                Err(e) => st.failed(e),
            }
        })
    };
    let rename = move || {
        patch(GroupPatch {
            name: Some(name.get_untracked()),
            ..Default::default()
        });
        st.toast("Nama grup disimpan");
    };
    let new_code = move |_| {
        spawn_local(async move {
            match api::post::<Group>(&format!("/groups/{id}/code"), &()).await {
                Ok(g) => {
                    st.put_group(g);
                    st.toast("Kode lama tidak berlaku lagi")
                }
                Err(e) => st.failed(e),
            }
        })
    };
    let remove = move |user: Uuid| {
        spawn_local(async move {
            match api::delete(&format!("/groups/{id}/members/{user}"), &()).await {
                Ok(()) => st.load_groups().await,
                Err(e) => st.failed(e),
            }
        })
    };
    let leave = move |_| {
        spawn_local(async move {
            match api::delete(&format!("/groups/{id}"), &()).await {
                Ok(()) => {
                    st.sheet.set(None);
                    st.load_groups().await
                }
                Err(e) => st.failed(e),
            }
        })
    };
    view! {
        <div class="code-card">
            <small>"Kode undangan"</small>
            <strong>{move || g.get().map(|g| g.code)}</strong>
            <div class="row-buttons">
                <button class="btn primary" on:click=move |_| share_code(st)><Icon name="share-2"/>"Bagikan"</button>
                <Show when=move || mine.get()><button class="btn" on:click=new_code>"Ganti kode"</button></Show>
            </div>
        </div>
        <Toggle
            label="Tampilkan posisiku di grup ini"
            hint="Matikan untuk sembunyi dari grup ini saja"
            on=Signal::derive(move || g.get().is_some_and(|g| g.sharing))
            set=move |on| patch(GroupPatch { sharing: Some(on), ..Default::default() })
        />
        <Show when=move || mine.get()>
            <form class="inline" on:submit=move |e| { e.prevent_default(); rename() }>
                <Field label="Nama grup" value=name max=40/>
                <button class="btn">"Simpan"</button>
            </form>
        </Show>
        <h3>"Anggota"</h3>
        <ul class="list">
            <For each=move || g.get().map(|g| g.members).unwrap_or_default() key=|m| (m.id, m.owner) let:m>
                <li class="row">
                    <span class="row-text"><b>{m.name.clone()}</b><small>{m.username.clone().map(|u| format!("@{u}"))}</small></span>
                    {m.owner.then(|| view! { <small>"Pemilik"</small> })}
                    <Show when=move || mine.get() && m.id != st.my_id()>
                        <button class="btn small" on:click=move |_| remove(m.id)>"Keluarkan"</button>
                    </Show>
                </li>
            </For>
        </ul>
        <Show
            when=move || leaving.get()
            fallback=move || view! { <button class="btn danger" on:click=move |_| leaving.set(true)><Icon name="log-out"/>"Keluar dari grup"</button> }
        >
            <p>"Yakin keluar? Kamu perlu kode undangan untuk masuk lagi."</p>
            <div class="row-buttons">
                <button class="btn danger" on:click=leave>"Ya, keluar"</button>
                <button class="btn" on:click=move |_| leaving.set(false)>"Batal"</button>
            </div>
        </Show>
    }
    .into_any()
}

// ---- Destination ----

#[derive(Deserialize)]
struct Photon {
    features: Vec<Feature>,
}
#[derive(Deserialize)]
struct Feature {
    properties: Props,
    geometry: Point,
}
#[derive(Deserialize)]
struct Point {
    coordinates: (f64, f64),
}
#[derive(Deserialize)]
struct Props {
    name: Option<String>,
    street: Option<String>,
    city: Option<String>,
    county: Option<String>,
    state: Option<String>,
}

/// OpenStreetMap place search, preferring results near the visible map.
async fn find_places(q: &str) -> Option<Vec<(Place, String)>> {
    let (lat, lng) = map::center();
    let q = String::from(js_sys::encode_uri_component(q));
    // The box covers Indonesia.
    let url = format!(
        "https://photon.komoot.io/api/?q={q}&limit=8&lat={lat:.2}&lon={lng:.2}&bbox=94,-11.5,142,7"
    );
    let r: Photon = gloo_net::http::Request::get(&url)
        .send()
        .await
        .ok()?
        .json()
        .await
        .ok()?;
    let place = |f: Feature| {
        let p = f.properties;
        let name = p.name.or_else(|| p.street.clone())?;
        let mut area: Vec<String> = [p.street, p.city, p.county, p.state]
            .into_iter()
            .flatten()
            .filter(|a| *a != name)
            .collect();
        area.dedup();
        let (lng, lat) = f.geometry.coordinates;
        Some((
            Place {
                name: name.chars().take(80).collect(),
                lat,
                lng,
            },
            area.join(", "),
        ))
    };
    Some(r.features.into_iter().filter_map(place).collect())
}

fn save_destination(st: Store, d: Option<Place>) {
    let Some(id) = st.current.get_untracked() else {
        return;
    };
    spawn_local(async move {
        let b = GroupPatch {
            destination: Some(d.clone()),
            ..Default::default()
        };
        match api::patch::<Group>(&format!("/groups/{id}"), &b).await {
            Ok(g) => {
                st.put_group(g);
                st.sheet.set(None);
                if let Some(d) = d {
                    map::fly_to(d.lat, d.lng);
                }
            }
            Err(e) => st.failed(e),
        }
    })
}

#[component]
fn DestinationForm(at: Option<(f64, f64)>) -> impl IntoView {
    match at {
        Some((lat, lng)) => view! { <PointForm lat lng/> }.into_any(),
        None => view! { <SearchForm/> }.into_any(),
    }
}

#[component]
fn PointForm(lat: f64, lng: f64) -> impl IntoView {
    let st = store();
    let name = RwSignal::new(String::new());
    view! {
        <form class="stack" on:submit=move |e| { e.prevent_default(); save_destination(st, Some(Place { name: name.get_untracked(), lat, lng })) }>
            <p>"Titik yang kamu tahan di peta jadi tujuan grup."</p>
            <Field label="Nama tujuan" value=name max=80 hint="Misalnya: Titik kumpul SPBU Ciawi"/>
            <button class="btn primary big" disabled=move || name.with(|n| n.trim().is_empty())>"Jadikan tujuan"</button>
        </form>
    }
}

#[component]
fn SearchForm() -> impl IntoView {
    let st = store();
    let query = RwSignal::new(String::new());
    let found = RwSignal::new(None::<Vec<(Place, String)>>);
    let busy = RwSignal::new(false);
    let search = move || {
        let q = query.get_untracked();
        if q.trim().len() < 3 || busy.get_untracked() {
            return;
        }
        busy.set(true);
        spawn_local(async move {
            let r = find_places(q.trim()).await;
            busy.set(false);
            if r.is_none() {
                st.toast("Pencarian tempat sedang tidak bisa dipakai. Tahan di peta untuk memilih titik.");
            }
            found.set(r);
        });
    };
    let row = move |(p, area): (Place, String)| {
        let (title, place) = (p.name.clone(), StoredValue::new(p));
        view! {
            <li><button class="row" on:click=move |_| save_destination(st, Some(place.get_value()))>
                <Icon name="map-pin"/><span class="row-text"><b>{title}</b><small>{area}</small></span>
            </button></li>
        }
    };
    view! {
        <form class="inline" on:submit=move |e| { e.prevent_default(); search() }>
            <Field label="Cari tempat" value=query max=80/>
            <button class="btn primary" disabled=busy aria-label="Cari"><Icon name="search"/></button>
        </form>
        <ul class="list">
            {move || found.get().map(|f| match f.is_empty() {
                true => view! { <li class="hint">"Tidak ketemu. Coba nama lain, atau tahan di peta."</li> }.into_any(),
                false => f.into_iter().map(row).collect_view().into_any(),
            })}
        </ul>
        <p class="hint">"Bisa juga: tutup panel ini, lalu tahan jari di peta."</p>
        <Show when=move || st.group().is_some_and(|g| g.destination.is_some())>
            <button class="btn danger" on:click=move |_| save_destination(st, None)>"Hapus tujuan"</button>
        </Show>
    }
}
