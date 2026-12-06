//! Ports for handing a health report to the user: the clipboard and a file
//! export. The report itself is built (and redacted) by the application
//! layer; these adapters only move finished text.

use crate::storage::BoxFuture;

/// Puts text on the system clipboard.
pub trait Clipboard: Send + Sync {
    /// Copies `text`. Resolves to an error when the platform refused or has
    /// no clipboard, so the app never claims a copy that did not happen.
    fn copy_text(&self, text: String) -> BoxFuture<'_, Result<(), String>>;
}

/// One file of an export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportFile {
    /// File name only, no directories (for example `health-….txt`).
    pub name: String,
    /// MIME type, used where the platform asks for one (web downloads).
    pub mime: &'static str,
    pub bytes: Vec<u8>,
}

/// Saves report files where the user can reach them.
pub trait ReportExporter: Send + Sync {
    /// Saves every file and returns a user-facing description of where they
    /// went (a folder path, or "your browser's downloads").
    fn export(&self, files: Vec<ExportFile>) -> BoxFuture<'_, Result<String, String>>;
}
