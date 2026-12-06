//! Report export in the browser: each file becomes a download.

use js_sys::{Array, Uint8Array};
use pd_ports::{BoxFuture, ExportFile, ReportExporter};
use wasm_bindgen::JsCast;
use web_sys::{Blob, BlobPropertyBag, HtmlAnchorElement, Url};

use crate::idb::{global, js_err};

/// Saves export files through the browser's download mechanism (a Blob
/// URL clicked from a temporary link), so they land wherever the user's
/// browser puts downloads. Holds no JavaScript objects (`Send + Sync`).
#[derive(Debug, Default, Clone, Copy)]
pub struct DownloadExporter;

fn download(file: &ExportFile) -> Result<(), String> {
    let window: web_sys::Window = global("window")?;
    let document = window.document().ok_or("this page has no document")?;
    let parts = Array::of1(&Uint8Array::from(&file.bytes[..]));
    let options = BlobPropertyBag::new();
    options.set_type(file.mime);
    let blob =
        Blob::new_with_u8_array_sequence_and_options(&parts, &options).map_err(|e| js_err(&e))?;
    let url = Url::create_object_url_with_blob(&blob).map_err(|e| js_err(&e))?;
    let link: HtmlAnchorElement = document
        .create_element("a")
        .map_err(|e| js_err(&e))?
        .dyn_into()
        .map_err(|_| "cannot create a link".to_owned())?;
    link.set_href(&url);
    link.set_download(&file.name);
    link.click();
    // The click has started the download; the URL can go.
    let _ = Url::revoke_object_url(&url);
    Ok(())
}

impl ReportExporter for DownloadExporter {
    fn export(&self, files: Vec<ExportFile>) -> BoxFuture<'_, Result<String, String>> {
        Box::pin(async move {
            for f in &files {
                download(f).map_err(|e| format!("cannot download {}: {e}", f.name))?;
            }
            Ok("your browser's downloads".to_owned())
        })
    }
}
