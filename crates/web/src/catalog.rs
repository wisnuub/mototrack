//! Motorcycle brands and models, loaded once from a static file.

use leptos::prelude::*;
use serde::Deserialize;
use std::sync::{Arc, OnceLock};
use wasm_bindgen_futures::spawn_local;

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Brand {
    pub id: String,
    pub name: String,
    pub logo: bool,
    /// The first `local` models are sold or common in Indonesia.
    pub local: usize,
    pub models: Vec<Model>,
}

/// name, cc (0 = electric), type
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Model(pub String, pub Option<i32>, pub Option<String>);

impl Model {
    pub fn detail(&self) -> String {
        let kind = self.2.as_deref().map(|k| match k {
            "matic" => "Matic",
            "bebek" => "Bebek",
            "sport" => "Sport",
            "naked" => "Naked",
            "trail" => "Trail",
            "adventure" => "Adventure",
            "cruiser" => "Cruiser",
            "touring" => "Touring",
            "klasik" => "Klasik",
            _ => "Listrik",
        });
        let cc = self.1.filter(|c| *c > 0).map(|c| format!("{c} cc"));
        [cc.as_deref(), kind]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(", ")
    }
}

pub type Catalog = Arc<Vec<Brand>>;

static LOADED: OnceLock<ArcRwSignal<Option<Catalog>>> = OnceLock::new();

/// Starts the download on first use.
pub fn catalog() -> ArcRwSignal<Option<Catalog>> {
    LOADED
        .get_or_init(|| {
            let s = ArcRwSignal::new(None);
            let set = s.clone();
            spawn_local(async move {
                while set.get_untracked().is_none() {
                    if let Ok(r) = gloo_net::http::Request::get("/assets/catalog.json")
                        .send()
                        .await
                        && let Ok(c) = r.json::<Vec<Brand>>().await
                    {
                        set.set(Some(Arc::new(c)));
                        return;
                    }
                    gloo_timers::future::TimeoutFuture::new(5_000).await;
                }
            });
            s
        })
        .clone()
}

/// `dark` picks the version drawn for dark surfaces.
pub fn logo_url(id: &str, dark: bool) -> Option<String> {
    let c = catalog().get()?;
    c.iter().find(|b| b.id == id).filter(|b| b.logo).map(|_| {
        let dir = if dark { "dark/" } else { "" };
        format!("/assets/brands/{dir}{id}.webp")
    })
}

/// Catalog name for an id; custom brands are stored by name.
pub fn brand_name(id: &str) -> String {
    catalog()
        .get()
        .and_then(|c| c.iter().find(|b| b.id == id).map(|b| b.name.clone()))
        .unwrap_or_else(|| id.into())
}

pub fn fold(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Search over brand and model together: "yamaha nmax", "nmax", "cbr150".
pub fn search(c: &Catalog, q: &str, limit: usize) -> Vec<(Brand, Model)> {
    let words: Vec<String> = q
        .split_whitespace()
        .map(fold)
        .filter(|w| !w.is_empty())
        .collect();
    if words.is_empty() {
        return vec![];
    }
    let whole = words.concat();
    let mut hits = vec![];
    for (bi, b) in c.iter().enumerate() {
        let brand = fold(&b.name);
        for (mi, m) in b.models.iter().enumerate() {
            let name = fold(&m.0);
            let full = format!("{brand}{name}");
            if !words.iter().all(|w| full.contains(w.as_str())) && !full.contains(&whole) {
                continue;
            }
            let score = (
                !(name == whole || full == whole),
                !(name.starts_with(&whole) || full.starts_with(&whole)),
                mi >= b.local,
                name.len(),
                bi,
            );
            hits.push((score, bi, mi));
        }
    }
    hits.sort();
    hits.into_iter()
        .take(limit)
        .map(|(_, b, m)| {
            let b = &c[b];
            (
                Brand {
                    models: vec![],
                    ..b.clone()
                },
                b.models[m].clone(),
            )
        })
        .collect()
}
