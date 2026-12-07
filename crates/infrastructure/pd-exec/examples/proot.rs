//! Runs one command in a root file system through the system's proot:
//!
//!     cargo run -p pd-exec --example proot -- ROOTFS PROGRAM [ARGS…]
//!
//! For trying a real distribution (Stage 4's evidence used Ubuntu 24.04
//! base, installed with `pd-installer`'s example).
#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::future::Future;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};
use std::time::Duration;

use pd_exec::{ProotConfig, ProotEnvironment, ProotFeatures, ProotGuest};
use pd_ports::{CancellationToken, CommandSpec, ExecutionEnvironment};

struct Unpark(std::thread::Thread);

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

fn block_on<F: Future>(fut: F) -> F::Output {
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut fut = std::pin::pin!(fut);
    loop {
        if let Poll::Ready(v) = fut.as_mut().poll(&mut cx) {
            return v;
        }
        std::thread::park_timeout(Duration::from_millis(50));
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [rootfs, program, rest @ ..] = &args[..] else {
        return Err("usage: ROOTFS PROGRAM [ARGS…]".into());
    };
    let proot = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|d| d.join("proot"))
        .find(|p| p.is_file())
        .ok_or("proot is not on PATH")?;
    let config = ProotConfig {
        program: proot,
        loader: None,
        loader32: None,
        library_dir: None,
        tmp_dir: std::env::temp_dir().join("pd-proot-example"),
        features: ProotFeatures::default(),
    }
    .detect_features()?;
    let env = ProotEnvironment::new(
        config,
        ProotGuest {
            id: "example".into(),
            name: "Example".into(),
            rootfs: rootfs.into(),
            binds: ProotGuest::standard_binds(),
        },
    )?;
    let rest: Vec<&str> = rest.iter().map(String::as_str).collect();
    let out = block_on(env.run(CommandSpec::new(program, &rest), CancellationToken::new()))?;
    print!("{}", String::from_utf8_lossy(&out.stdout));
    eprint!("{}", String::from_utf8_lossy(&out.stderr));
    eprintln!("[exit {:?} after {:?}]", out.code, out.elapsed);
    Ok(())
}
