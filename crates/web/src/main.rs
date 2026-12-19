mod api;
mod auth;
mod bike;
mod catalog;
mod chat;
mod community;
mod fmt;
mod garage;
mod groups;
mod hof;
mod home;
mod i18n;
mod intercom;
mod map;
mod native;
mod nav;
mod places;
mod planner;
mod profile;
mod ride_day;
mod store;
mod ui;
mod weather;

use leptos::prelude::*;
use store::{Sheet, Store, Tab};
use ui::Icon;

fn main() {
    console_error_panic_hook::set_once();
    mount_to_body(App);
}

#[component]
fn App() -> impl IntoView {
    let st = Store::new();
    provide_context(st);
    st.boot();
    // Only whether someone is signed in: profile edits must not rebuild the app.
    let inside = Memo::new(move |_| st.me.with(Option::is_some));
    view! {
        {move || {
            if inside.get() {
                view! { <Shell/> }.into_any()
            } else if st.booted.get() {
                view! { <auth::AuthPage/> }.into_any()
            } else {
                view! {
                    <main class="boot">
                        <img src="/assets/logo.svg" width="96" height="96" alt=""/>
                        <p class="wordmark">"Moto"<b>"Track"</b></p>
                        <Show when=move || !st.online.get()><p>"Menunggu sinyal"</p></Show>
                    </main>
                }.into_any()
            }
        }}
        <div class="toasts" role="status" aria-live="polite">
            <For each=move || st.toasts.get() key=|t| t.0 let:t><p>{t.1}</p></For>
        </div>
    }
}

const TABS: [(Tab, &str, &str); 5] = [
    (Tab::Map, "map", "Peta"),
    (Tab::Chat, "message-circle", "Obrolan"),
    (Tab::Community, "users", "Komunitas"),
    (Tab::Garage, "motorbike", "Garasi"),
    (Tab::Me, "user", "Saya"),
];

#[component]
fn Shell() -> impl IntoView {
    let st = store::store();
    let following = RwSignal::new(String::new());
    // The map needs its container in the document first.
    let holder = NodeRef::<leptos::html::Div>::new();
    Effect::new(move |done: Option<bool>| {
        let ready = holder.get().is_some();
        if ready && done != Some(true) {
            request_animation_frame(move || home::init_map(st, following));
        }
        ready
    });
    if groups::invited_code().is_some() {
        st.sheet.set(Some(Sheet::JoinGroup));
    }
    let unread = move || st.groups.with(|g| g.iter().map(|g| g.unread).sum::<i64>());
    view! {
        <div
            class="shell"
            class:on-map=move || st.tab.get() == Tab::Map
            class:full=move || st.tab.get() == Tab::Map && st.peek.get() && st.track.with(Option::is_none)
            class:guided=move || st.phone.with(|p| p.nav.is_some())
        >
            <div id="map" node_ref=holder></div>
            <Show when=move || !st.online.get()><p class="offline" role="status">"Tidak ada koneksi, mencoba lagi"</p></Show>
            {move || match st.tab.get() {
                Tab::Map => view! { <home::MapTab following/> }.into_any(),
                Tab::Chat => view! { <chat::ChatTab/> }.into_any(),
                Tab::Garage => view! { <garage::GarageTab/> }.into_any(),
                Tab::Community => view! { <community::CommunityTab/> }.into_any(),
                Tab::Me => view! { <profile::MeTab/> }.into_any(),
            }}
            <nav>
                {TABS.map(|(t, icon, label)| view! {
                    <button aria-current=move || (st.tab.get() == t).then_some("page") on:click=move |_| st.tab.set(t)>
                        <Icon name=icon/>
                        <span>{label}</span>
                        <Show when=move || t == Tab::Chat && (unread() > 0)><em>{unread}</em></Show>
                    </button>
                })}
            </nav>
        </div>
        <groups::Sheets/>
    }
}
