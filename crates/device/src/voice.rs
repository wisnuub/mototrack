//! Intercom audio: microphone in, everyone else mixed out. 48 kHz mono, 20 ms
//! Opus frames, matching the browser version.

use moto_shared::ws::{VOICE_FRAME, VOICE_RATE, parse_voice_down};
use std::{
    collections::{HashMap, VecDeque},
    sync::Mutex,
    time::{Duration, Instant},
};
use unsafe_libopus::*;
use uuid::Uuid;

const MAX_PACKET: usize = 400;

struct Encoder(*mut OpusEncoder);
struct Decoder(*mut OpusDecoder);
// Plain heap state without thread affinity; `&mut` keeps access exclusive.
unsafe impl Send for Encoder {}
unsafe impl Send for Decoder {}

impl Encoder {
    fn new() -> Self {
        let mut err = 0;
        // SAFETY: valid constants; the pointer is checked before use.
        unsafe {
            let e = opus_encoder_create(VOICE_RATE as i32, 1, OPUS_APPLICATION_VOIP, &mut err);
            assert!(err == OPUS_OK && !e.is_null(), "opus encoder: {err}");
            opus_encoder_ctl!(e, OPUS_SET_BITRATE_REQUEST, 24_000);
            opus_encoder_ctl!(e, OPUS_SET_COMPLEXITY_REQUEST, 5);
            Self(e)
        }
    }
    fn encode(&mut self, pcm: &[i16; VOICE_FRAME], out: &mut [u8]) -> Option<usize> {
        // SAFETY: both buffers are passed with their real lengths.
        let n = unsafe {
            opus_encode(
                self.0,
                pcm.as_ptr(),
                VOICE_FRAME as i32,
                out.as_mut_ptr(),
                out.len() as i32,
            )
        };
        usize::try_from(n).ok().filter(|n| *n > 0)
    }
}
impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: created in `new`, destroyed once.
        unsafe { opus_encoder_destroy(self.0) }
    }
}

impl Decoder {
    fn new() -> Self {
        let mut err = 0;
        // SAFETY: as above.
        unsafe {
            let d = opus_decoder_create(VOICE_RATE as i32, 1, &mut err);
            assert!(err == OPUS_OK && !d.is_null(), "opus decoder: {err}");
            Self(d)
        }
    }
    /// `None` conceals one lost frame.
    fn decode(&mut self, packet: Option<&[u8]>, out: &mut VecDeque<i16>) {
        // Browsers may pack up to 120 ms into one packet.
        let mut pcm = [0i16; VOICE_FRAME * 6];
        let (ptr, len, room) = match packet {
            Some(p) => (p.as_ptr(), p.len() as i32, pcm.len()),
            None => (std::ptr::null(), 0, VOICE_FRAME),
        };
        // SAFETY: lengths match the buffers; a null packet means loss.
        let n = unsafe { opus_decode(self.0, ptr, len, pcm.as_mut_ptr(), room as i32, 0) };
        if n > 0 {
            out.extend(&pcm[..n as usize]);
        }
    }
}
impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: created in `new`, destroyed once.
        unsafe { opus_decoder_destroy(self.0) }
    }
}

struct Mic {
    enc: Encoder,
    buf: Vec<i16>,
    /// The frame before speech was noticed, so first syllables are not cut.
    before: Option<[i16; VOICE_FRAME]>,
    noise: f32,
    /// Frames left to send after the last loud one.
    hang: u32,
    seq: u16,
}

impl Mic {
    fn new() -> Self {
        Self {
            enc: Encoder::new(),
            buf: Vec::with_capacity(VOICE_FRAME * 2),
            before: None,
            noise: 100.0,
            hang: 0,
            seq: 0,
        }
    }

    /// Voice detection above a floor that follows engine and wind noise.
    fn speaking(&mut self, pcm: &[i16]) -> bool {
        let e: f32 = pcm.iter().map(|x| *x as f32 * *x as f32).sum();
        let rms = (e / pcm.len() as f32).sqrt();
        if rms < self.noise {
            self.noise = (self.noise * 0.9 + rms * 0.1).max(20.0);
        } else {
            // Takes about ten seconds to accept a louder environment.
            self.noise = (self.noise * 1.004).min(4_000.0);
        }
        if rms > (self.noise * 2.2).max(160.0) {
            self.hang = 25;
        } else {
            self.hang = self.hang.saturating_sub(1);
        }
        self.hang > 0
    }

    fn packet(&mut self, pcm: &[i16; VOICE_FRAME]) -> Option<Vec<u8>> {
        let mut out = vec![0; 2 + MAX_PACKET];
        let n = self.enc.encode(pcm, &mut out[2..])?;
        out[..2].copy_from_slice(&self.seq.to_le_bytes());
        out.truncate(2 + n);
        self.seq = self.seq.wrapping_add(1);
        Some(out)
    }
}

struct Peer {
    dec: Decoder,
    pcm: VecDeque<i16>,
    seq: Option<u16>,
    playing: bool,
    at: Instant,
}

/// Enough to hide ordinary mobile network jitter.
const PREBUFFER: usize = VOICE_FRAME * 4;
/// After a stall, rather skip than talk half a second behind.
const MAX_BEHIND: usize = VOICE_FRAME * 22;

#[derive(Default)]
pub struct Voice {
    mic: Mutex<Option<Mic>>,
    peers: Mutex<HashMap<Uuid, Peer>>,
}

impl Voice {
    pub fn reset(&self) {
        *self.mic.lock().unwrap() = None;
        self.peers.lock().unwrap().clear();
    }

    /// Microphone samples in any chunk size; `send` gets finished packets.
    /// Returns whether the rider is being transmitted.
    pub fn capture(&self, pcm: &[i16], muted: bool, mut send: impl FnMut(Vec<u8>)) -> bool {
        let mut lock = self.mic.lock().unwrap();
        let mic = lock.get_or_insert_with(Mic::new);
        mic.buf.extend_from_slice(pcm);
        while mic.buf.len() >= VOICE_FRAME {
            let frame: [i16; VOICE_FRAME] = mic.buf[..VOICE_FRAME].try_into().unwrap();
            mic.buf.drain(..VOICE_FRAME);
            let was = mic.hang > 0;
            if muted {
                mic.hang = 0;
                mic.before = None;
            } else if mic.speaking(&frame) {
                let first = mic.before.take().filter(|_| !was);
                for f in first.iter().chain([&frame]) {
                    if let Some(p) = mic.packet(f) {
                        send(p);
                    }
                }
            } else {
                mic.before = Some(frame);
            }
        }
        mic.hang > 0
    }

    pub fn receive(&self, frame: &[u8]) {
        let Some((id, seq, opus)) = parse_voice_down(frame) else {
            return;
        };
        let mut peers = self.peers.lock().unwrap();
        let p = peers.entry(id).or_insert_with(|| Peer {
            dec: Decoder::new(),
            pcm: VecDeque::new(),
            seq: None,
            playing: false,
            at: Instant::now(),
        });
        let lost = p.seq.map_or(0, |s| seq.wrapping_sub(s).wrapping_sub(1));
        // Larger jumps are a restart of the sender, not loss.
        if (1..=3).contains(&lost) {
            for _ in 0..lost {
                p.dec.decode(None, &mut p.pcm);
            }
        }
        p.dec.decode(Some(opus), &mut p.pcm);
        p.seq = Some(seq);
        p.at = Instant::now();
        if p.pcm.len() > MAX_BEHIND {
            let cut = p.pcm.len() - PREBUFFER;
            p.pcm.drain(..cut);
        }
    }

    /// Fills `out` with everyone mixed together.
    pub fn mix(&self, out: &mut [i16]) {
        let mut sum = vec![0i32; out.len()];
        for p in self.peers.lock().unwrap().values_mut() {
            // A talker's last frames play out even below the prebuffer.
            let ended = p.at.elapsed() > Duration::from_millis(120);
            if !p.playing && p.pcm.len() < PREBUFFER && !ended {
                continue;
            }
            p.playing = true;
            let n = p.pcm.len().min(sum.len());
            for (s, x) in sum.iter_mut().zip(p.pcm.drain(..n)) {
                *s += x as i32;
            }
            if p.pcm.is_empty() {
                p.playing = false;
            }
        }
        for (o, s) in out.iter_mut().zip(sum) {
            *o = soft_clip(s);
        }
    }

    pub fn talking(&self) -> Vec<Uuid> {
        let mut v: Vec<Uuid> = self
            .peers
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, p)| p.at.elapsed() < Duration::from_millis(400))
            .map(|(id, _)| *id)
            .collect();
        v.sort();
        v
    }
}

/// Untouched up to 75 % volume, then bends instead of crackling.
fn soft_clip(x: i32) -> i16 {
    const KNEE: f32 = 24_576.0;
    const ROOM: f32 = 32_767.0 - KNEE;
    let a = x.abs() as f32;
    let y = if a <= KNEE {
        a
    } else {
        KNEE + ROOM * ((a - KNEE) / ROOM).tanh()
    };
    (y * x.signum() as f32) as i16
}

#[cfg(test)]
mod tests {
    use super::*;
    use moto_shared::ws::voice_down;

    fn tone(amp: f32, from: usize, n: usize) -> Vec<i16> {
        (from..from + n)
            .map(|i| (amp * (i as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin()) as i16)
            .collect()
    }
    fn rms(x: &[i16]) -> f32 {
        (x.iter().map(|x| (*x as f32).powi(2)).sum::<f32>() / x.len() as f32).sqrt()
    }

    #[test]
    fn speech_travels_and_silence_does_not() {
        let (a, b) = (Voice::default(), Voice::default());
        let id = Uuid::new_v4();
        let mut sent = 0;
        // Odd chunk size on purpose: Android delivers what it likes.
        for i in 0..50 {
            a.capture(&vec![0; 700], false, |_| sent += 1);
            let _ = i;
        }
        assert_eq!(sent, 0, "silence costs no data");
        let mut out = vec![0i16; 480];
        let mut heard = vec![];
        for i in 0..100 {
            let on = a.capture(&tone(8000.0, i * 960, 960), false, |p| {
                assert!(p.len() < 300);
                b.receive(&voice_down(id, &p));
            });
            assert!(on);
            for _ in 0..2 {
                b.mix(&mut out);
                heard.extend_from_slice(&out);
            }
        }
        assert_eq!(b.talking(), vec![id]);
        let level = rms(&heard[48_000..]);
        assert!((4000.0..7500.0).contains(&level), "{level}");
        assert!(!a.capture(&tone(8000.0, 0, 960), true, |_| panic!("muted")));
    }

    #[test]
    fn steady_engine_noise_stops_transmitting() {
        let v = Voice::default();
        let mut last = 0;
        for i in 0..1500 {
            v.capture(&tone(1500.0, i * 960, 960), false, |_| last = i);
        }
        assert!(last < 1300, "{last}");
    }

    #[test]
    fn a_stall_does_not_leave_a_delay() {
        let (a, b) = (Voice::default(), Voice::default());
        let id = Uuid::new_v4();
        for i in 0..200 {
            a.capture(&tone(9000.0, i * 960, 960), false, |p| {
                b.receive(&voice_down(id, &p))
            });
        }
        assert!(b.peers.lock().unwrap()[&id].pcm.len() <= MAX_BEHIND);
    }

    #[test]
    fn loud_mixes_bend() {
        assert_eq!(soft_clip(1000), 1000);
        assert!(soft_clip(90_000) > 32_000);
        assert!(soft_clip(-90_000) < -32_000);
    }
}
