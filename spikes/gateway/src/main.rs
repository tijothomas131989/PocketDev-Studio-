//! Spike S1.3 gateway.
//!
//! ```sh
//! cargo run -p pd-spike-gateway -- [--bind 127.0.0.1:7681] \
//!     [--allow-origin http://127.0.0.1:8080]... [--shell /bin/bash]
//! ```
//!
//! Prints the session token once. Open the web client with the token in the
//! URL fragment: `http://127.0.0.1:8080/#token=<token>`.

use std::sync::Arc;

use pd_spike_gateway::{Config, Token, serve};

fn default_shell() -> String {
    if cfg!(windows) {
        "cmd.exe".into()
    } else {
        std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into())
    }
}

fn parse_args() -> Result<Config, String> {
    let mut bind = "127.0.0.1:7681".to_owned();
    let mut origins = Vec::new();
    let mut shell = default_shell();
    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        let mut value = || args.next().ok_or(format!("{flag} needs a value"));
        match flag.as_str() {
            "--bind" => bind = value()?,
            "--allow-origin" => origins.push(value()?),
            "--shell" => shell = value()?,
            other => return Err(format!("unknown argument {other}")),
        }
    }
    if origins.is_empty() {
        origins.push("http://127.0.0.1:8080".into());
    }
    let bind = bind.parse().map_err(|e| format!("--bind {bind}: {e}"))?;
    Ok(Config {
        bind,
        allowed_origins: origins,
        shell,
        token: Token::generate()?,
    })
}

// A command-line tool: it talks to its operator on stdout/stderr.
#[allow(clippy::print_stdout, clippy::print_stderr)]
fn main() {
    let result = parse_args().and_then(|config| {
        let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
        runtime.block_on(async move {
            let listener = tokio::net::TcpListener::bind(config.bind)
                .await
                .map_err(|e| format!("cannot listen on {}: {e}", config.bind))?;
            println!("gateway: listening on ws://{}", config.bind);
            println!("gateway: allowed origins: {:?}", config.allowed_origins);
            println!("gateway: token (shown once): {}", config.token.reveal());
            serve(listener, Arc::new(config)).await
        })
    });
    if let Err(e) = result {
        eprintln!("gateway: {e}");
        std::process::exit(1);
    }
}
