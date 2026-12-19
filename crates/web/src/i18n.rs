//! Words follow the phone's language: English when the system is English,
//! Indonesian otherwise. Older screens are still Indonesian only.

use moto_shared::api::{Answer, InfoTag, RideLogEntry, RideLogKind};

thread_local! {
    static EN: bool = web_sys::window()
        .and_then(|w| w.navigator().language())
        .is_some_and(|l| l.to_ascii_lowercase().starts_with("en"));
}

pub fn en() -> bool {
    EN.with(|e| *e)
}

/// Indonesian, or English on an English phone.
pub fn t(id: &'static str, en_: &'static str) -> &'static str {
    if en() { en_ } else { id }
}

pub fn answer(a: Answer) -> &'static str {
    match a {
        Answer::Yes => t("Ikut", "Going"),
        Answer::No => t("Belum bisa ikut", "Can't make it"),
        Answer::Maybe => t("Belum tahu", "Not sure yet"),
    }
}

pub fn tag(x: InfoTag) -> &'static str {
    match x {
        InfoTag::Razia => t("Razia", "Police check"),
        InfoTag::Macet => t("Macet", "Traffic jam"),
        InfoTag::Tutup => t("Jalan ditutup", "Road closed"),
        InfoTag::Banjir => t("Banjir", "Flood"),
        InfoTag::Kecelakaan => t("Kecelakaan", "Accident"),
        InfoTag::Rusak => t("Jalan rusak", "Bad road"),
    }
}

pub fn tag_icon(x: InfoTag) -> &'static str {
    match x {
        InfoTag::Razia => "shield-alert",
        InfoTag::Macet => "car",
        InfoTag::Tutup => "construction",
        InfoTag::Banjir => "waves",
        InfoTag::Kecelakaan => "triangle-alert",
        InfoTag::Rusak => "construction",
    }
}

/// One line of the ride log, as said in a toast.
pub fn log_line(e: &RideLogEntry) -> String {
    let n = &e.name;
    match (e.kind, en()) {
        (RideLogKind::Arrived, false) => format!("{n} sudah sampai di titik kumpul"),
        (RideLogKind::Arrived, true) => format!("{n} arrived at the meeting point"),
        (RideLogKind::Lost, false) => match e.battery {
            Some(b) => format!("{n} terdisconnect, baterai terakhir {b}%"),
            None => format!("{n} terdisconnect"),
        },
        (RideLogKind::Lost, true) => match e.battery {
            Some(b) => format!("{n} disconnected, last battery {b}%"),
            None => format!("{n} disconnected"),
        },
        (RideLogKind::Back, false) => format!("{n} tersambung lagi"),
        (RideLogKind::Back, true) => format!("{n} is back online"),
    }
}
