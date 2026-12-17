use gloo_net::http::{Method, RequestBuilder};
use gloo_storage::{LocalStorage, Storage};
use moto_shared::api::ApiError;
use serde::{Serialize, de::DeserializeOwned};

const TOKEN: &str = "moto.token";
const JSON: &str = "application/json";

pub fn token() -> Option<String> {
    LocalStorage::get(TOKEN).ok()
}
pub fn set_token(t: Option<&str>) {
    match t {
        Some(t) => LocalStorage::set(TOKEN, t).unwrap_or_default(),
        None => LocalStorage::delete(TOKEN),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    pub status: u16,
    pub text: String,
}

pub type Res<T> = Result<T, Failure>;

async fn request(
    method: Method,
    path: &str,
    kind: &str,
    body: Option<impl Into<wasm_bindgen::JsValue>>,
) -> Res<String> {
    let offline = |_| Failure {
        status: 0,
        text: "Tidak ada koneksi ke server".into(),
    };
    let mut r = RequestBuilder::new(&format!("/api{path}")).method(method);
    if let Some(t) = token() {
        r = r.header("authorization", &format!("Bearer {t}"));
    }
    let res = match body {
        Some(b) => r.header("content-type", kind).body(b),
        None => r.build(),
    }
    .map_err(offline)?
    .send()
    .await
    .map_err(offline)?;
    let (ok, status) = (res.ok(), res.status());
    let text = res.text().await.map_err(offline)?;
    if ok {
        return Ok(text);
    }
    let text = serde_json::from_str::<ApiError>(&text)
        .map(|e| e.error)
        .unwrap_or_else(|_| "Server sedang tidak bisa dihubungi".into());
    Err(Failure { status, text })
}

fn parse<T: DeserializeOwned>(s: String) -> Res<T> {
    // 204 answers have no body.
    let s = if s.is_empty() { "null" } else { &s };
    serde_json::from_str(s).map_err(|e| Failure {
        status: 0,
        text: format!("Jawaban server tidak terbaca: {e}"),
    })
}

fn json(b: &impl Serialize) -> Option<String> {
    Some(serde_json::to_string(b).expect("serializable"))
}

pub async fn get<T: DeserializeOwned>(path: &str) -> Res<T> {
    parse(request(Method::GET, path, JSON, None::<String>).await?)
}
pub async fn post<T: DeserializeOwned>(path: &str, body: &impl Serialize) -> Res<T> {
    parse(request(Method::POST, path, JSON, json(body)).await?)
}
pub async fn put<T: DeserializeOwned>(path: &str, body: &impl Serialize) -> Res<T> {
    parse(request(Method::PUT, path, JSON, json(body)).await?)
}
pub async fn patch<T: DeserializeOwned>(path: &str, body: &impl Serialize) -> Res<T> {
    parse(request(Method::PATCH, path, JSON, json(body)).await?)
}
pub async fn delete(path: &str, body: &impl Serialize) -> Res<()> {
    request(Method::DELETE, path, JSON, json(body))
        .await
        .map(drop)
}
/// Like `delete`, for calls that answer with what is left.
pub async fn remove<T: DeserializeOwned>(path: &str) -> Res<T> {
    parse(request(Method::DELETE, path, JSON, json(&())).await?)
}
pub async fn upload<T: DeserializeOwned>(path: &str, jpeg: js_sys::Uint8Array) -> Res<T> {
    parse(request(Method::POST, path, "image/jpeg", Some(jpeg)).await?)
}

/// Version of the Android app offered for download.
pub async fn latest_app() -> Option<String> {
    #[derive(serde::Deserialize)]
    struct App {
        version: String,
    }
    let r = gloo_net::http::Request::get("/app.json")
        .send()
        .await
        .ok()?;
    Some(r.json::<App>().await.ok()?.version)
}
