//! Minimal promise-based helpers over IndexedDB's event API.

use js_sys::{Object, Promise, Reflect};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    DomException, IdbDatabase, IdbFactory, IdbOpenDbRequest, IdbRequest, IdbTransaction,
    IdbVersionChangeEvent,
};

pub(crate) const DB_NAME: &str = "pocketdev";
const DB_VERSION: u32 = 1;
pub(crate) const KV_STORE: &str = "kv";
pub(crate) const KEY_STORE: &str = "keys";

/// A readable message for a JavaScript error value (never contains data).
pub(crate) fn js_err(v: &JsValue) -> String {
    if let Some(d) = v.dyn_ref::<DomException>() {
        return format!("{}: {}", d.name(), d.message());
    }
    if let Some(e) = v.dyn_ref::<js_sys::Error>() {
        return String::from(e.message());
    }
    v.as_string()
        .unwrap_or_else(|| "unknown JavaScript error".to_owned())
}

/// `globalThis.<name>`, which works in windows and in workers.
pub(crate) fn global<T: JsCast>(name: &str) -> Result<T, String> {
    Reflect::get(&js_sys::global(), &JsValue::from_str(name))
        .ok()
        .and_then(|v| v.dyn_into::<T>().ok())
        .ok_or_else(|| format!("{name} is not available in this browser"))
}

/// Resolves with `request.result` on success, rejects with its error.
pub(crate) fn request(req: &IdbRequest) -> JsFuture {
    let promise = Promise::new(&mut |resolve, reject| {
        let on_success = req.clone();
        let on_error = req.clone();
        let ok = Closure::once_into_js(move |_: web_sys::Event| {
            let _ = resolve.call1(
                &JsValue::UNDEFINED,
                &on_success.result().unwrap_or(JsValue::UNDEFINED),
            );
        });
        let err = Closure::once_into_js(move |_: web_sys::Event| {
            let e = on_error.error().ok().flatten().map_or_else(
                || JsValue::from_str("IndexedDB request failed"),
                JsValue::from,
            );
            let _ = reject.call1(&JsValue::UNDEFINED, &e);
        });
        req.set_onsuccess(Some(ok.unchecked_ref()));
        req.set_onerror(Some(err.unchecked_ref()));
    });
    JsFuture::from(promise)
}

/// Resolves when `tx` commits (its writes are durable), rejects on error or
/// abort. Create it *before* issuing the transaction's requests.
pub(crate) fn committed(tx: &IdbTransaction) -> JsFuture {
    let promise = Promise::new(&mut |resolve, reject| {
        let reject_abort = reject.clone();
        let ok = Closure::once_into_js(move |_: web_sys::Event| {
            let _ = resolve.call0(&JsValue::UNDEFINED);
        });
        let err = Closure::once_into_js(move |_: web_sys::Event| {
            let _ = reject.call1(
                &JsValue::UNDEFINED,
                &JsValue::from_str("IndexedDB transaction failed"),
            );
        });
        let abort = Closure::once_into_js(move |_: web_sys::Event| {
            let _ = reject_abort.call1(
                &JsValue::UNDEFINED,
                &JsValue::from_str("IndexedDB transaction aborted"),
            );
        });
        tx.set_oncomplete(Some(ok.unchecked_ref()));
        tx.set_onerror(Some(err.unchecked_ref()));
        tx.set_onabort(Some(abort.unchecked_ref()));
    });
    JsFuture::from(promise)
}

/// Opens (creating or upgrading) the app database.
pub(crate) async fn open() -> Result<IdbDatabase, String> {
    let factory: IdbFactory = global("indexedDB")?;
    let req: IdbOpenDbRequest = factory
        .open_with_u32(DB_NAME, DB_VERSION)
        .map_err(|e| js_err(&e))?;
    // Schema v1. Later versions add steps keyed on `event.oldVersion`.
    let upgrade =
        Closure::<dyn FnMut(IdbVersionChangeEvent)>::new(move |e: IdbVersionChangeEvent| {
            let Some(db) = e
                .target()
                .and_then(|t| t.dyn_into::<IdbOpenDbRequest>().ok())
                .and_then(|r| r.result().ok())
                .and_then(|r| r.dyn_into::<IdbDatabase>().ok())
            else {
                return;
            };
            let names = db.object_store_names();
            for store in [KV_STORE, KEY_STORE] {
                if !names.contains(store) {
                    let _ = db.create_object_store(store);
                }
            }
        });
    req.set_onupgradeneeded(Some(upgrade.as_ref().unchecked_ref()));
    let result = request(&req).await;
    req.set_onupgradeneeded(None);
    drop(upgrade);
    result
        .map_err(|e| js_err(&e))?
        .dyn_into::<IdbDatabase>()
        .map_err(|_| "IndexedDB returned no database".to_owned())
}

/// A plain JS object with the given properties.
pub(crate) fn object(props: &[(&str, &JsValue)]) -> Object {
    let o = Object::new();
    for (k, v) in props {
        let _ = Reflect::set(&o, &JsValue::from_str(k), v);
    }
    o
}
