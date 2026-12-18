//! One bike: its photos, service history and modifications.

use crate::{
    api, catalog, fmt,
    garage::{Bikes, Step, Steps, oil_bar},
    store::{Store, store},
    ui::*,
};
use leptos::{html, prelude::*};
use moto_shared::api::*;
use uuid::Uuid;
use wasm_bindgen_futures::spawn_local;

pub const MAX_PHOTOS: usize = 12;

/// Part, label and how many km it usually lasts (0 = no interval).
const SERVICE: [(&str, &str, i32); 11] = [
    ("oil", "Ganti oli", 0),
    ("vbelt", "V-belt", 8_000),
    ("chain", "Rantai", 5_000),
    ("brake_front", "Kampas rem depan", 10_000),
    ("brake_rear", "Kampas rem belakang", 12_000),
    ("tire_front", "Ban depan", 10_000),
    ("tire_rear", "Ban belakang", 8_000),
    ("full_service", "Servis lengkap", 5_000),
    ("battery", "Aki", 0),
    ("spark_plug", "Busi", 8_000),
    ("other", "Lainnya", 0),
];

const MODS: [(&str, &str); 15] = [
    ("exhaust", "Knalpot"),
    ("shockbreaker", "Shockbreaker"),
    ("rims", "Velg"),
    ("tires", "Ban"),
    ("brake", "Rem"),
    ("lamp", "Lampu"),
    ("handle_bar", "Setang"),
    ("stabilizer", "Stabilizer"),
    ("seat", "Jok"),
    ("windshield", "Windshield"),
    ("body_kit", "Bodi"),
    ("ecu_cdi", "ECU atau CDI"),
    ("air_filter", "Filter udara"),
    ("phone_holder", "Holder HP"),
    ("other", "Lainnya"),
];

fn label(kind: LogKind, part: &str) -> String {
    let found = match kind {
        LogKind::Service => SERVICE.iter().find(|p| p.0 == part).map(|p| p.1),
        LogKind::Mod => MODS.iter().find(|p| p.0 == part).map(|p| p.1),
    };
    found.unwrap_or(part).into()
}

fn rupiah(v: i32) -> String {
    format!("Rp{}", fmt::num(v as f64, 0))
}

pub fn mod_label(part: &str) -> String {
    label(LogKind::Mod, part)
}

/// "2026-12-18" -> "18 Des"
pub fn day(s: &str) -> String {
    // Noon, so no time zone moves it to another day.
    let at = js_sys::Date::parse(&format!("{s}T12:00:00"));
    if at.is_finite() {
        fmt::date(at as i64)
    } else {
        s.into()
    }
}

fn today() -> String {
    let d = js_sys::Date::new_0();
    format!(
        "{}-{:02}-{:02}",
        d.get_full_year(),
        d.get_month() + 1,
        d.get_date()
    )
}

/// Button that opens the camera or gallery and adds what comes back.
#[component]
pub fn PhotoButton(
    id: Uuid,
    bikes: Bikes,
    class: &'static str,
    #[prop(into)] text: String,
) -> impl IntoView {
    let st = store();
    let done = move |v: serde_json::Value| {
        if let Ok(b) = serde_json::from_value(v) {
            bikes.set(Some(b));
        }
        spawn_local(st.load_groups());
    };
    view! { <PhotoPicker path=format!("/bikes/{id}/photos") class text multiple=true done/> }
}

#[component]
pub fn BikePage(id: Uuid, step: Steps, bikes: Bikes) -> impl IntoView {
    let st = store();
    let log = RwSignal::new(None::<Vec<LogEntry>>);
    let kind = RwSignal::new(LogKind::Service);
    let adding = RwSignal::new(false);
    spawn_local(async move {
        match api::get(&format!("/bikes/{id}/log")).await {
            Ok(l) => drop(log.try_set(Some(l))),
            Err(e) => st.failed(e),
        }
    });
    let bike = Memo::new(move |_| bikes.get().and_then(|b| b.into_iter().find(|b| b.id == id)));
    let photos = Memo::new(move |_| bike.get().map(|b| b.photos).unwrap_or_default());
    let head = move || {
        bike.get().map(|b| {
            let (s, edit) = (b.spec.clone(), StoredValue::new(b.spec));
            let brand = s.brand.clone();
            view! {
                <div class="bike-head">
                    <BrandTile id=s.brand.clone()/>
                    <span class="bike-name">
                        <small>{move || catalog::brand_name(&brand)}{s.year.map(|y| format!(", {y}"))}{s.cc.filter(|c| *c > 0).map(|c| format!(", {c} cc"))}</small>
                        <b>{s.model.clone()}</b>
                    </span>
                    {s.plate.clone().map(|p| view! { <Plate text=p/> })}
                </div>
                <div class="bike-stats">
                    <span><b>{fmt::num(s.odometer_km as f64, 0)}</b>" km odometer"</span>
                    <span><b>{fmt::num(b.ridden_km, 0)}</b>" km tercatat"</span>
                    <button class="btn small" on:click=move |_| step.set(Some(Step::Detail(Some(id), edit.get_value())))><Icon name="pencil"/>"Ubah data"</button>
                </div>
            }
        })
    };
    let tab = move |k: LogKind, text: &'static str| {
        view! {
            <button aria-pressed=move || (kind.get() == k).to_string() on:click=move |_| { kind.set(k); adding.set(false) }>{text}</button>
        }
    };
    view! {
        <Photos id photos bikes/>
        {head}
        <div class="periods">{tab(LogKind::Service, "Servis")}{tab(LogKind::Mod, "Modifikasi")}</div>
        <Show
            when=move || adding.get()
            fallback=move || view! {
                <button class="btn big" on:click=move |_| adding.set(true)>
                    <Icon name="plus"/>{move || if kind.get() == LogKind::Service { "Catat servis" } else { "Tambah modifikasi" }}
                </button>
            }
        >
            {move || view! { <LogForm id kind=kind.get() km=bike.get_untracked().map_or(0, |b| b.spec.odometer_km) log bikes adding/> }}
        </Show>
        <Show when=move || kind.get() == LogKind::Service>
            {move || bike.get().zip(log.get()).map(|(b, l)| view! { <Health spec=b.spec log=l/> })}
        </Show>
        {move || log.get().map(|l| {
            let k = kind.get();
            let l: Vec<_> = l.into_iter().filter(|e| e.spec.kind == k).collect();
            view! { <History id kind=k list=l log/> }
        })}
    }
}

/// The big picture, the small ones below it, and what can be done with them.
#[component]
fn Photos(id: Uuid, photos: Memo<Vec<Uuid>>, bikes: Bikes) -> impl IntoView {
    let st = store();
    let picked = RwSignal::new(None::<Uuid>);
    let shown = Memo::new(move |_| {
        photos.with(|p| {
            picked
                .get()
                .filter(|x| p.contains(x))
                .or_else(|| p.first().copied())
        })
    });
    let answer = move |r: api::Res<Vec<Bike>>| match r {
        Ok(b) => {
            bikes.set(Some(b));
            spawn_local(st.load_groups());
        }
        Err(e) => st.failed(e),
    };
    let cover = move |_| {
        let Some(p) = shown.get_untracked() else {
            return;
        };
        spawn_local(async move {
            answer(api::post(&format!("/bikes/{id}/photos/{p}/cover"), &()).await)
        });
    };
    let remove = move || {
        let Some(p) = shown.get_untracked() else {
            return;
        };
        spawn_local(async move { answer(api::remove(&format!("/bikes/{id}/photos/{p}")).await) });
    };
    view! {
        {move || match shown.get() {
            None => view! { <PhotoButton id bikes class="photo-add wide" text="Tambah foto motor"/> }.into_any(),
            Some(p) => view! {
                <figure class="photo-main"><img src=photo_url(p) alt="Foto motor"/></figure>
                <div class="photo-strip">
                    {move || photos.get().into_iter().map(|p| view! {
                        <button aria-label="Lihat foto" aria-pressed=move || (shown.get() == Some(p)).to_string() on:click=move |_| picked.set(Some(p))><img src=photo_url(p) alt=""/></button>
                    }).collect_view()}
                    <Show when=move || photos.with(|p| p.len() < MAX_PHOTOS)>
                        <PhotoButton id bikes class="photo-add" text="Tambah"/>
                    </Show>
                </div>
                <div class="row-buttons">
                    <Show when=move || photos.with(|p| p.first().copied()) != shown.get()>
                        <button class="btn small" on:click=cover><Icon name="star"/>"Jadikan sampul"</button>
                    </Show>
                    <ConfirmButton class="btn small" label="Hapus foto ini" text="Hapus foto ini" action=remove/>
                </div>
            }.into_any(),
        }}
    }
}

/// How much is left of every part with a known last change.
#[component]
fn Health(spec: BikeSpec, log: Vec<LogEntry>) -> impl IntoView {
    let now = spec.odometer_km;
    let mut bars = vec![oil_bar(&spec).into_any()];
    for (part, name, every) in SERVICE {
        let last = log
            .iter()
            .filter(|e| e.spec.kind == LogKind::Service && e.spec.part == part)
            .filter_map(|e| e.spec.km)
            .max();
        if let Some(at) = last.filter(|_| every > 0) {
            bars.push(bar(name, now, at, every).into_any());
        }
    }
    view! { <div class="health">{bars}</div> }
}

/// Fills up as the interval is used.
pub fn bar(name: &str, now: i32, at: i32, every: i32) -> impl IntoView + use<> {
    let left = at + every - now;
    let used = ((now - at) as f64 / every as f64).clamp(0.0, 1.0);
    let soon = left > 0 && used > 0.85;
    let text = if left > 0 {
        format!("{name}: {} km lagi", fmt::num(left as f64, 0))
    } else {
        format!("{name}: lewat {} km", fmt::num(-left as f64, 0))
    };
    view! {
        <span class="oil" class:due=left <= 0 class:soon=soon>
            <span class="bar"><i style:width=format!("{}%", used * 100.0)></i></span>{text}
        </span>
    }
}

type Log = RwSignal<Option<Vec<LogEntry>>>;

#[component]
fn History(id: Uuid, kind: LogKind, list: Vec<LogEntry>, log: Log) -> impl IntoView {
    let st = store();
    if list.is_empty() {
        let text = match kind {
            LogKind::Service => {
                "Belum ada catatan. Catat servis terakhir supaya sisa umur tiap part terlihat."
            }
            LogKind::Mod => {
                "Belum ada modifikasi. Simpan part yang terpasang dengan foto hasilnya, harga, dan tautan tokonya."
            }
        };
        return view! { <p class="hint">{text}</p> }.into_any();
    }
    let total: i64 = list.iter().filter_map(|e| e.spec.cost).map(i64::from).sum();
    let row = move |e: LogEntry| {
        let s = e.spec;
        let entry = e.id;
        let got = move |v: serde_json::Value| {
            if let Ok(l) = serde_json::from_value(v) {
                log.set(Some(l));
            }
        };
        let sub: Vec<String> = [
            Some(day(&s.day)),
            s.km.map(|k| format!("{} km", fmt::num(k as f64, 0))),
            s.cost.filter(|c| *c > 0).map(rupiah),
        ]
        .into_iter()
        .flatten()
        .collect();
        let what = label(s.kind, &s.part);
        let title = match s.title {
            Some(t) => format!("{what}: {t}"),
            None => what,
        };
        view! {
            <li class="row">
                {match s.photo {
                    Some(p) => view! { <a class="log-photo" href=photo_url(p) target="_blank"><img src=photo_url(p) alt="Foto hasil" loading="lazy"/></a> }.into_any(),
                    None => view! { <PhotoPicker path=format!("/bikes/{id}/log/{entry}/photo") class="log-photo add" text="Foto" done=got/> }.into_any(),
                }}
                <span class="row-text">
                    <b>{title}</b><small>{sub.join(", ")}</small>
                    {s.note.map(|n| view! { <small>{n}</small> })}
                </span>
                {s.link.map(|l| view! { <a class="round" target="_blank" rel="noopener nofollow" href=l aria-label="Buka tautan toko"><Icon name="external-link"/></a> })}
                <ConfirmButton class="round" label="Hapus catatan" action=move || forget(st, id, e.id, log)/>
            </li>
        }
    };
    view! {
        <div>
            <h3>{match kind { LogKind::Service => "Riwayat servis", LogKind::Mod => "Terpasang" }}
                {(total > 0).then(|| view! { <small>" Total Rp"{fmt::num(total as f64, 0)}</small> })}
            </h3>
            <ul class="list">{list.into_iter().map(row).collect_view()}</ul>
        </div>
    }
    .into_any()
}

fn forget(st: Store, bike: Uuid, entry: Uuid, log: Log) {
    spawn_local(async move {
        match api::remove(&format!("/bikes/{bike}/log/{entry}")).await {
            Ok(l) => drop(log.try_set(Some(l))),
            Err(e) => st.failed(e),
        }
    })
}

#[component]
fn LogForm(
    id: Uuid,
    kind: LogKind,
    km: i32,
    log: Log,
    bikes: Bikes,
    adding: RwSignal<bool>,
) -> impl IntoView {
    let st = store();
    let service = kind == LogKind::Service;
    let parts: Vec<(&str, &str)> = match kind {
        LogKind::Service => SERVICE.iter().map(|p| (p.0, p.1)).collect(),
        LogKind::Mod => MODS.to_vec(),
    };
    let part = RwSignal::new(parts[0].0.to_string());
    let text = || RwSignal::new(String::new());
    let (title, note, link, cost) = (text(), text(), text(), text());
    let odometer = RwSignal::new(if service {
        km.to_string()
    } else {
        String::new()
    });
    let when = RwSignal::new(today());
    let busy = RwSignal::new(false);
    // Uploaded once the entry exists.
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
    let save = move || {
        let some = |s: RwSignal<String>| Some(s.get_untracked()).filter(|s| !s.trim().is_empty());
        let b = LogSpec {
            kind,
            part: part.get_untracked(),
            title: some(title),
            note: some(note),
            link: some(link).map(|l| {
                if l.contains("://") {
                    l
                } else {
                    format!("https://{}", l.trim())
                }
            }),
            cost: parse_int(&cost.get_untracked()),
            km: parse_int(&odometer.get_untracked()),
            day: when.get_untracked(),
            photo: None,
        };
        busy.set(true);
        let known: Vec<Uuid> = log.with_untracked(|l| l.iter().flatten().map(|e| e.id).collect());
        spawn_local(async move {
            let r: api::Res<Vec<LogEntry>> = api::post(&format!("/bikes/{id}/log"), &b).await;
            let r = match (r, picture.get_value()) {
                (Ok(l), Some(f)) => match l.iter().find(|e| !known.contains(&e.id)) {
                    Some(e) => {
                        let path = format!("/bikes/{id}/log/{}/photo", e.id);
                        match small_jpeg(&f).await {
                            Some(jpeg) => api::upload(&path, jpeg).await.or_else(|e| {
                                st.failed(e);
                                Ok(l)
                            }),
                            None => {
                                st.toast("Foto tidak bisa dibaca, catatan tetap disimpan");
                                Ok(l)
                            }
                        }
                    }
                    None => Ok(l),
                },
                (r, _) => r,
            };
            busy.try_set(false);
            match r {
                Ok(l) => {
                    log.try_set(Some(l));
                    adding.try_set(false);
                    // An oil change also moves the bike's own counter.
                    if let Ok(b) = api::get("/bikes").await {
                        bikes.try_set(Some(b));
                    }
                }
                Err(e) => st.failed(e),
            }
        });
    };
    view! {
        <form class="stack card" on:submit=move |e| { e.prevent_default(); if !busy.get_untracked() { save() } }>
            <label class="field">
                <span>{if service { "Yang dikerjakan" } else { "Bagian" }}</span>
                <select on:change=move |e| part.set(event_target_value(&e))>
                    {parts.into_iter().map(|(v, l)| view! { <option value=v>{l}</option> }).collect_view()}
                </select>
            </label>
            <Field label=if service { "Merek atau bengkel (opsional)" } else { "Merek dan tipe" } value=title max=80/>
            <div class="two">
                <Field label="Tanggal" value=when kind="date"/>
                <Field label="Biaya (Rp)" value=cost inputmode="numeric" max=12/>
            </div>
            {if service {
                view! { <Field label="Odometer (km)" value=odometer inputmode="numeric" max=9/> }.into_any()
            } else {
                view! { <Field label="Tautan toko (opsional)" value=link inputmode="url" max=500/> }.into_any()
            }}
            <Field label="Catatan (opsional)" value=note max=300/>
            <label class="photo-add wide" class:chosen=move || picked.get().is_some()>
                <Icon name="image-plus"/>
                <span>{move || picked.get().unwrap_or_else(|| if service { "Foto nota atau part (opsional)".into() } else { "Foto hasil modifikasi (opsional)".into() })}</span>
                <input type="file" accept="image/*" node_ref=input on:change=choose/>
            </label>
            <div class="row-buttons">
                <button class="btn primary" disabled=busy>"Simpan"</button>
                <button type="button" class="btn" on:click=move |_| adding.set(false)>"Batal"</button>
            </div>
        </form>
    }
}
