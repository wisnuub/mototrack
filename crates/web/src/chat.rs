use crate::{
    api, fmt, map,
    store::{Sheet, Tab, store},
    ui::*,
};
use leptos::{html, prelude::*};
use moto_shared::{api::NewMessage, ws::*};
use wasm_bindgen_futures::spawn_local;

const QUICK: [&str; 6] = [
    "Isi bensin dulu",
    "Istirahat sebentar",
    "Tunggu saya",
    "Jalan duluan",
    "Hati-hati, jalan rusak",
    "Sudah sampai",
];

#[component]
pub fn ChatTab() -> impl IntoView {
    let st = store();
    let text = RwSignal::new(String::new());
    let list = NodeRef::<html::Div>::new();
    let group = Memo::new(move |_| st.current.get());
    Effect::new(move |_| {
        if let Some(g) = group.get() {
            spawn_local(async move {
                st.load_chat(g).await;
                st.mark_read(g);
            });
        }
    });
    let messages = Memo::new(move |_| {
        group
            .get()
            .and_then(|g| st.chat.with(|c| c.get(&g).cloned()))
    });
    Effect::new(move |_| {
        messages.track();
        if let Some(l) = list.get() {
            request_animation_frame(move || l.set_scroll_top(l.scroll_height()));
        }
    });
    let send = move |kind: MessageKind, body: String, at: Option<(f64, f64)>| {
        let Some(g) = group.get_untracked() else {
            return;
        };
        spawn_local(async move {
            let b = NewMessage {
                kind,
                body: body.clone(),
                lat: at.map(|a| a.0),
                lng: at.map(|a| a.1),
            };
            if let Err(e) = api::post::<ChatMessage>(&format!("/groups/{g}/messages"), &b).await {
                st.failed(e);
                // Give the text back unless something new was typed.
                if kind == MessageKind::Text && text.with_untracked(String::is_empty) {
                    text.set(body);
                }
            }
        });
    };
    let submit = move || {
        let t = text.get_untracked();
        if !t.trim().is_empty() {
            text.set(String::new());
            send(MessageKind::Text, t, None);
        }
    };
    let send_place = move |_| {
        let me = st.me.get_untracked().map(|m| m.id);
        let at = untrack(|| st.group())
            .and_then(|g| g.members.into_iter().find(|m| Some(m.id) == me))
            .and_then(|m| m.last)
            .map(|l| (l.pos.lat, l.pos.lng));
        match at {
            Some(p) => send(MessageKind::Location, "Posisi saya".into(), Some(p)),
            None => st.toast("Posisimu belum terlihat. Bagikan lokasi dulu di Peta."),
        }
    };
    let thread = move |m: Vec<ChatMessage>| {
        let mut day = String::new();
        let mut prev = None;
        m.into_iter()
            .map(|m| {
                let d = fmt::day(m.at);
                let divider = (d != day).then(|| {
                    day = d.clone();
                    view! { <div class="day">{d}</div> }
                });
                let grouped = divider.is_none() && prev == Some(m.user);
                prev = (m.kind != MessageKind::System).then_some(m.user);
                view! { {divider}<Bubble m grouped/> }
            })
            .collect_view()
    };
    view! {
        <section class="page chat">
            <header class="page-head">
                <button class="group-pill" on:click=move |_| st.sheet.set(Some(Sheet::Groups))>
                    <span>{move || st.group().map(|g| g.name).unwrap_or_else(|| "Pilih grup".into())}</span><Icon name="chevron-down"/>
                </button>
                <button class="btn" class:live=move || st.phone.with(|p| p.voice.is_some()) on:click=move |_| st.sheet.set(Some(Sheet::Intercom))>
                    <Icon name="headphones"/>"Intercom"
                </button>
            </header>
            <div class="messages" node_ref=list role="log">
                {move || match messages.get() {
                    _ if group.get().is_none() => view! { <p class="hint center">"Gabung grup dulu untuk mulai ngobrol."</p> }.into_any(),
                    None => view! { <p class="hint center">"Memuat obrolan"</p> }.into_any(),
                    Some(m) if m.is_empty() => view! { <p class="hint center">"Belum ada pesan. Sapa grupmu duluan."</p> }.into_any(),
                    Some(m) => thread(m).into_any(),
                }}
            </div>
            <Show when=move || group.get().is_some()>
                <div class="quick-replies">
                    <button on:click=send_place><Icon name="map-pin"/>"Posisi saya"</button>
                    {QUICK.map(|q| view! { <button on:click=move |_| send(MessageKind::Quick, q.into(), None)>{q}</button> })}
                </div>
                <form class="composer" on:submit=move |e| { e.prevent_default(); submit() }>
                    <input placeholder="Tulis pesan" aria-label="Tulis pesan" maxlength="2000" enterkeyhint="send" autocomplete="off"
                        prop:value=text on:input=move |e| text.set(event_target_value(&e))/>
                    <button class="round send" aria-label="Kirim" disabled=move || text.with(|t| t.trim().is_empty())><Icon name="send"/></button>
                </form>
            </Show>
        </section>
    }
}

#[component]
fn Bubble(m: ChatMessage, grouped: bool) -> impl IntoView {
    let st = store();
    let mine = untrack(|| st.my_id()) == m.user;
    if m.kind == MessageKind::System {
        return view! { <div class="system">{m.name}" "{m.body}</div> }.into_any();
    }
    let place = m.lat.zip(m.lng);
    view! {
        <div class=format!("bubble {}", m.kind.as_str()) class:mine=mine class:grouped=grouped>
            {(!mine && !grouped).then(|| view! { <b class="who">{m.name}</b> })}
            <p>{m.body}</p>
            {place.map(|(lat, lng)| view! {
                <button class="btn small" on:click=move |_| { st.tab.set(Tab::Map); map::fly_to(lat, lng) }><Icon name="map-pin"/>"Lihat di peta"</button>
            })}
            <time>{fmt::time(m.at)}</time>
        </div>
    }
    .into_any()
}
