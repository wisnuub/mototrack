use crate::{
    api,
    bike::{BikePage, PhotoButton, bar},
    catalog::{self, Brand, Model},
    fmt,
    store::store,
    ui::*,
};
use leptos::prelude::*;
use moto_shared::api::*;
use uuid::Uuid;
use wasm_bindgen_futures::spawn_local;

/// Steps of the add/edit dialog.
#[derive(Clone)]
pub enum Step {
    /// Look at one bike.
    Show(Uuid),
    Brand,
    Model(Brand),
    Detail(Option<Uuid>, BikeSpec),
}

pub type Steps = RwSignal<Option<Step>>;
pub type Bikes = RwSignal<Option<Vec<Bike>>>;

#[component]
pub fn GarageTab() -> impl IntoView {
    let st = store();
    let bikes: Bikes = RwSignal::new(None);
    let step: Steps = RwSignal::new(None);
    spawn_local(async move {
        match api::get("/bikes").await {
            Ok(b) => bikes.set(Some(b)),
            Err(e) => st.failed(e),
        }
    });
    view! {
        <section class="page">
            <header class="page-head">
                <h1>"Garasi"</h1>
                <button class="btn primary" on:click=move |_| step.set(Some(Step::Brand))><Icon name="plus"/>"Tambah motor"</button>
            </header>
            {move || match bikes.get() {
                None => view! { <p class="hint center">"Memuat garasi"</p> }.into_any(),
                Some(b) if b.is_empty() => view! {
                    <div class="empty">
                        <h2>"Garasimu masih kosong"</h2>
                        <p>"Tambah motormu supaya jarak tempuh dan jadwal ganti oli tercatat otomatis dari tiap ride."</p>
                    </div>
                }.into_any(),
                Some(b) => view! {
                    <ul class="bikes">{b.into_iter().map(|b| view! { <BikeCard b step bikes/> }).collect_view()}</ul>
                }.into_any(),
            }}
            {move || step.get().map(|s| view! { <Wizard s step bikes/> })}
        </section>
    }
}

/// Nothing for bikes without an oil interval.
pub fn oil_bar(s: &BikeSpec) -> Option<impl IntoView + use<>> {
    let (at, every) = s.oil_km.zip(s.oil_every_km)?;
    Some(bar("Ganti oli", s.odometer_km, at, every))
}

#[component]
fn BikeCard(b: Bike, step: Steps, bikes: Bikes) -> impl IntoView {
    let s = b.spec;
    let id = b.id;
    let oil = oil_bar(&s);
    let open = move |_| step.set(Some(Step::Show(id)));
    let brand = s.brand.clone();
    let title = s.nickname.clone().unwrap_or_else(|| s.model.clone());
    let photo = match b.photos.first() {
        Some(p) => view! {
            <button class="bike-photo" aria-label=format!("Buka {title}") on:click=open><img src=photo_url(*p) alt=""/></button>
        }
        .into_any(),
        None => view! { <PhotoButton id bikes class="photo-add" text="Tambah foto"/> }.into_any(),
    };
    view! {
        <li class="bike">
            {photo}
            <button class="bike-main" on:click=open>
                <span class="bike-head">
                    <BrandTile id=s.brand/>
                    <span class="bike-name">
                        <small>{move || catalog::brand_name(&brand)}{s.year.map(|y| format!(", {y}"))}</small>
                        <b>{title}</b>
                        {s.nickname.map(|_| view! { <small>{s.model}</small> })}
                    </span>
                    {s.plate.map(|p| view! { <Plate text=p/> })}
                </span>
                <span class="bike-stats">
                    <span><b>{fmt::num(s.odometer_km as f64, 0)}</b>" km odometer"</span>
                    <span><b>{fmt::num(b.ridden_km, 0)}</b>" km tercatat"</span>
                    {s.main.then(|| view! { <span class="main"><Icon name="star"/>"Utama"</span> })}
                </span>
                {oil}
            </button>
        </li>
    }
}

#[component]
fn Wizard(s: Step, step: Steps, bikes: Bikes) -> impl IntoView {
    let close = move || step.set(None);
    let back = Callback::new(move |()| step.set(Some(Step::Brand)));
    match s {
        Step::Show(id) => {
            let title = bikes
                .with_untracked(|b| b.as_ref()?.iter().find(|b| b.id == id).map(|b| b.spec.clone()))
                .map(|s| s.nickname.unwrap_or(s.model))
                .unwrap_or_default();
            view! { <Modal title on_close=close><BikePage id step bikes/></Modal> }.into_any()
        }
        Step::Brand => view! { <Modal title="Motormu apa?" on_close=close><BrandStep step/></Modal> }.into_any(),
        Step::Model(b) => {
            view! { <Modal title=b.name.clone() on_close=close on_back=back><ModelStep b step/></Modal> }.into_any()
        }
        Step::Detail(None, spec) => {
            view! { <Modal title="Detail motor" on_close=close on_back=back><Detail id=None spec step bikes/></Modal> }.into_any()
        }
        Step::Detail(id, spec) => {
            let back = Callback::new(move |()| step.set(id.map(Step::Show)));
            view! { <Modal title="Ubah motor" on_close=close on_back=back><Detail id spec step bikes/></Modal> }.into_any()
        }
    }
}

fn pick(step: Steps, brand: &str, model: &str, cc: Option<i32>) {
    let spec = BikeSpec {
        brand: brand.into(),
        model: model.into(),
        cc,
        ..Default::default()
    };
    step.set(Some(Step::Detail(None, spec)));
}

#[component]
fn ModelRow(brand: Brand, m: Model, show_brand: bool, step: Steps) -> impl IntoView {
    let detail = m.detail();
    let name = if show_brand {
        format!("{} {}", brand.name, m.0)
    } else {
        m.0.clone()
    };
    let v = StoredValue::new((brand.id.clone(), m));
    view! {
        <li><button class="row" on:click=move |_| v.with_value(|(b, m)| pick(step, b, &m.0, m.1))>
            {show_brand.then(|| view! { <BrandTile id=brand.id/> })}
            <span class="row-text"><b>{name}</b><small>{detail}</small></span>
            <Icon name="chevron-right"/>
        </button></li>
    }
}

#[component]
fn SearchBox(q: RwSignal<String>, #[prop(into)] placeholder: String) -> impl IntoView {
    view! {
        <label class="search">
            <Icon name="search"/>
            <input type="search" placeholder=placeholder.clone() aria-label=placeholder autocomplete="off"
                prop:value=q on:input=move |e| q.set(event_target_value(&e))/>
        </label>
    }
}

#[component]
fn BrandStep(step: Steps) -> impl IntoView {
    let q = RwSignal::new(String::new());
    let cat = catalog::catalog();
    let brand = move |b: Brand| {
        let (id, name, v) = (b.id.clone(), b.name.clone(), StoredValue::new(b));
        view! { <li><button on:click=move |_| step.set(Some(Step::Model(v.get_value())))><BrandTile id/><small>{name}</small></button></li> }
    };
    view! {
        <SearchBox q placeholder="Cari merek atau tipe, misalnya nmax"/>
        {move || cat.get().map(|c| {
            let query = q.get();
            let key = catalog::fold(&query);
            let brands: Vec<Brand> = c.iter().filter(|b| catalog::fold(&b.name).contains(&key)).cloned().collect();
            let hits = catalog::search(&c, &query, 40);
            let nothing = brands.is_empty() && hits.is_empty();
            view! {
                <ul class="brands">{brands.into_iter().map(brand).collect_view()}</ul>
                <ul class="list">{hits.into_iter().map(|(brand, m)| view! { <ModelRow brand m show_brand=true step/> }).collect_view()}</ul>
                {nothing.then(|| view! { <p class="hint center">"Tidak ada di daftar. Isi sendiri di bawah."</p> })}
                <button class="btn big" on:click=move |_| step.set(Some(Step::Detail(None, BikeSpec::default())))>"Isi merek dan tipe sendiri"</button>
            }
        })}
    }
}

#[component]
fn ModelStep(b: Brand, step: Steps) -> impl IntoView {
    let q = RwSignal::new(String::new());
    let placeholder = format!("Cari tipe {}", b.name);
    let b = StoredValue::new(b);
    let list = move || {
        let query = q.get();
        let key = catalog::fold(&query);
        let brand = b.get_value();
        let bare = Brand {
            models: vec![],
            ..brand.clone()
        };
        let rows = |list: &[Model]| {
            list.iter()
                .filter(|m| catalog::fold(&m.0).contains(&key))
                .map(|m| view! { <ModelRow brand=bare.clone() m=m.clone() show_brand=false step/> })
                .collect_view()
        };
        let (local, rest) = brand.models.split_at(brand.local);
        // Anything typed that is not in the list can be used as is.
        let known = brand.models.iter().any(|m| catalog::fold(&m.0) == key);
        let own = (!key.is_empty() && !known).then(|| {
            let typed = query.trim().to_string();
            let (label, id) = (format!("Pakai \"{typed}\""), bare.id.clone());
            view! { <button class="btn big" on:click=move |_| pick(step, &id, &typed, None)>{label}</button> }
        });
        view! {
            <ul class="list">{rows(local)}</ul>
            {(!rest.is_empty() && !local.is_empty()).then(|| view! { <h3>"Tipe lain"</h3> })}
            <ul class="list">{rows(rest)}</ul>
            {own}
        }
    };
    view! { <SearchBox q placeholder/> {list} }
}

#[component]
fn Detail(id: Option<Uuid>, spec: BikeSpec, step: Steps, bikes: Bikes) -> impl IntoView {
    let st = store();
    let number = |v: Option<i32>| RwSignal::new(v.map(|v| v.to_string()).unwrap_or_default());
    // The picker already settled the brand unless it is typed by hand.
    let custom = spec.brand.is_empty();
    let brand = RwSignal::new(spec.brand.clone());
    let model = RwSignal::new(spec.model);
    let (year, cc) = (number(spec.year), number(spec.cc));
    let nickname = RwSignal::new(spec.nickname.unwrap_or_default());
    let plate = RwSignal::new(spec.plate.unwrap_or_default());
    let odometer = number(id.map(|_| spec.odometer_km));
    let oil = number(spec.oil_km);
    let every = number(spec.oil_every_km);
    let main = RwSignal::new(spec.main);
    let busy = RwSignal::new(false);
    let save = move || {
        let some = |s: RwSignal<String>| Some(s.get_untracked()).filter(|s| !s.trim().is_empty());
        let int = |s: RwSignal<String>| parse_int(&s.get_untracked());
        let odometer_km = int(odometer).unwrap_or(0);
        let oil_every_km = int(every);
        let b = BikeSpec {
            brand: brand.get_untracked(),
            model: model.get_untracked(),
            year: int(year),
            cc: int(cc),
            nickname: some(nickname),
            plate: some(plate),
            odometer_km,
            // Without a last change on record, count from today.
            oil_km: oil_every_km.map(|_| int(oil).unwrap_or(odometer_km)),
            oil_every_km,
            main: main.get_untracked(),
        };
        busy.set(true);
        spawn_local(async move {
            let r: api::Res<Vec<Bike>> = match id {
                Some(id) => api::put(&format!("/bikes/{id}"), &b).await,
                None => api::post("/bikes", &b).await,
            };
            busy.set(false);
            match r {
                Ok(b) => {
                    bikes.set(Some(b));
                    step.set(id.map(Step::Show));
                    st.load_groups().await;
                }
                Err(e) => st.failed(e),
            }
        });
    };
    let picked = spec.brand.clone();
    view! {
        <form class="stack" on:submit=move |e| { e.prevent_default(); if !busy.get_untracked() { save() } }>
            {if custom {
                view! { <Field label="Merek" value=brand max=40/> }.into_any()
            } else {
                view! { <div class="picked"><BrandTile id=spec.brand/><b>{move || catalog::brand_name(&picked)}</b></div> }.into_any()
            }}
            <Field label="Tipe" value=model max=60/>
            <div class="two">
                <Field label="Tahun" value=year inputmode="numeric" max=4/>
                <Field label="Kapasitas (cc)" value=cc inputmode="numeric" max=4/>
            </div>
            <Field label="Plat nomor" value=plate max=14 hint="Hanya terlihat oleh anggota grupmu"/>
            <Field label="Julukan (opsional)" value=nickname max=30/>
            <Field label="Odometer (km)" value=odometer inputmode="numeric" max=9 hint="Bertambah otomatis dari tiap ride"/>
            <div class="two">
                <Field label="Ganti oli tiap (km)" value=every inputmode="numeric" max=6/>
                <Field label="Terakhir di (km)" value=oil inputmode="numeric" max=9/>
            </div>
            <Show when=move || id.is_some() && parse_int(&every.get()).is_some()>
                <button type="button" class="btn" on:click=move |_| oil.set(odometer.get_untracked())><Icon name="fuel"/>"Baru saja ganti oli"</button>
            </Show>
            <button type="button" class="toggle" role="switch" aria-checked=move || main.get().to_string() on:click=move |_| main.update(|m| *m = !*m)>
                <span><b>"Motor utama"</b><small>"Dipakai untuk ride baru dan tampil di peta"</small></span><i></i>
            </button>
            <button class="btn primary big" disabled=busy>"Simpan"</button>
        </form>
        {id.map(|id| view! { <DeleteBike id step bikes/> })}
    }
}

#[component]
fn DeleteBike(id: Uuid, step: Steps, bikes: Bikes) -> impl IntoView {
    let st = store();
    let asking = RwSignal::new(false);
    let delete = move |_| {
        spawn_local(async move {
            match api::delete(&format!("/bikes/{id}"), &()).await {
                Ok(()) => {
                    if let Ok(b) = api::get("/bikes").await {
                        bikes.set(Some(b));
                    }
                    step.set(None);
                }
                Err(e) => st.failed(e),
            }
        })
    };
    view! {
        <Show
            when=move || asking.get()
            fallback=move || view! { <button class="btn danger" on:click=move |_| asking.set(true)><Icon name="trash-2"/>"Hapus motor"</button> }
        >
            <div class="row-buttons">
                <button class="btn danger" on:click=delete>"Ya, hapus"</button>
                <button class="btn" on:click=move |_| asking.set(false)>"Batal"</button>
            </div>
        </Show>
    }
}
