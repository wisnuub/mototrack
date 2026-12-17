//! Hourly forecast from Open-Meteo.

use crate::{
    fmt, map,
    store::{Sheet, Store, store},
    ui::*,
};
use leptos::prelude::*;
use moto_shared::geo::distance_m;
use serde::Deserialize;
use wasm_bindgen_futures::spawn_local;

const HOUR: i64 = 3_600_000;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hour {
    pub at: i64,
    pub temp: f64,
    /// Chance of rain, percent.
    pub rain: u8,
    pub code: u8,
}

pub type Forecast = Vec<Hour>;

/// The forecast shown on the map.
#[derive(Debug, Clone, PartialEq)]
pub struct Local {
    hours: Forecast,
    at: (f64, f64),
    /// At the rider, otherwise at the middle of the map.
    mine: bool,
    loaded: i64,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Answer {
    One(Spot),
    Many(Vec<Spot>),
}
#[derive(Deserialize)]
struct Spot {
    hourly: Hourly,
}
#[derive(Deserialize)]
struct Hourly {
    time: Vec<i64>,
    temperature_2m: Vec<Option<f64>>,
    precipitation_probability: Vec<Option<u8>>,
    weather_code: Vec<Option<u8>>,
}

impl Hourly {
    fn hours(self) -> Forecast {
        let hour = |i: usize| {
            Some(Hour {
                at: self.time[i] * 1000,
                temp: (*self.temperature_2m.get(i)?)?,
                rain: self.precipitation_probability.get(i)?.unwrap_or(0),
                code: (*self.weather_code.get(i)?)?,
            })
        };
        (0..self.time.len()).filter_map(hour).collect()
    }
}

/// A week ahead for each point. Positions are rounded to about a kilometre.
pub async fn forecast(points: &[(f64, f64)]) -> Option<Vec<Forecast>> {
    let list = |f: fn(&(f64, f64)) -> f64| {
        let v: Vec<_> = points.iter().map(|p| format!("{:.2}", f(p))).collect();
        v.join(",")
    };
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={}&longitude={}&hourly=temperature_2m,precipitation_probability,weather_code&forecast_days=7&timeformat=unixtime",
        list(|p| p.0),
        list(|p| p.1)
    );
    let a: Answer = gloo_net::http::Request::get(&url)
        .send()
        .await
        .ok()?
        .json()
        .await
        .ok()?;
    let spots = match a {
        Answer::One(s) => vec![s],
        Answer::Many(s) => s,
    };
    Some(spots.into_iter().map(|s| s.hourly.hours()).collect())
}

/// The hour a moment falls into.
pub fn at(f: &[Hour], ms: i64) -> Option<Hour> {
    f.iter()
        .find(|h| (h.at..h.at + HOUR).contains(&ms))
        .copied()
}

impl Hour {
    pub fn icon(&self) -> &'static str {
        match self.code {
            0 => "sun",
            1 | 2 => "cloud-sun",
            3 => "cloud",
            45 | 48 => "cloud-fog",
            51..=57 => "cloud-drizzle",
            95.. => "cloud-lightning",
            _ => "cloud-rain",
        }
    }
    pub fn text(&self) -> &'static str {
        match self.code {
            0 => "Cerah",
            1 | 2 => "Cerah berawan",
            3 => "Berawan",
            45 | 48 => "Berkabut",
            51..=57 => "Gerimis",
            61 | 80 => "Hujan ringan",
            65 | 82 => "Hujan deras",
            95.. => "Hujan petir",
            _ => "Hujan",
        }
    }
    pub fn wet(&self) -> bool {
        self.rain >= 50
    }
}

/// Loads the forecast again when it is old or the rider is somewhere else.
fn refresh(st: Store) {
    let mine = untrack(|| st.at());
    let Some(at) = mine.or_else(|| {
        // Without a position the map decides, once it shows one area.
        let [s, _, n, _] = map::bounds();
        (n - s > 0.0 && n - s < 2.0).then(map::center)
    }) else {
        return;
    };
    let now = fmt::now();
    let fresh = st.weather.with_untracked(|w| {
        w.as_ref().is_some_and(|w| {
            now - w.loaded < HOUR / 2 && w.mine == mine.is_some() && distance_m(w.at, at) < 10_000.0
        })
    });
    if fresh {
        return;
    }
    spawn_local(async move {
        if let Some(hours) = forecast(&[at]).await.and_then(|f| f.into_iter().next()) {
            st.weather.set(Some(Local {
                hours,
                at,
                mine: mine.is_some(),
                loaded: now,
            }));
        }
    });
}

#[component]
pub fn WeatherChip() -> impl IntoView {
    let st = store();
    // Roughly every ten kilometres, plus a slow clock for old forecasts.
    let place = Memo::new(move |_| {
        let near = st.at().map(|p| ((p.0 * 10.0) as i32, (p.1 * 10.0) as i32));
        (near, st.now.get() / 60_000)
    });
    Effect::new(move |_| {
        // Read, not just tracked: a memo nobody read never runs.
        place.get();
        refresh(st);
    });
    move || {
        let now = st
            .weather
            .with(|w| w.as_ref().and_then(|w| at(&w.hours, st.now.get())))?;
        let temp = fmt::num(now.temp, 0);
        let wet = now.wet() || now.code > 50;
        let label = format!("Cuaca: {}, {temp} derajat", now.text());
        Some(view! {
            <button class="chip" class:wet=wet aria-label=label on:click=move |_| st.sheet.set(Some(Sheet::Weather))>
                <Icon name=now.icon()/>{temp}"°"
            </button>
        })
    }
}

/// When it stays dry and when it does not, in one sentence.
fn verdict(hours: &[Hour]) -> String {
    let Some(first) = hours.first() else {
        return String::new();
    };
    let change = hours.iter().find(|h| h.wet() != first.wet());
    match (first.wet(), change) {
        (false, None) => "Kemungkinan besar kering 12 jam ke depan.".into(),
        (false, Some(h)) => format!(
            "Kemungkinan kering sampai sekitar {}. Setelah itu bisa hujan, bawa jas hujan.",
            fmt::time(h.at)
        ),
        (true, None) => "Kemungkinan hujan 12 jam ke depan. Bawa jas hujan dan jaga jarak.".into(),
        (true, Some(h)) => format!(
            "Kemungkinan hujan sekarang, mereda sekitar {}.",
            fmt::time(h.at)
        ),
    }
}

#[component]
pub fn WeatherPanel() -> impl IntoView {
    let st = store();
    move || {
        let (now, w) = (st.now.get(), st.weather.get()?);
        let next: Vec<Hour> = w
            .hours
            .iter()
            .filter(|h| h.at + HOUR > now)
            .take(12)
            .copied()
            .collect();
        let first = *next.first()?;
        let place = if w.mine {
            "Di posisimu"
        } else {
            "Di sekitar tengah peta"
        };
        let hour = |h: &Hour| {
            view! {
                <li class:wet=h.wet()>
                    <small>{fmt::time(h.at)}</small><Icon name=h.icon()/><b>{fmt::num(h.temp, 0)}"°"</b><small>{h.rain}"%"</small>
                </li>
            }
        };
        Some(view! {
            <div class="sky">
                <Icon name=first.icon()/>
                <b>{fmt::num(first.temp, 0)}"°"</b>
                <span>{first.text()}<small>{place}</small></span>
            </div>
            <p>{verdict(&next)}</p>
            <ul class="hours">{next.iter().map(hour).collect_view()}</ul>
            <p class="hint">"Persen adalah peluang hujan. Perkiraan dari Open-Meteo."</p>
        })
    }
}
