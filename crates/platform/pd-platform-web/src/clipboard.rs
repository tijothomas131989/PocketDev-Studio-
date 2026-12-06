//! The browser clipboard (`navigator.clipboard.writeText`).

use pd_ports::{BoxFuture, Clipboard};
use wasm_bindgen_futures::JsFuture;

use crate::idb::{global, js_err};

/// Copies through the asynchronous Clipboard API. The browser may refuse
/// (no secure context, no user activation, permission denied); the refusal
/// is returned, so the app reports it instead of claiming a copy.
#[derive(Debug, Default, Clone, Copy)]
pub struct WebClipboard;

impl Clipboard for WebClipboard {
    fn copy_text(&self, text: String) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let navigator: web_sys::Navigator = global("navigator")?;
            let promise = navigator.clipboard().write_text(&text);
            JsFuture::from(promise)
                .await
                .map(drop)
                .map_err(|e| format!("the browser refused: {}", js_err(&e)))
        })
    }
}
