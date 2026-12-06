//! PocketDev Studio — web composition root.
//!
//! Compiled to WebAssembly and started by `static/index.html`. Slint renders
//! into the `<canvas id="canvas">` element with WebGL. Terminal and toolchain
//! features reach a remote runner (see the capability matrix); the browser
//! sandbox never runs processes.

use slint::ComponentHandle as _;

/// Creates the shell window and starts the browser event loop.
pub fn run() -> Result<(), slint::PlatformError> {
    pd_ui_slint::launch()?.run()
}

/// Called automatically by the wasm-bindgen glue once the module loads.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() -> Result<(), wasm_bindgen::JsValue> {
    run().map_err(|e| wasm_bindgen::JsValue::from_str(&e.to_string()))
}
