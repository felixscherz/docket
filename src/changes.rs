//! A signal that something the web UI shows may have changed.
//! Senders call `notify`; each web page listening gets a tick and fetches again.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use tokio::sync::broadcast;

static COUNT: AtomicU64 = AtomicU64::new(0);

fn tx() -> &'static broadcast::Sender<u64> {
    static TX: OnceLock<broadcast::Sender<u64>> = OnceLock::new();
    TX.get_or_init(|| broadcast::channel(64).0)
}

pub fn notify() {
    let n = COUNT.fetch_add(1, Ordering::SeqCst) + 1;
    let _ = tx().send(n);
}

pub fn subscribe() -> broadcast::Receiver<u64> {
    tx().subscribe()
}
