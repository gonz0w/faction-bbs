#![cfg(feature = "network-mail")]

use faction_client::mail_watch::{StartRequest, WatchController};

// StartRequest must contain only owned, thread-safe input. Native objects,
// borrowed console state and sessions cannot enter the worker through this API.
#[test]
fn worker_request_is_owned_and_thread_safe() {
    fn owned<T: Send + 'static>() {}
    owned::<StartRequest>();
    owned::<WatchController>();
}
