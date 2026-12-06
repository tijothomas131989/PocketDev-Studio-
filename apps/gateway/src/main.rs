//! PocketDev Studio's remote gateway: gives the web app this machine's
//! shell and programs.
//!
//! ```sh
//! pd-gateway [--bind 127.0.0.1:7681] [--allow-origin http://127.0.0.1:8080]...
//!            [--shell /bin/bash] [--token-file FILE]
//!            [--tls-cert cert.pem --tls-key key.pem]
//! ```
//!
//! Without `--token-file` a fresh token is generated and shown once. Open
//! the web app with it in the address's fragment:
//! `https://app.example/#token=<token>&gw=wss://this-machine:7681`.
//! Listening beyond this machine needs TLS.

use std::net::SocketAddr;
use std::sync::Arc;

use pd_exec::LocalEnvironment;
use pd_gateway::{Config, Token, check_exposure, serve, tls_acceptor};
use pd_observability::ObservabilityConfig;
use pd_ports::Clock;
use pd_pty::NativePty;
use pd_runtime_exec::SystemClock;

const USAGE: &str = "\
pd-gateway: serve this machine's shell and programs to PocketDev Studio on the web

  --bind ADDR          where to listen (default 127.0.0.1:7681)
  --allow-origin URL   the web app's origin, exactly (repeatable;
                       default http://127.0.0.1:8080)
  --shell PROGRAM      the terminals' shell (default: $SHELL)
  --token-file FILE    read the token from FILE (32-256 of A-Z a-z 0-9 -_.~)
                       instead of generating one per start
  --tls-cert FILE      PEM certificate chain; with --tls-key, serve wss://
  --tls-key FILE       PEM private key
  --max-connections N  terminals and runs at once (default 12)
";

struct Args {
    bind: SocketAddr,
    origins: Vec<String>,
    shell: Option<String>,
    token_file: Option<String>,
    tls: Option<(String, String)>,
    max_connections: usize,
}

fn parse_args() -> Result<Option<Args>, String> {
    let mut bind = "127.0.0.1:7681".to_owned();
    let mut origins = Vec::new();
    let mut shell = None;
    let mut token_file = None;
    let (mut cert, mut key) = (None, None);
    let mut max_connections = pd_gateway::MAX_CONNECTIONS;
    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        let mut value = || args.next().ok_or(format!("{flag} needs a value"));
        match flag.as_str() {
            "--bind" => bind = value()?,
            "--allow-origin" => origins.push(value()?),
            "--shell" => shell = Some(value()?),
            "--token-file" => token_file = Some(value()?),
            "--tls-cert" => cert = Some(value()?),
            "--tls-key" => key = Some(value()?),
            "--max-connections" => {
                max_connections = value()?
                    .parse()
                    .ok()
                    .filter(|n| (1..=64).contains(n))
                    .ok_or("--max-connections takes 1 to 64")?;
            }
            "-h" | "--help" => return Ok(None),
            other => return Err(format!("unknown argument {other} (try --help)")),
        }
    }
    if origins.is_empty() {
        origins.push("http://127.0.0.1:8080".into());
    }
    let tls = match (cert, key) {
        (Some(c), Some(k)) => Some((c, k)),
        (None, None) => None,
        _ => return Err("--tls-cert and --tls-key go together".into()),
    };
    Ok(Some(Args {
        bind: bind.parse().map_err(|e| format!("--bind {bind}: {e}"))?,
        origins,
        shell,
        token_file,
        tls,
        max_connections,
    }))
}

fn read(path: &str) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("{path}: {e}"))
}

/// The operator's view; also what the log records (without the token).
// A command-line tool talks to its operator on stdout.
#[allow(clippy::print_stdout)]
fn run(args: Args) -> Result<(), String> {
    check_exposure(args.bind, args.tls.is_some())?;
    let (token, generated) = match &args.token_file {
        Some(path) => (
            Token::from_secret(&String::from_utf8_lossy(&read(path)?))
                .map_err(|e| format!("{path}: {e}"))?,
            false,
        ),
        None => (Token::generate()?, true),
    };
    let mut config = Config::new(token, args.origins);
    config.max_connections = args.max_connections;
    if let Some((cert, key)) = &args.tls {
        config.tls = Some(tls_acceptor(&read(cert)?, &read(key)?)?);
    }
    let env = Arc::new(LocalEnvironment::new(NativePty {
        shell: args.shell,
        home: None,
    }));
    let scheme = if config.tls.is_some() { "wss" } else { "ws" };

    let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
    runtime.block_on(async move {
        let listener = tokio::net::TcpListener::bind(args.bind)
            .await
            .map_err(|e| format!("cannot listen on {}: {e}", args.bind))?;
        let at = listener.local_addr().map_err(|e| e.to_string())?;
        tracing::info!(
            target: "pd::gateway",
            "listening on {scheme}://{at}; origins {:?}; up to {} connections",
            config.allowed_origins,
            config.max_connections
        );
        println!("pd-gateway: listening on {scheme}://{at}");
        println!(
            "pd-gateway: allowed origins: {}",
            config.allowed_origins.join(", ")
        );
        if generated {
            println!(
                "pd-gateway: open the web app with this fragment (shown once):\n  \
                 #token={}&gw={scheme}://{at}",
                config.token.reveal()
            );
        }
        serve(listener, Arc::new(config), env).await;
        Ok(())
    })
}

#[allow(clippy::print_stdout, clippy::print_stderr)]
fn main() {
    let result = match parse_args() {
        Ok(Some(args)) => {
            let clock: Arc<dyn Clock> = Arc::new(SystemClock);
            if let Err(e) = pd_observability::init(ObservabilityConfig::default(), clock) {
                eprintln!("pd-gateway: logging unavailable: {e}");
            }
            run(args)
        }
        Ok(None) => {
            print!("{USAGE}");
            Ok(())
        }
        Err(e) => Err(e),
    };
    if let Err(e) = result {
        eprintln!("pd-gateway: {e}");
        std::process::exit(2);
    }
}
