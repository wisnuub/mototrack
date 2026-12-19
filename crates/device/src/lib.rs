//! Core of the Android app: recording, upload, live position and intercom.
//! Kotlin only talks to the operating system (GPS, sensors, audio, keystore)
//! and implements [`Host`]. Nothing here depends on Android, so the whole path
//! is tested on a PC against the real server.

mod engine;
#[cfg(target_os = "android")]
mod jni;
mod net;
mod ride;
pub mod voice;

pub use engine::Core;
pub use moto_shared::{route::Trip, trust::Sample};

use base64::{Engine as _, prelude::BASE64_STANDARD};
use serde::Serialize;

pub trait Host: Send + Sync + 'static {
    /// Creates a new hardware key bound to the challenge and returns its
    /// certificate chain, leaf first, base64. None when the phone cannot.
    fn attest(&self, challenge: &[u8]) -> Option<Vec<String>>;
    /// Signs with that key (ECDSA P-256, SHA-256, DER).
    fn sign(&self, msg: &[u8]) -> Option<Vec<u8>>;
    /// Complete state as JSON, called whenever something changed.
    fn state(&self, json: &str);
    fn event(&self, e: &Event);
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Event {
    Toast {
        text: String,
    },
    /// Navigation: read this out loud.
    Speak {
        text: String,
    },
    Chat {
        group: String,
        name: String,
        body: String,
    },
    Sos {
        user: String,
        name: String,
    },
    SosEnd {
        user: String,
    },
    /// Today's ride: someone arrived at the meeting point, or their phone
    /// went quiet or came back. Quiet ones make no sound.
    Rider {
        user: String,
        title: String,
        text: String,
        quiet: bool,
    },
}

fn b64(b: &[u8]) -> String {
    BASE64_STANDARD.encode(b)
}
