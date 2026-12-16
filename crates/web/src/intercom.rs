use crate::{fmt, native, store::store, ui::*};
use leptos::prelude::*;
use moto_shared::ws::VoicePeer;
use uuid::Uuid;

#[component]
pub fn Intercom() -> impl IntoView {
    let st = store();
    let voice = Memo::new(move |_| st.phone.with(|p| p.voice.clone()));
    let inside = Memo::new(move |_| voice.with(Option::is_some));
    // The room I am in, or the one of the group on screen.
    let group = Memo::new(move |_| {
        voice
            .with(|v| v.as_ref().map(|v| v.group))
            .or_else(|| st.current.get())
    });
    let peers = Memo::new(move |_| {
        group
            .get()
            .and_then(|g| st.rooms.with(|r| r.get(&g).cloned()))
            .unwrap_or_default()
    });
    let title = move || {
        let id = group.get()?;
        st.groups
            .with(|g| g.iter().find(|g| g.id == id).map(|g| g.name.clone()))
    };
    let muted = Memo::new(move |_| voice.with(|v| v.as_ref().is_some_and(|v| v.muted)));
    let waiting = Memo::new(move |_| voice.with(|v| v.as_ref().is_some_and(|v| !v.connected)));
    let speaks = move |id: Uuid| {
        voice.with(|v| {
            v.as_ref().is_some_and(|v| {
                if id == st.my_id() {
                    v.mic
                } else {
                    v.talking.contains(&id)
                }
            })
        })
    };
    let join = move |_| {
        if let (Some(g), Some(me)) = (group.get_untracked(), st.me.get_untracked()) {
            native::voice_join(st, g, &me.name);
        }
    };
    let talker = move |p: VoicePeer| {
        let id = p.user;
        view! {
            <li class:talking=move || speaks(id)>
                <span class="avatar"><b>{fmt::initials(&p.name)}</b></span>
                <small>{fmt::first_name(&p.name).to_string()}</small>
                {p.muted.then(|| view! { <i title="Mikrofon mati"><Icon name="mic-off"/></i> })}
            </li>
        }
    };
    view! {
        <p class="intercom-group">{title}</p>
        <ul class="talkers"><For each=move || peers.get() key=|p| (p.user, p.muted) children=talker/></ul>
        <Show when=move || peers.with(Vec::is_empty) && !inside.get()>
            <p class="hint center">"Belum ada yang di intercom. Kamu bisa mulai duluan, yang lain tinggal gabung."</p>
        </Show>
        <Show when=move || waiting.get()><p class="notice">"Menyambung ke intercom"</p></Show>
        <Show
            when=move || inside.get()
            fallback=move || view! { <button class="btn primary big" on:click=join><Icon name="headphones"/>"Gabung intercom"</button> }
        >
            <div class="talk-buttons">
                <button class="mute" class:off=muted on:click=move |_| native::voice_mute(st, !muted.get_untracked())>
                    {move || if muted.get() { view! { <Icon name="mic-off"/> } } else { view! { <Icon name="mic"/> } }}
                    <b>{move || if muted.get() { "Mikrofon mati" } else { "Mikrofon aktif" }}</b>
                </button>
                <button class="hang" aria-label="Keluar dari intercom" on:click=move |_| native::voice_leave(st)><Icon name="phone-off"/></button>
            </div>
        </Show>
        <Outputs/>
    }
}

/// Where the sound goes. Only the Android app can list and switch devices.
#[component]
fn Outputs() -> impl IntoView {
    let st = store();
    let list = Memo::new(move |_| st.phone.with(|p| p.outputs.clone()));
    let chosen = Memo::new(move |_| st.phone.with(|p| p.output));
    let bluetooth = move || list.with(|l| l.iter().any(|o| o.kind == "bluetooth"));
    let row = move |o: native::AudioOut| {
        let icon = match o.kind.as_str() {
            "bluetooth" => "bluetooth",
            "wired" => "headphones",
            "earpiece" => "smartphone",
            _ => "volume-2",
        };
        let id = o.id;
        view! {
            <li><button class="row" class:selected=move || chosen.get() == Some(id) on:click=move |_| native::set_output(id)>
                <Icon name=icon/>
                <span class="row-text"><b>{o.name}</b></span>
                <Show when=move || chosen.get() == Some(id)><Icon name="check"/></Show>
            </button></li>
        }
    };
    view! {
        <Show when=move || list.with(|l| !l.is_empty())>
            <h3>"Suara lewat"</h3>
            <ul class="list"><For each=move || list.get() key=|o| (o.id, o.name.clone()) children=row/></ul>
        </Show>
        <Show when=move || !bluetooth()>
            <p class="hint">"Pakai intercom helm (Sena, Cardo, Ejeas, dan lainnya)? Pasangkan dulu di pengaturan Bluetooth HP, suara otomatis pindah ke sana."</p>
        </Show>
    }
}
