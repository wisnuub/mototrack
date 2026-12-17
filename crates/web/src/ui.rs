//! Shared building blocks.

use crate::{catalog, fmt, store::store};
use leptos::{ev, html, prelude::*};
use std::time::Duration;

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

pub fn photo_url(id: uuid::Uuid) -> String {
    format!("/api/photos/{id}")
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
