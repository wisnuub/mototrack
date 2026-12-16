//! Rides on disk. Every batch is sealed the moment it is full: hashed into the
//! chain, signed by the phone's hardware key and written out. Uploading is a
//! separate step that can happen hours later.
//!
//! rides/<id>/meta.json   written by the recorder only
//! rides/<id>/000001.b    signature line, then the exact body to upload;
//!                        deleted once the server has it

use moto_shared::{
    api::{RideBatch, RideStarted},
    geo::distance_m,
    trust::{Sample, is_jump},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    path::{Path, PathBuf},
};
use uuid::Uuid;

/// Half a minute of riding is the most a crash can lose.
const BATCH: usize = 30;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Meta {
    pub id: Uuid,
    /// Hash the next batch has to point at.
    pub prev: String,
    /// Recorded with an enrolled hardware key.
    pub signed: bool,
    /// Phone clock, unix ms.
    pub since: i64,
    pub last: i64,
    pub batches: i32,
    pub km: f64,
    pub finished: bool,
}

pub struct Recorder {
    dir: PathBuf,
    pub meta: Meta,
    buf: Vec<Sample>,
    prev: Option<Sample>,
    pub kmh: f32,
    pub mock: bool,
}

/// Never leaves a half-written file behind.
pub fn write(path: &Path, data: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, data)?;
    fs::rename(tmp, path)
}

pub fn read<T: DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

impl Recorder {
    pub fn start(root: &Path, r: RideStarted, signed: bool, now: i64) -> io::Result<Self> {
        let dir = root.join(r.id.to_string());
        fs::create_dir_all(&dir)?;
        let meta = Meta {
            id: r.id,
            prev: r.seed,
            signed,
            since: now,
            last: now,
            batches: 0,
            km: 0.0,
            finished: false,
        };
        let me = Self::open(dir, meta);
        me.save()?;
        Ok(me)
    }

    fn open(dir: PathBuf, meta: Meta) -> Self {
        Self {
            dir,
            meta,
            buf: vec![],
            prev: None,
            kmh: 0.0,
            mock: false,
        }
    }

    /// Picks up the ride that was running when the app died, if that was
    /// recent. Older ones are closed so they can be uploaded.
    pub fn resume(root: &Path, now: i64) -> Option<Self> {
        let mut found = None;
        for (dir, meta) in rides(root) {
            if meta.finished {
                continue;
            }
            let recent = (0..15 * 60_000).contains(&(now - meta.last));
            let mut r = Self::open(dir, meta);
            if recent && found.is_none() {
                found = Some(r);
            } else {
                r.meta.finished = true;
                let _ = r.save();
            }
        }
        found
    }

    fn save(&self) -> io::Result<()> {
        write(
            &self.dir.join("meta.json"),
            &serde_json::to_vec(&self.meta).expect("serializable"),
        )
    }

    /// Returns true when a batch became ready for upload.
    pub fn push(&mut self, s: Sample, now: i64, sign: impl Fn(&[u8]) -> Option<Vec<u8>>) -> bool {
        // The GPS sometimes delivers the same fix twice.
        if self.prev.as_ref().is_some_and(|p| s.e <= p.e || s.t < p.t) {
            return false;
        }
        self.kmh = if s.spd > 0.8 { s.spd * 3.6 } else { 0.0 };
        self.mock |= s.mock;
        if s.acc <= 50.0 {
            if let Some(p) = self.prev.as_ref().filter(|_| s.spd > 1.5) {
                let d = distance_m((p.lat, p.lng), (s.lat, s.lng));
                if !is_jump(d, (s.e - p.e) as f64 / 1000.0, (p.acc + s.acc) as f64) {
                    self.meta.km += d / 1000.0;
                }
            }
            self.prev = Some(s.clone());
        }
        self.meta.last = now;
        self.buf.push(s);
        self.buf.len() >= BATCH && self.seal(sign)
    }

    fn seal(&mut self, sign: impl Fn(&[u8]) -> Option<Vec<u8>>) -> bool {
        if self.buf.is_empty() {
            return false;
        }
        let body = serde_json::to_vec(&RideBatch {
            ride: self.meta.id,
            seq: self.meta.batches,
            prev: self.meta.prev.clone(),
            samples: self.buf.clone(),
        })
        .expect("serializable");
        let sig = if self.meta.signed {
            sign(&body).unwrap_or_default()
        } else {
            vec![]
        };
        let mut file = crate::b64(&sig).into_bytes();
        file.push(b'\n');
        file.extend_from_slice(&body);
        let name = format!("{:06}.b", self.meta.batches);
        // Storage full: keep the samples and try again with the next fix.
        if write(&self.dir.join(name), &file).is_err() {
            return false;
        }
        self.meta.prev = hex::encode(Sha256::digest(&body));
        self.meta.batches += 1;
        self.buf.clear();
        let _ = self.save();
        true
    }

    pub fn finish(mut self, sign: impl Fn(&[u8]) -> Option<Vec<u8>>) {
        self.seal(sign);
        self.meta.finished = true;
        let _ = self.save();
    }
}

/// Oldest first: the server only accepts one open ride at a time.
pub fn rides(root: &Path) -> Vec<(PathBuf, Meta)> {
    let mut v: Vec<(PathBuf, Meta)> = fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.path(), read(&e.path().join("meta.json"))?)))
        .collect();
    v.sort_by_key(|(_, m)| m.since);
    v
}

/// Batches still waiting, in order.
pub fn batches(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "b"))
        .collect();
    v.sort();
    v
}

/// Signature (base64, may be empty) and body.
pub fn load_batch(path: &Path) -> Option<(String, Vec<u8>)> {
    let mut sig = fs::read(path).ok()?;
    let cut = sig.iter().position(|b| *b == b'\n')?;
    let body = sig.split_off(cut + 1);
    sig.pop();
    Some((String::from_utf8(sig).ok()?, body))
}
