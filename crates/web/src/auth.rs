use crate::{api, store::store, ui::Field};
use leptos::{ev::SubmitEvent, prelude::*};
use moto_shared::api::*;
use wasm_bindgen_futures::spawn_local;

#[component]
pub fn AuthPage() -> impl IntoView {
    let st = store();
    let new = RwSignal::new(false);
    let busy = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    let [name, username, login, password] = std::array::from_fn(|_| RwSignal::new(String::new()));
    let submit = move |e: SubmitEvent| {
        e.prevent_default();
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            let (login, password) = (login.get_untracked(), password.get_untracked());
            let r: api::Res<Session> = if new.get_untracked() {
                let b = SignUp {
                    name: name.get_untracked(),
                    username: username.get_untracked(),
                    email: login,
                    password,
                };
                api::post("/auth/signup", &b).await
            } else {
                api::post("/auth/signin", &SignIn { login, password }).await
            };
            busy.set(false);
            match r {
                Ok(s) => st.signed_in(s),
                Err(e) => error.set(Some(e.text)),
            }
        });
    };
    view! {
        <main class="auth">
            <div class="auth-intro">
                <img src="/assets/logo.svg" width="96" height="96" alt=""/>
                <p class="wordmark">"Moto"<b>"Track"</b></p>
                <h1>"Satu grup, satu peta, satu obrolan."</h1>
                <p>"Lihat posisi teman riding, ngobrol lewat intercom Bluetooth, dan kumpulkan kilometer yang benar-benar kamu jalani."</p>
            </div>
            <form on:submit=submit>
                <h2>{move || if new.get() { "Buat akun" } else { "Masuk" }}</h2>
                <Show when=move || new.get()>
                    <Field label="Nama" value=name autocomplete="name" max=40/>
                    <Field label="Username" value=username autocomplete="username" max=20 hint="Huruf, angka, garis bawah"/>
                </Show>
                {move || if new.get() {
                    view! { <Field label="Email" value=login kind="email" autocomplete="email"/> }
                } else {
                    view! { <Field label="Email atau username" value=login autocomplete="username"/> }
                }}
                {move || if new.get() {
                    view! { <Field label="Password" value=password kind="password" autocomplete="new-password" hint="Minimal 8 karakter"/> }
                } else {
                    view! { <Field label="Password" value=password kind="password" autocomplete="current-password"/> }
                }}
                {move || error.get().map(|e| view! { <p class="error" role="alert">{e}</p> })}
                <button class="btn primary big" disabled=busy>
                    {move || if new.get() { "Buat akun" } else { "Masuk" }}
                </button>
                <button type="button" class="btn plain" on:click=move |_| { new.update(|n| *n = !*n); error.set(None) }>
                    {move || if new.get() { "Sudah punya akun? Masuk" } else { "Belum punya akun? Daftar" }}
                </button>
            </form>
        </main>
    }
}
