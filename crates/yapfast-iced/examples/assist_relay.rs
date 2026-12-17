//! Optional loopback-only rendezvous for two YapFast windows. No Discord credentials.
#[cfg(windows)]
#[path = "../src/call/assistance/relay.rs"]
mod relay;
#[cfg(windows)]
fn main() -> anyhow::Result<()> {
    tokio::runtime::Runtime::new()?.block_on(relay::run())
}
#[cfg(not(windows))]
fn main() {
    eprintln!("Windows only");
}
