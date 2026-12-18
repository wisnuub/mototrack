//! Shared building blocks.

use crate::{api, catalog, fmt, store::store};
use leptos::{ev, html, prelude::*};
use std::time::Duration;
use uuid::Uuid;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::spawn_local;

#[component]
pub fn Icon(name: &'static str) -> impl IntoView {
    view! { <svg class="icon" aria-hidden="true"><use href=format!("/assets/icons.svg#{name}")></use></svg> }
}

/// Brand mark, or the brand's initials when there is no logo. `paper` puts it
/// on white, for places that are neither light nor dark.
#[component]
pub fn BrandTile(#[prop(into)] id: String, #[prop(optional)] paper: bool) -> impl IntoView {
    let st = store();
    view! {
        <span class="brand-tile" class:paper=paper>
            {move || match catalog::logo_url(&id, !paper && st.dark()) {
                Some(url) => view! { <img src=url alt="" loading="lazy"/> }.into_any(),
                None => {
                    let name = catalog::brand_name(&id);
                    let short = if name.contains(' ') { fmt::initials(&name) } else { name.chars().take(2).collect::<String>().to_uppercase() };
                    view! { <b>{short}</b> }.into_any()
                }
            }}
        </span>
    }
}

/// Deletes on the second tap; the first one only asks.
#[component]
pub fn ConfirmButton(
    class: &'static str,
    label: &'static str,
    /// Shown next to the icon.
    #[prop(optional)]
    text: &'static str,
    action: impl Fn() + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let asking = RwSignal::new(false);
    let tap = move |_| {
        if asking.get_untracked() {
            asking.set(false);
            return action();
        }
        asking.set(true);
        set_timeout(
            move || {
                asking.try_set(false);
            },
            Duration::from_secs(3),
        );
    };
    view! {
        <button type="button" class=format!("confirm {class}") class:asking=asking aria-label=label on:click=tap>
            {move || if asking.get() {
                "Hapus?".into_any()
            } else {
                view! { <Icon name="trash-2"/>{text} }.into_any()
            }}
        </button>
    }
}

pub fn photo_url(id: Uuid) -> String {
    format!("/api/photos/{id}")
}

pub fn avatar_url(id: Uuid) -> String {
    format!("/api/avatars/{id}")
}

/// Who someone is at a glance: their photo, else their bike, else initials.
#[component]
pub fn Face(
    avatar: Option<Uuid>,
    #[prop(default = None)] bike_photo: Option<Uuid>,
    #[prop(default = None)] brand: Option<String>,
    #[prop(into)] name: String,
) -> impl IntoView {
    match (avatar, bike_photo, brand) {
        (Some(a), _, _) => {
            view! { <img class="photo" src=avatar_url(a) alt="" loading="lazy"/> }.into_any()
        }
        (None, Some(p), _) => {
            view! { <img class="photo" src=photo_url(p) alt="" loading="lazy"/> }.into_any()
        }
        (None, None, Some(b)) => view! { <BrandTile id=b/> }.into_any(),
        _ => view! { <b>{fmt::initials(&name)}</b> }.into_any(),
    }
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = MotoPhoto, catch)]
    async fn shrink(file: &web_sys::File) -> Result<JsValue, JsValue>;
}

/// Scales a picked picture down and strips what the camera wrote into it.
pub async fn small_jpeg(f: &web_sys::File) -> Option<js_sys::Uint8Array> {
    shrink(f).await.ok().map(JsCast::unchecked_into)
}

/// Opens the camera or gallery and uploads each picture to `path`, handing
/// every answer to `done`.
#[component]
pub fn PhotoPicker(
    #[prop(into)] path: Signal<String>,
    class: &'static str,
    #[prop(into)] text: String,
    #[prop(optional)] multiple: bool,
    done: impl Fn(serde_json::Value) + Copy + 'static,
) -> impl IntoView {
    let st = store();
    let input = NodeRef::<html::Input>::new();
    let busy = RwSignal::new(None::<(usize, usize)>);
    let picked = move |_| {
        let Some(i) = input.get_untracked() else {
            return;
        };
        let files: Vec<web_sys::File> = i
            .files()
            .map(|l| (0..l.length()).filter_map(|i| l.get(i)).collect())
            .unwrap_or_default();
        // So the same picture can be picked again.
        i.set_value("");
        if files.is_empty() {
            return;
        }
        let path = path.get_untracked();
        spawn_local(async move {
            let total = files.len();
            for (n, f) in files.iter().enumerate() {
                busy.try_set(Some((n + 1, total)));
                let Some(jpeg) = small_jpeg(f).await else {
                    st.toast(format!("{} bukan foto yang bisa dibaca", f.name()));
                    continue;
                };
                match api::upload::<serde_json::Value>(&path, jpeg).await {
                    Ok(v) => done(v),
                    Err(e) => {
                        st.failed(e);
                        break;
                    }
                }
            }
            busy.try_set(None);
        });
    };
    view! {
        <label class=class class:busy=move || busy.get().is_some()>
            <Icon name="image-plus"/>
            <span>{move || match busy.get() {
                Some((_, 1)) => "Mengunggah foto".to_string(),
                Some((n, of)) => format!("Mengunggah {n} dari {of}"),
                None => text.clone(),
            }}</span>
            <input type="file" accept="image/*" multiple=multiple disabled=move || busy.get().is_some() node_ref=input on:change=picked/>
        </label>
    }
}

/// Indonesian number plate.
#[component]
pub fn Plate(#[prop(into)] text: String) -> impl IntoView {
    view! { <span class="plate">{text}</span> }
}

/// Panel sliding over the app. Closes on backdrop click and Escape.
#[component]
pub fn Modal(
    #[prop(into)] title: String,
    on_close: impl Fn() + Copy + Send + Sync + 'static,
    #[prop(optional)] on_back: Option<Callback<()>>,
    children: Children,
) -> impl IntoView {
    let label = title.clone();
    let panel = NodeRef::<html::Div>::new();
    let esc = window_event_listener(ev::keydown, move |e| {
        if e.key() == "Escape" {
            on_close();
        }
    });
    on_cleanup(move || esc.remove());
    Effect::new(move |_| {
        if let Some(p) = panel.get() {
            let _ = p.focus();
        }
    });
    view! {
        <div class="backdrop" on:click=move |_| on_close()></div>
        <div class="modal" role="dialog" aria-modal="true" aria-label=label tabindex="-1" node_ref=panel>
            <header>
                {on_back.map(|b| view! {
                    <button class="round" aria-label="Kembali" on:click=move |_| b.run(())><Icon name="chevron-left"/></button>
                })}
                <h2>{title}</h2>
                <button class="round" aria-label="Tutup" on:click=move |_| on_close()><Icon name="x"/></button>
            </header>
            <div class="modal-body">{children()}</div>
        </div>
    }
}

#[component]
pub fn Field(
    label: &'static str,
    value: RwSignal<String>,
    #[prop(default = "text")] kind: &'static str,
    #[prop(optional)] hint: &'static str,
    #[prop(optional)] autocomplete: &'static str,
    #[prop(optional)] inputmode: &'static str,
    #[prop(default = 200)] max: i32,
) -> impl IntoView {
    view! {
        <label class="field">
            <span>{label}</span>
            <input
                type=kind
                prop:value=value
                maxlength=max
                autocomplete=autocomplete
                inputmode=inputmode
                on:input=move |e| value.set(event_target_value(&e))
            />
            {(!hint.is_empty()).then(|| view! { <small>{hint}</small> })}
        </label>
    }
}

#[component]
pub fn Toggle(
    #[prop(into)] label: String,
    #[prop(optional, into)] hint: String,
    #[prop(into)] on: Signal<bool>,
    set: impl Fn(bool) + 'static,
) -> impl IntoView {
    view! {
        <button class="toggle" role="switch" aria-checked=move || on.get().to_string() on:click=move |_| set(!on.get_untracked())>
            <span><b>{label}</b>{(!hint.is_empty()).then(|| view! { <small>{hint}</small> })}</span>
            <i></i>
        </button>
    }
}

/// Must be held down: gloves and rain press buttons by accident.
#[component]
pub fn HoldButton(
    class: &'static str,
    #[prop(default = 1200)] ms: u64,
    #[prop(into)] label: String,
    action: impl Fn() + Copy + Send + Sync + 'static,
    children: Children,
) -> impl IntoView {
    let st = store();
    let timer = StoredValue::new(None::<TimeoutHandle>);
    let holding = RwSignal::new(false);
    let start = move || {
        if holding.get_untracked() {
            return;
        }
        holding.set(true);
        let t = set_timeout_with_handle(
            move || {
                holding.set(false);
                timer.set_value(None);
                action();
            },
            Duration::from_millis(ms),
        );
        timer.set_value(t.ok());
    };
    let cancel = move || {
        if let Some(t) = timer.try_update_value(|t| t.take()).flatten() {
            t.clear();
            holding.set(false);
            st.toast("Tahan tombolnya sampai penuh");
        }
    };
    on_cleanup(move || {
        if let Some(t) = timer.try_update_value(|t| t.take()).flatten() {
            t.clear();
        }
    });
    let is_key = |e: &ev::KeyboardEvent| e.key() == "Enter" || e.key() == " ";
    view! {
        <button
            class=format!("hold {class}")
            class:holding=holding
            style=format!("--hold:{ms}ms")
            aria-label=label
            on:pointerdown=move |_| start()
            on:pointerup=move |_| cancel()
            on:pointerleave=move |_| cancel()
            on:pointercancel=move |_| cancel()
            on:contextmenu=move |e| e.prevent_default()
            on:keydown=move |e| if is_key(&e) { e.prevent_default(); start() }
            on:keyup=move |e| if is_key(&e) { cancel() }
        >
            {children()}
        </button>
    }
}

pub fn parse_int(s: &str) -> Option<i32> {
    let d: String = s.chars().filter(char::is_ascii_digit).collect();
    d.parse().ok()
}
