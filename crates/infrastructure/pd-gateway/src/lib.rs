//! The remote gateway: serves an [`ExecutionEnvironment`] to clients that
//! cannot start programs themselves (the web app), over WebSocket.
//!
//! The wire protocol lives in `pd-gateway-protocol`. One connection is one
//! terminal or one command run. This crate adds the transport and the
//! security boundary:
//!
//! - **Origin**: the WebSocket handshake is refused (HTTP 403) unless its
//!   `Origin` is on the allow list, so another web page cannot drive the
//!   gateway from the user's browser (cross-site WebSocket hijacking).
//! - **Token**: the first message must carry the secret ([`Token`],
//!   compared in constant time) within [`HANDSHAKE_TIMEOUT`] of connecting,
//!   TLS and WebSocket handshakes included. The web client keeps the token
//!   in the URL fragment, which browsers never send to a server.
//! - **TLS**: optional, and required to listen beyond loopback
//!   ([`check_exposure`]).
//! - **Bounds**: [`Config::max_connections`]; messages of at most
//!   `MAX_MESSAGE`; terminal output paced by the client's acknowledgements;
//!   queued input capped ([`terminal::MAX_QUEUED_INPUT`]); run limits from
//!   the protocol. A terminal's program is ended when its connection
//!   closes, and a run is cancelled.
//!
//! [`ExecutionEnvironment`]: pd_ports::ExecutionEnvironment

#![forbid(unsafe_code)]

mod config;
mod run;
mod server;
pub mod terminal;

pub use config::{
    Config, MAX_CONNECTIONS, MAX_TOKEN, MIN_TOKEN, Token, check_exposure, origin_allowed,
    tls_acceptor,
};
pub use server::{HANDSHAKE_TIMEOUT, serve};
