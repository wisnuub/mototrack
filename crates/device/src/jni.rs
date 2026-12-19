//! Binding to `id.mototrack.app.Core` in Kotlin.

use crate::{Core, Event, Host, Sample};
use jni::{
    JNIEnv, JavaVM,
    objects::{GlobalRef, JByteArray, JClass, JObject, JObjectArray, JShortArray, JString, JValue},
    sys::{jboolean, jdouble, jfloat, jint, jlong, jstring},
};
use std::{
    path::PathBuf,
    sync::{Arc, OnceLock},
};

static CORE: OnceLock<Arc<Core>> = OnceLock::new();

struct Android {
    vm: JavaVM,
    host: GlobalRef,
}

impl Android {
    /// Runs `f` with its own frame: worker threads stay attached, so local
    /// references would pile up otherwise.
    fn with<T>(
        &self,
        f: impl FnOnce(&mut JNIEnv, &JObject) -> jni::errors::Result<T>,
    ) -> Option<T> {
        let mut env = self.vm.attach_current_thread_permanently().ok()?;
        let r = env.with_local_frame(32, |env| f(env, self.host.as_obj()));
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_describe();
            let _ = env.exception_clear();
            return None;
        }
        r.ok()
    }

    fn text(&self, method: &str, s: &str) {
        self.with(|env, host| {
            let s = env.new_string(s)?;
            env.call_method(host, method, "(Ljava/lang/String;)V", &[JValue::Object(&s)])?;
            Ok(())
        });
    }
}

impl Host for Android {
    fn attest(&self, challenge: &[u8]) -> Option<Vec<String>> {
        self.with(|env, host| {
            let c = env.byte_array_from_slice(challenge)?;
            let r = env
                .call_method(
                    host,
                    "attest",
                    "([B)[Ljava/lang/String;",
                    &[JValue::Object(&c)],
                )?
                .l()?;
            if r.is_null() {
                return Ok(None);
            }
            let r = JObjectArray::from(r);
            let mut v = vec![];
            for i in 0..env.get_array_length(&r)? {
                let s = JString::from(env.get_object_array_element(&r, i)?);
                v.push(env.get_string(&s)?.into());
            }
            Ok(Some(v))
        })?
    }

    fn sign(&self, msg: &[u8]) -> Option<Vec<u8>> {
        self.with(|env, host| {
            let m = env.byte_array_from_slice(msg)?;
            let r = env
                .call_method(host, "sign", "([B)[B", &[JValue::Object(&m)])?
                .l()?;
            if r.is_null() {
                return Ok(None);
            }
            env.convert_byte_array(JByteArray::from(r)).map(Some)
        })?
    }

    fn state(&self, json: &str) {
        self.text("state", json);
    }
    fn event(&self, e: &Event) {
        self.text("event", &serde_json::to_string(e).expect("serializable"));
    }
}

fn string(env: &mut JNIEnv, s: &JString) -> String {
    env.get_string(s).map(Into::into).unwrap_or_default()
}
fn some(x: f32) -> Option<f32> {
    x.is_finite().then_some(x)
}

macro_rules! export {
    ($name:ident($env:ident $(, $arg:ident: $ty:ty)*) $(-> $ret:ty)? $body:block) => {
        #[unsafe(no_mangle)]
        #[allow(non_snake_case, clippy::too_many_arguments, unused_mut, unused_variables)]
        pub extern "system" fn $name<'l>(mut $env: JNIEnv<'l>, _class: JClass<'l> $(, $arg: $ty)*) $(-> $ret)? $body
    };
}

export!(Java_id_mototrack_app_Core_start(env, host: JObject<'l>, dir: JString<'l>, server: JString<'l>, version: JString<'l>) {
    let (Ok(vm), Ok(host)) = (env.get_java_vm(), env.new_global_ref(host)) else { return };
    let (dir, server, version) = (string(&mut env, &dir), string(&mut env, &server), string(&mut env, &version));
    CORE.get_or_init(|| Core::start(Arc::new(Android { vm, host }), PathBuf::from(dir), &server, &version));
});
export!(Java_id_mototrack_app_Core_state(env) -> jstring {
    let s = CORE.get().map(|c| c.state()).unwrap_or_else(|| "{}".into());
    env.new_string(s).map_or(std::ptr::null_mut(), |s| s.into_raw())
});
export!(Java_id_mototrack_app_Core_session(env, token: JString<'l>) {
    let t = string(&mut env, &token);
    if let Some(c) = CORE.get() { c.session(&t) }
});
export!(Java_id_mototrack_app_Core_host(env, json: JString<'l>) {
    let j = string(&mut env, &json);
    if let Some(c) = CORE.get() { c.set_host(&j) }
});
export!(Java_id_mototrack_app_Core_startRide(env) {
    if let Some(c) = CORE.get() { c.start_ride() }
});
export!(Java_id_mototrack_app_Core_stopRide(env) {
    if let Some(c) = CORE.get() { c.stop_ride() }
});
export!(Java_id_mototrack_app_Core_share(env, on: jboolean) {
    if let Some(c) = CORE.get() { c.share(on != 0) }
});
export!(Java_id_mototrack_app_Core_navigate(env, trip: JString<'l>) {
    let t = string(&mut env, &trip);
    if let Some(c) = CORE.get() { c.navigate(&t) }
});
export!(Java_id_mototrack_app_Core_autostart(env, lines: JString<'l>) {
    let t = string(&mut env, &lines);
    if let Some(c) = CORE.get() { c.autostart(&t) }
});
export!(Java_id_mototrack_app_Core_navMute(env, muted: jboolean) {
    if let Some(c) = CORE.get() { c.nav_mute(muted != 0) }
});
export!(Java_id_mototrack_app_Core_navTrip(env) -> jstring {
    let s = CORE.get().map(|c| c.nav_trip()).unwrap_or_default();
    env.new_string(s).map_or(std::ptr::null_mut(), |s| s.into_raw())
});
export!(Java_id_mototrack_app_Core_voiceJoin(env, group: JString<'l>) {
    let g = string(&mut env, &group);
    if let Some(c) = CORE.get() { c.voice_join(&g) }
});
export!(Java_id_mototrack_app_Core_voiceLeave(env) {
    if let Some(c) = CORE.get() { c.voice_leave() }
});
export!(Java_id_mototrack_app_Core_voiceMute(env, muted: jboolean) {
    if let Some(c) = CORE.get() { c.voice_mute(muted != 0) }
});
export!(Java_id_mototrack_app_Core_mic(env, pcm: JShortArray<'l>, n: jint) {
    let mut buf = vec![0i16; n.max(0) as usize];
    if env.get_short_array_region(&pcm, 0, &mut buf).is_ok() && let Some(c) = CORE.get() {
        c.mic(&buf);
    }
});
export!(Java_id_mototrack_app_Core_speaker(env, pcm: JShortArray<'l>) {
    let mut buf = vec![0i16; env.get_array_length(&pcm).unwrap_or(0) as usize];
    if let Some(c) = CORE.get() { c.speaker(&mut buf) }
    let _ = env.set_short_array_region(&pcm, 0, &buf);
});
export!(Java_id_mototrack_app_Core_fix(
    env, t: jlong, e: jlong, lat: jdouble, lng: jdouble, alt: jfloat, spd: jfloat, brg: jfloat, acc: jfloat,
    sats: jint, cn0: jfloat, cn0Sd: jfloat, mock: jboolean, vib: jfloat, yaw: jfloat, battery: jint, charging: jboolean
) {
    let s = Sample {
        t, e, lat, lng, alt: some(alt), spd, brg: some(brg), acc,
        sats: sats.clamp(0, 255) as u8, cn0, cn0_sd: cn0Sd, mock: mock != 0, vib: some(vib), yaw: some(yaw),
    };
    if let Some(c) = CORE.get() {
        c.fix(s, u8::try_from(battery).ok(), charging != 0);
    }
});
