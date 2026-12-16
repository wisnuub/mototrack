use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = MotoMap)]
    pub fn init(
        id: &str,
        dark: bool,
        pick: &Closure<dyn Fn(f64, f64)>,
        follow: &Closure<dyn Fn(String)>,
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
    #[wasm_bindgen(js_namespace = MotoMap, js_name = flyTo)]
    pub fn fly_to(lat: f64, lng: f64);
    #[wasm_bindgen(js_namespace = MotoMap, js_name = center)]
    fn center_json() -> String;
    #[wasm_bindgen(js_namespace = MotoMap)]
    pub fn reset();
}

pub fn center() -> (f64, f64) {
    serde_json::from_str(&center_json()).unwrap_or_default()
}
