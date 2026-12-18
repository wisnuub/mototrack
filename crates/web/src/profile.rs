use crate::{
    api, fmt,
    store::{Tab, store},
    ui::*,
};
use leptos::prelude::*;
use moto_shared::{api::*, trust::Verdict};
use wasm_bindgen_futures::spawn_local;

type Rides = RwSignal<Option<Vec<Ride>>>;

#[component]
pub fn MeTab() -> impl IntoView {
    let st = store();
    let rides: Rides = RwSignal::new(None);
    // Reload once a finished ride has been uploaded.
    let pending = Memo::new(move |_| st.phone.with(|p| (p.uploading, p.ride.is_some())));
    Effect::new(move |_| {
        pending.get();
        spawn_local(async move {
            match api::get("/rides").await {
                Ok(r) => rides.set(Some(r)),
                Err(e) => st.failed(e),
            }
        });
    });
    let counted = move || {
        let ok = |r: &&Ride| r.verdict == Verdict::Verified;
        rides.with(|r| {
            r.iter()
                .flatten()
                .filter(ok)
                .map(|r| r.distance_km)
                .sum::<f64>()
        })
    };
    view! {
        <section class="page">
            <header class="page-head">
                <AvatarEdit/>
                <div>
                    <h1>{move || st.me.with(|m| m.as_ref().map(|m| m.name.clone()))}</h1>
                    <small>{move || st.me.with(|m| m.as_ref().and_then(|m| m.username.clone()).map(|u| format!("@{u}")))}</small>
                    {move || st.me.with(|m| m.as_ref().is_some_and(|m| m.official)).then(|| view! { <crate::community::Official/> })}
                </div>
                <p class="total"><b>{move || fmt::num(counted(), 0)}</b>" km terverifikasi"</p>
            </header>
            {move || {
                let t = st.me.with(|m| m.as_ref().map(|m| m.titles.clone()).unwrap_or_default());
                (!t.is_empty()).then(|| view! {
                    <div class="title-chips">
                        {t.into_iter().map(|b| view! { <crate::community::TitleChip board=b/> }).collect_view()}
                        <small>"Gelarmu bulan ini, dari juara 1 bulan lalu"</small>
                    </div>
                })
            }}
            <DeviceCard/>
            <h2>"Riwayat ride"</h2>
            {move || match rides.get() {
                None => view! { <p class="hint">"Memuat riwayat"</p> }.into_any(),
                Some(r) if r.is_empty() => view! { <p class="hint">"Belum ada ride. Tekan Mulai riding di Peta saat siap jalan."</p> }.into_any(),
                Some(r) => view! { <ul class="rides">{r.into_iter().map(|r| view! { <RideRow r rides/> }).collect_view()}</ul> }.into_any(),
            }}
            <Account/>
        </section>
    }
}

/// Profile photo: shown on the map, in groups and on the boards.
#[component]
fn AvatarEdit() -> impl IntoView {
    let st = store();
    let face = Memo::new(move |_| {
        st.me
            .with(|m| m.as_ref().map(|m| (m.avatar, m.name.clone())))
    });
    let got = move |v: serde_json::Value| {
        if let Ok(m) = serde_json::from_value::<Me>(v) {
            st.me.set(Some(m));
            spawn_local(st.load_groups());
        }
    };
    let remove = move || {
        spawn_local(async move {
            match api::remove::<Me>("/me/avatar").await {
                Ok(m) => {
                    st.me.set(Some(m));
                    st.load_groups().await;
                }
                Err(e) => st.failed(e),
            }
        })
    };
    let has = move || face.with(|f| f.as_ref().is_some_and(|f| f.0.is_some()));
    view! {
        <div class="me-face">
            <span class="avatar big">
                {move || face.get().map(|(avatar, name)| view! { <Face avatar name/> })}
            </span>
            <PhotoPicker path="/me/avatar".to_string() class="me-face-pick" text="Ganti foto" done=got/>
            <Show when=has>
                <ConfirmButton class="me-face-remove round" label="Hapus foto profil" action=remove/>
            </Show>
        </div>
    }
}

#[component]
fn DeviceCard() -> impl IntoView {
    let st = store();
    let device = Memo::new(move |_| st.phone.with(|p| p.native.then(|| p.device.clone())));
    move || {
        device.get().map(|d| {
            let (class, icon, title, text) = match d {
                Some(d) if d.trusted => (
                    "good",
                    "shield-check",
                    "HP ini terverifikasi",
                    "Ride dari HP ini bisa masuk Hall of Fame.".to_string(),
                ),
                Some(d) => (
                    "warn",
                    "shield-alert",
                    "HP ini belum bisa masuk Hall of Fame",
                    format!(
                        "{}. Peta live, obrolan, intercom, dan riwayat ride tetap jalan normal.",
                        d.problem.unwrap_or_default()
                    ),
                ),
                None => (
                    "",
                    "shield-alert",
                    "Memeriksa keamanan HP",
                    "Butuh koneksi internet sebentar.".into(),
                ),
            };
            view! {
                <div class=format!("notice {class}")>
                    <Icon name=icon/><span><b>{title}</b><small>{text}</small></span>
                </div>
            }
        })
    }
}

#[component]
fn RideRow(r: Ride, rides: Rides) -> impl IntoView {
    let st = store();
    let open = RwSignal::new(false);
    let id = r.id;
    let (class, icon, label) = match r.verdict {
        _ if !r.finished => ("live", "navigation", "Sedang berjalan"),
        Verdict::Verified => ("ok", "shield-check", r.verdict.label()),
        Verdict::Unranked => ("unsure", "shield-alert", r.verdict.label()),
        _ => ("bad", "shield-alert", r.verdict.label()),
    };
    let reasons = StoredValue::new(r.reasons.clone());
    let show = move |_| {
        spawn_local(async move {
            match api::get::<RideTrack>(&format!("/rides/{id}")).await {
                Ok(t) => {
                    st.track_return.set(Some(Tab::Me));
                    st.track.set(Some(t));
                    st.tab.set(Tab::Map)
                }
                Err(e) => st.failed(e),
            }
        })
    };
    let delete = move |_| {
        spawn_local(async move {
            match api::delete(&format!("/rides/{id}"), &()).await {
                Ok(()) => rides.update(|r| {
                    if let Some(r) = r {
                        r.retain(|r| r.id != id)
                    }
                }),
                Err(e) => st.failed(e),
            }
        })
    };
    view! {
        <li>
            <button class="row" aria-expanded=move || open.get().to_string() on:click=move |_| open.update(|o| *o = !*o)>
                <span class="row-text">
                    <b>{fmt::km(r.distance_km)}" km"</b>
                    <small>{fmt::date(r.started_at)}", "{fmt::time(r.started_at)}{r.bike.map(|b| format!(", {b}"))}</small>
                </span>
                <span class=format!("verdict {class}")><Icon name=icon/>{label}</span>
            </button>
            <Show when=move || open.get()>
                <div class="ride-more">
                    <p>{fmt::duration(r.moving_ms)}" jalan, rata-rata "{fmt::num(r.avg_speed_kmh as f64, 0)}" km/jam"</p>
                    <ul>{reasons.get_value().iter().map(|r| view! { <li>{r.label()}</li> }).collect_view()}</ul>
                    <div class="row-buttons">
                        <button class="btn" on:click=show><Icon name="map"/>"Lihat rute"</button>
                        <button class="btn danger" disabled=!r.finished on:click=delete><Icon name="trash-2"/>"Hapus"</button>
                    </div>
                </div>
            </Show>
        </li>
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Edit {
    Profile,
    Password,
    Delete,
}

#[component]
fn Account() -> impl IntoView {
    let st = store();
    let edit = RwSignal::new(None::<Edit>);
    let hidden = Signal::derive(move || st.me.with(|m| m.as_ref().is_some_and(|m| m.hof_hidden)));
    let hide = move |on: bool| {
        spawn_local(async move {
            match api::patch::<Me>(
                "/me",
                &MePatch {
                    hof_hidden: Some(on),
                    ..Default::default()
                },
            )
            .await
            {
                Ok(m) => st.me.set(Some(m)),
                Err(e) => st.failed(e),
            }
        })
    };
    let sign_out = move |_| {
        spawn_local(async move {
            let _ = api::post::<()>("/auth/signout", &()).await;
            st.leave();
        })
    };
    let close = move || edit.set(None);
    view! {
        <h2>"Pengaturan"</h2>
        <Toggle label="Sembunyikan saya dari Hall of Fame" hint="Nama dan jarakmu tidak tampil ke publik" on=hidden set=hide/>
        <div class="field">
            <span>"Tampilan"</span>
            <div class="periods">
                {[(None, "Ikut HP"), (Some("light"), "Terang"), (Some("dark"), "Gelap")].map(|(t, label)| view! {
                    <button aria-pressed=move || (st.theme.get().as_deref() == t).to_string() on:click=move |_| st.set_theme(t)>{label}</button>
                })}
            </div>
        </div>
        <div class="stack">
            <button class="btn" on:click=move |_| edit.set(Some(Edit::Profile))>"Ubah nama dan username"</button>
            <button class="btn" on:click=move |_| edit.set(Some(Edit::Password))>"Ganti password"</button>
            <button class="btn" on:click=sign_out><Icon name="log-out"/>"Keluar"</button>
            <button class="btn danger" on:click=move |_| edit.set(Some(Edit::Delete))>"Hapus akun"</button>
        </div>
        {move || st.phone.with(|p| p.version.clone()).map(|v| view! { <p class="hint center">"MotoTrack "{v}</p> })}
        {move || edit.get().map(|e| match e {
            Edit::Profile => view! { <Modal title="Profil" on_close=close><ProfileForm edit/></Modal> }.into_any(),
            Edit::Password => view! { <Modal title="Ganti password" on_close=close><PasswordForm edit/></Modal> }.into_any(),
            Edit::Delete => view! { <Modal title="Hapus akun" on_close=close><DeleteForm/></Modal> }.into_any(),
        })}
    }
}

#[component]
fn ProfileForm(edit: RwSignal<Option<Edit>>) -> impl IntoView {
    let st = store();
    let me = st.me.get_untracked();
    let name = RwSignal::new(me.as_ref().map(|m| m.name.clone()).unwrap_or_default());
    let username = RwSignal::new(me.and_then(|m| m.username).unwrap_or_default());
    let save = move || {
        let b = MePatch {
            name: Some(name.get_untracked()),
            username: Some(username.get_untracked()),
            hof_hidden: None,
        };
        spawn_local(async move {
            match api::patch::<Me>("/me", &b).await {
                Ok(m) => {
                    st.me.set(Some(m));
                    edit.set(None);
                    st.load_groups().await;
                }
                Err(e) => st.failed(e),
            }
        })
    };
    view! {
        <form class="stack" on:submit=move |e| { e.prevent_default(); save() }>
            <Field label="Nama" value=name max=40/>
            <Field label="Username" value=username max=20 hint="Huruf, angka, garis bawah"/>
            <button class="btn primary big">"Simpan"</button>
        </form>
    }
}

#[component]
fn PasswordForm(edit: RwSignal<Option<Edit>>) -> impl IntoView {
    let st = store();
    let [old, new] = std::array::from_fn(|_| RwSignal::new(String::new()));
    let save = move || {
        let b = PasswordChange {
            old: old.get_untracked(),
            new: new.get_untracked(),
        };
        spawn_local(async move {
            match api::post::<Session>("/me/password", &b).await {
                Ok(s) => {
                    edit.set(None);
                    st.signed_in(s);
                    st.toast("Password diganti. Perangkat lain sudah dikeluarkan.")
                }
                Err(e) => st.failed(e),
            }
        })
    };
    view! {
        <form class="stack" on:submit=move |e| { e.prevent_default(); save() }>
            <Field label="Password lama" value=old kind="password" autocomplete="current-password"/>
            <Field label="Password baru" value=new kind="password" autocomplete="new-password" hint="Minimal 8 karakter"/>
            <button class="btn primary big">"Ganti password"</button>
        </form>
    }
}

#[component]
fn DeleteForm() -> impl IntoView {
    let st = store();
    let password = RwSignal::new(String::new());
    let delete = move || {
        let b = DeleteAccount {
            password: password.get_untracked(),
        };
        spawn_local(async move {
            match api::delete("/me", &b).await {
                Ok(()) => st.leave(),
                Err(e) => st.failed(e),
            }
        })
    };
    view! {
        <form class="stack" on:submit=move |e| { e.prevent_default(); delete() }>
            <p>"Semua ride, motor, dan pesanmu ikut terhapus dan tidak bisa dikembalikan."</p>
            <Field label="Password" value=password kind="password" autocomplete="current-password"/>
            <button class="btn danger big">"Hapus akun selamanya"</button>
        </form>
    }
}
