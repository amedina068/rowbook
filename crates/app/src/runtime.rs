//! The database drivers need Tokio, and GPUI has its own executor. This module connects them.

use std::{future::Future, sync::LazyLock};

use tokio::runtime::Runtime;

static RUNTIME: LazyLock<Runtime> =
    LazyLock::new(|| Runtime::new().expect("the system can start the Tokio threads"));

/// Runs a future on Tokio. The work continues if the caller drops the result, so a commit
/// cannot stop in the middle.
pub fn run<T: Send + 'static>(
    future: impl Future<Output = T> + Send + 'static,
) -> impl Future<Output = T> {
    let task = RUNTIME.spawn(future);
    async move { task.await.expect("the database task does not panic") }
}

pub fn run_blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> impl Future<Output = T> {
    let task = RUNTIME.spawn_blocking(work);
    async move { task.await.expect("the background task does not panic") }
}
