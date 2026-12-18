use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = MotoMap)]
    pub fn init(
        id: &str,
        dark: bool,
        pick: &Closure<dyn Fn(f64, f64)>,
        follow: &Closure<dyn Fn(String)>,
        moved: &Closure<dyn Fn()>,
        opened: &Closure<dyn Fn(String)>,
        spotted: &Closure<dyn Fn(f64, f64)>,
    );
    #[wasm_bindgen(js_namespace = MotoMap)]
    pub fn theme(dark: bool);
    #[wasm_bindgen(js_namespace = MotoMap)]
    pub fn riders(json: &str);
    #[wasm_bindgen(js_namespace = MotoMap)]
    pub fn follow(id: &str) -> bool;
    #[wasm_bindgen(js_namespace = MotoMap)]
    pub fn fit();
    #[wasm_bindgen(js_namespace = MotoMap)]
    pub fn destination(name: &str, lat: f64, lng: f64);
    #[wasm_bindgen(js_namespace = MotoMap)]
    pub fn track(json: &str);
    #[wasm_bindgen(js_namespace = MotoMap)]
    pub fn route(json: &str);
    #[wasm_bindgen(js_namespace = MotoMap)]
    pub fn stops(json: &str);
    #[wasm_bindgen(js_namespace = MotoMap)]
    pub fn heat(json: &str);
    #[wasm_bindgen(js_namespace = MotoMap)]
    pub fn events(json: &str);
    #[wasm_bindgen(js_namespace = MotoMap)]
    pub fn spots(json: &str);
    #[wasm_bindgen(js_namespace = MotoMap)]
    pub fn drive(on: bool);
    #[wasm_bindgen(js_namespace = MotoMap)]
    pub fn speak(text: &str);
    #[wasm_bindgen(js_namespace = MotoMap, js_name = bounds)]
    fn bounds_json() -> String;
    #[wasm_bindgen(js_namespace = MotoMap, js_name = flyTo)]
    pub fn fly_to(lat: f64, lng: f64);
    #[wasm_bindgen(js_namespace = MotoMap, js_name = center)]
    fn center_json() -> String;
    #[wasm_bindgen(js_namespace = MotoMap)]
    pub fn reset();
}

/// South, west, north, east.
pub fn bounds() -> [f64; 4] {
    serde_json::from_str(&bounds_json()).unwrap_or_default()
}

pub fn center() -> (f64, f64) {
    serde_json::from_str(&center_json()).unwrap_or_default()
}
