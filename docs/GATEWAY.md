# The remote gateway (`pd-gateway`)

Browsers cannot start programs, so the web app runs its terminals and commands on a
machine you control, through `pd-gateway`. The desktop and Android apps do not need it:
they have their own shell.

## Start it

```sh
cargo build --release -p pocketdev-gateway
./target/release/pd-gateway --allow-origin https://pocketdev.example
```

It prints where it listens and, once, a fragment to open the web app with:

```text
pd-gateway: listening on ws://127.0.0.1:7681
pd-gateway: open the web app with this fragment (shown once):
  #token=3f9c…&gw=ws://127.0.0.1:7681
```

Open `https://pocketdev.example/#token=3f9c…&gw=ws://127.0.0.1:7681`. The app reads the
fragment and removes it from the address bar. Browsers never send a fragment to a
server, so the token does not reach the web app's host.

| Option | Meaning |
|---|---|
| `--bind ADDR` | Where to listen. The default is `127.0.0.1:7681`. |
| `--allow-origin URL` | The web app's origin, exactly (`scheme://host[:port]`). You can repeat it. The default is `http://127.0.0.1:8080`. |
| `--shell PROGRAM` | The shell that terminals run. The default is `$SHELL` (`%COMSPEC%` on Windows). |
| `--token-file FILE` | Reads the token from a file, so it stays the same across restarts. A token is 32 to 256 letters, digits or `-_.~`. Keep the file private (`chmod 600`). |
| `--tls-cert FILE`, `--tls-key FILE` | A PEM certificate chain and its key. With these the gateway serves `wss://`. |
| `--max-connections N` | How many terminals and runs may be open at once. The default is 12. |

## Security

- **Origin.** The WebSocket handshake is refused (HTTP 403) unless its `Origin` is on the
  list. Another website therefore cannot use your browser to drive the gateway.
- **Token.** The client must send the token first, within 10 seconds of connecting. The
  gateway compares it in constant time. A wrong token closes the connection (code 1008).
- **TLS.** You can listen on loopback without TLS. **Any other address needs
  `--tls-cert` and `--tls-key`**, and the gateway refuses to start without them. Without
  TLS, the token and every keystroke would cross the network in the clear.
- **Limits:**
  - messages of at most 1 MiB;
  - terminal output paced by the client's acknowledgements (256 KiB in flight);
  - at most 1 MiB of input queued for a program that is not reading;
  - a command run: at most 1 MiB of input, 8 MiB of output per stream, one hour.
- **Lifetime.** Closing a terminal's connection ends its program. Closing a run's
  connection cancels the run.
- **Whoever has the token can run anything as the user running the gateway.** Run it as
  an account that has only what you want to work on.

## Protocol

Version 1 is defined in `crates/application/pd-gateway-protocol`. Each WebSocket carries
one terminal or one command run:

1. The client sends `hello` (version and token).
2. The server answers `welcome` (environment name and capabilities).
3. The client sends `open_terminal` or `run`.

The data then flows as follows:

- **Terminal:** bytes travel in binary frames both ways. The client sends `resize` and
  `ack`. The server sends `exit` with the code, then closes.
- **Run:** the client sends any standard input as binary frames. The server sends
  output as binary frames tagged `1` (stdout) or `2` (stderr). It ends with `result` or
  `error`, and the client may send `cancel`.
