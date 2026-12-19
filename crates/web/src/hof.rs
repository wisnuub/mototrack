//! Hall of Fame, drawn as an Indonesian direction sign: names on the left,
//! distances on the right.

use crate::{
    api,
    community::{Mark, TitleChip},
    fmt,
    store::{Sheet, store},
    ui::*,
};
use leptos::prelude::*;
use moto_shared::api::*;
use wasm_bindgen_futures::spawn_local;

const BOARDS: [(&str, &str, HofBoard); 5] = [
    ("distance", "Total jarak", HofBoard::Distance),
    ("longest", "Ride terjauh", HofBoard::Longest),
    ("days", "Paling rajin", HofBoard::Days),
    ("helpers", "Paling membantu", HofBoard::Helpers),
    ("groups", "Grup", HofBoard::Groups),
];

fn board_name(b: HofBoard) -> &'static str {
    BOARDS.iter().find(|x| x.2 == b).map_or("", |x| x.1)
}
const PERIODS: [(&str, &str); 3] = [
    ("month", "Bulan ini"),
    ("year", "Tahun ini"),
    ("all", "Sepanjang masa"),
];

/// The boards, inside the community page.
#[component]
pub fn HofBoards() -> impl IntoView {
    let st = store();
    let board = RwSignal::new(0usize);
    let period = RwSignal::new(0usize);
    // Keeps the board the answer belongs to, for the right unit.
    let data = RwSignal::new(None::<(usize, Result<Hof, String>)>);
    Effect::new(move |_| {
        let (b, p) = (board.get(), period.get());
        spawn_local(async move {
            let r = api::get::<Hof>(&format!(
                "/hof?board={}&period={}",
                BOARDS[b].0, PERIODS[p].0
            ))
            .await;
            // Ignore answers to a filter that is no longer selected.
            if (board.get_untracked(), period.get_untracked()) == (b, p) {
                data.set(Some((b, r.map_err(|e| e.text))));
            }
        });
    });
    view! {
        <div class="hof">
            <div class="segments small">
                {BOARDS.iter().enumerate().map(|(i, b)| view! {
                    <button aria-pressed=move || (board.get() == i).to_string() on:click=move |_| board.set(i)>{b.1}</button>
                }).collect_view()}
            </div>
            <div class="periods">
                {PERIODS.iter().enumerate().map(|(i, p)| view! {
                    <button aria-pressed=move || (period.get() == i).to_string() on:click=move |_| period.set(i)>{p.1}</button>
                }).collect_view()}
            </div>
            {move || {
                let prize = BOARDS[board.get()].2.title().filter(|_| period.get() == 0);
                prize.map(|t| view! {
                    <p class="prize"><Icon name="trophy"/><span>"Juara 1 bulan ini dapat gelar "<b>{t}</b>" sepanjang bulan depan."</span></p>
                })
            }}
            {move || match data.get() {
                None => view! { <div class="sign blank"><p>"Memuat papan"</p></div> }.into_any(),
                Some((_, Err(e))) => view! { <p class="hint center">{e}</p> }.into_any(),
                Some((b, Ok(h))) => view! {
                    <Board rows=h.rows board=BOARDS[b].0/>
                    <Holders list=h.holders/>
                    <Champions list=h.champions/>
                }.into_any(),
            }}
            <div class="fair">
                <Icon name="shield-check"/>
                <p>
                    <b>"Cuma ride asli yang dihitung."</b>
                    " Tiap ride dicek dari sinyal satelit, getaran dan putaran HP, jam GPS, dan chip keamanan HP. Lokasi palsu otomatis ditolak."
                </p>
            </div>
            <Show when=move || st.me.with(|m| m.as_ref().is_some_and(|m| m.hof_hidden))>
                <p class="hint">"Kamu sedang disembunyikan dari papan ini. Ubah di tab Saya."</p>
            </Show>
        </div>
    }
}

#[component]
fn Board(rows: Vec<HofRow>, board: &'static str) -> impl IntoView {
    if rows.is_empty() {
        return view! {
            <div class="sign blank">
                <b>"Papan ini masih kosong"</b>
                <p>"Jadi yang pertama: mulai riding dari aplikasi Android, minimal 1 km."</p>
            </div>
        }
        .into_any();
    }
    let st = store();
    let days = board == "days" || board == "helpers";
    let unit = match board {
        "days" => "hari",
        "helpers" => "terima kasih",
        _ => "km",
    };
    let people = board != "groups";
    let row = move |r: HofRow| {
        let id = r.id;
        let value = if days {
            fmt::num(r.value, 0)
        } else {
            fmt::km(r.value)
        };
        view! {
            <li class:me=r.me class:top=r.rank <= 3 class:tap=people on:click=move |_| if people { st.sheet.set(Some(Sheet::Rider(id))) }>
                <i>{r.rank}</i>
                {match (r.avatar, r.bike_brand) {
                    (Some(a), _) => view! { <span class="brand-tile face"><img src=avatar_url(a) alt="" loading="lazy"/></span> }.into_any(),
                    (None, Some(b)) => view! { <BrandTile id=b paper=true/> }.into_any(),
                    _ => ().into_any(),
                }}
                <span>
                    <b>{r.name}{r.badge.map(|b| view! { <Mark badge=b/> })}</b>
                    {r.titles.first().map(|b| view! { <TitleChip board=*b/> })}
                    {r.detail.map(|d| view! { <small>{d}</small> })}
                </span>
                <strong>{value}<small>{unit}</small></strong>
            </li>
        }
    };
    view! {
        <ol class="sign">{rows.into_iter().map(row).collect_view()}</ol>
        {(board == "groups").then(|| view! { <p class="hint">"Jarak grup dihitung dari ride anggota sejak mereka bergabung."</p> })}
        {(board == "helpers").then(|| view! { <p class="hint">"Terima kasih dari rider lain untuk info jalan yang dibagikan: razia, banjir, jalan rusak."</p> })}
    }
    .into_any()
}

/// This month's title holders, won on last month's boards.
#[component]
fn Holders(list: Vec<Holder>) -> impl IntoView {
    let st = store();
    (!list.is_empty()).then(|| {
        view! {
            <h2>"Pemegang gelar bulan ini"</h2>
            <ul class="holders">
                {list.into_iter().map(|h| {
                    let id = h.id;
                    view! {
                        <li>
                            <button class="row" on:click=move |_| st.sheet.set(Some(Sheet::Rider(id)))>
                                <span class="avatar"><Face avatar=h.avatar name=h.name.clone()/></span>
                                <span class="row-text">
                                    <TitleChip board=h.board/>
                                    <b>{h.name}</b>
                                    <small>{format!("Juara {} bulan lalu", board_name(h.board).to_lowercase())}</small>
                                </span>
                            </button>
                        </li>
                    }
                }).collect_view()}
            </ul>
        }
    })
}

#[component]
fn Champions(list: Vec<Champion>) -> impl IntoView {
    let row = |c: Champion| {
        let m: usize = c.month.get(5..7).and_then(|m| m.parse().ok()).unwrap_or(1);
        view! {
            <li>
                <time>{fmt::month(m - 1)}<small>{c.month.get(..4).unwrap_or("").to_string()}</small></time>
                {c.bike_brand.map(|b| view! { <BrandTile id=b/> })}
                <span><b>{c.name}</b><small>{c.bike}</small></span>
                <strong>{fmt::num(c.distance_km, 0)}" km"</strong>
            </li>
        }
    };
    (!list.is_empty()).then(|| {
        view! {
            <h2>"Juara bulanan"</h2>
            <ul class="champions">{list.into_iter().map(row).collect_view()}</ul>
        }
    })
}
