# tiny_http (vendored)

tiny_http 0.12.0, with `ssl-rustls` built on rustls 0.23.44 instead of rustls 0.20.

rustls 0.20 is RUSTSEC-2024-0336: `complete_io` can loop forever when a client sends `close_notify` during the handshake. 0.20 will not be patched. The phone's https listener (port 47824) is the only caller, and it still uses `Server::https`.

`src/ssl/rustls.rs` and `Cargo.toml` are the only edits. Everything else matches the 0.12.0 crates.io crate.
