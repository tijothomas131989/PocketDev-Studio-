//! PocketDev Studio — web composition root.
//!
//! Compiled to WebAssembly and started by `static/index.html`. Slint renders
//! into the `<canvas id="canvas">` element with WebGL. Terminal and toolchain
//! features reach a remote runner (see the capability matrix); the browser
//! sandbox never runs processes.

/// Wires adapters, shows the window and starts the browser event loop.
#[cfg(target_arch = "wasm32")]
pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    use std::sync::Arc;

    use pd_app::{AppController, AppPorts};
    use pd_observability::ObservabilityConfig;
    use pd_ports::Clock;
    use pd_runtime_exec::{SystemClock, WasmExecutor};
    use slint::ComponentHandle as _;

    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let logs = pd_observability::init(ObservabilityConfig::default(), Arc::clone(&clock))?;
    let executor = Arc::new(WasmExecutor::new());

    let (window, _controller) = pd_ui_slint::launch(|sink| {
        AppController::new(AppPorts {
            executor,
            clock,
            logs,
            sink,
            // Known answers only: a timed Argon2id run would block the
            // browser's single (UI) thread. Storage is IndexedDB encrypted
            // under a non-extractable WebCrypto key.
            probes: vec![
                Arc::new(pd_crypto::KnownAnswerProbe),
                Arc::new(pd_platform_web::WebStorageProbe),
            ],
        })
    })?;
    window.run()?;
    Ok(())
}

/// Called automatically by the wasm-bindgen glue once the module loads.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() -> Result<(), wasm_bindgen::JsValue> {
    run().map_err(|e| wasm_bindgen::JsValue::from_str(&e.to_string()))
}
