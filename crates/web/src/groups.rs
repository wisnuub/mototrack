//! Panels for groups.

use crate::{
    api,
    home::share_code,
    intercom::Intercom,
    planner::{GoalMenu, PickPlace, PointMenu, Slot},
    store::{Sheet, Store, Tab, store},
    ui::*,
    weather::WeatherPanel,
};
use leptos::prelude::*;
use moto_shared::api::*;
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
            Sheet::Goal => {
                view! { <Modal title="Tujuan grup" on_close=close><GoalMenu/></Modal> }.into_any()
            }
            Sheet::Point(lat, lng) => {
                view! { <Modal title="Titik ini" on_close=close><PointMenu lat lng/></Modal> }
                    .into_any()
            }
            Sheet::Pick(slot) => {
                let title = match slot {
                    Slot::From => "Mulai dari mana?",
                    Slot::Stop => "Mau ke mana?",
                };
                view! { <Modal title on_close=close><PickPlace which=slot/></Modal> }.into_any()
            }
            Sheet::Weather => {
                view! { <Modal title="Cuaca" on_close=close><WeatherPanel/></Modal> }.into_any()
            }
            Sheet::Intercom => {
                view! { <Modal title="Intercom" on_close=close><Intercom/></Modal> }.into_any()
            }
            Sheet::Event(id) => view! {
                <Modal title="Acara" on_close=close><crate::community::EventSheet id/></Modal>
            }
            .into_any(),
            Sheet::NewEvent(at, info) => view! {
                <Modal title=if info { "Info jalan" } else { "Acara baru" } on_close=close><crate::community::NewEventForm at info/></Modal>
            }
            .into_any(),
            Sheet::Spot(lat, lng) => view! {
                <Modal title="Rawan ngebut" on_close=close><crate::community::SpotSheet lat lng/></Modal>
            }
            .into_any(),
            Sheet::Meetup(at) => view! {
                <Modal title=crate::i18n::t("Titik kumpul", "Meeting point") on_close=close><crate::ride_day::MeetupForm at/></Modal>
            }
            .into_any(),
            Sheet::Rider(id) => view! {
                <Modal title="Profil rider" on_close=close><crate::community::RiderSheet id/></Modal>
            }
            .into_any(),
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
