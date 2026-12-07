//! Installs one artifact from the command line, printing each phase. For
//! checking the engine against real servers.
//!
//! ```text
//! cargo run -p pd-installer --example install -- \
//!     ROOT ID URL SHA256 SIZE tar.gz|tar|file:NAME [STRIP]
//! ```
#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::sync::Arc;

use pd_install::{ArchiveFormat, Artifact, EnvId, InstallRequest, Limits, Phase, Sha256};
use pd_installer::LocalInstaller;
use pd_ports::CancellationToken;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let [root, id, url, sha, size, format, rest @ ..] = &a[..] else {
        return Err("usage: ROOT ID URL SHA256 SIZE tar.gz|tar|file:NAME [STRIP]".into());
    };
    let format = match format.as_str() {
        "tar.gz" => ArchiveFormat::TarGz,
        "tar" => ArchiveFormat::Tar,
        f => ArchiveFormat::File {
            name: f.strip_prefix("file:").ok_or("unknown format")?.to_owned(),
        },
    };
    let request = InstallRequest {
        id: EnvId::new(id)?,
        name: id.clone(),
        version: "cli".into(),
        artifact: Artifact {
            url: url.clone(),
            sha256: Sha256::from_hex(sha)?,
            size: Some(size.parse()?),
            format,
            strip_components: rest.first().map_or(Ok(0), |s| s.parse())?,
        },
        limits: Limits::default(),
        files: Vec::new(),
    };
    let installer = LocalInstaller::new(root);
    let sink = Arc::new(|p: &Phase| match p {
        Phase::Downloading {
            received,
            total,
            resumed_from,
        } => {
            println!("downloading {received}/{total:?} (resumed from {resumed_from})");
        }
        p => println!("{p:?}"),
    });
    let done = installer.install_blocking(&request, sink, &CancellationToken::new())?;
    println!("{done:?}");
    Ok(())
}
