pub(crate) mod presentation;

use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

use llmusage::subscription::{FetchContext, QuotaFetchOutcome, fetch_all_cancellable};

use super::{Cancel, LoadError, Reader};

impl Reader {
    /// Quota is independent of the statistics DB, but uses the same worker
    /// permits. Only an explicit visit or refresh supplies a fetch context.
    pub(crate) fn quota(
        &self,
        context: FetchContext,
        manual: bool,
        cancel: &Cancel,
    ) -> Result<QuotaFetchOutcome, LoadError> {
        // Allow two sequential Grok requests, not two more per credential.
        // Start before permit acquisition and leave time to publish the cache
        // and return the partial report before the worker itself times out.
        const WORKER_TIMEOUT: Duration = Duration::from_secs(20);
        let provider_budget = context
            .timeout
            .saturating_mul(2)
            .min(WORKER_TIMEOUT - Duration::from_secs(2));
        let deadline = Instant::now() + provider_budget;
        // One desktop profile per process. Even if a previous visit was
        // cancelled during cache I/O, its write cannot overtake the next one.
        static FETCH: Mutex<()> = Mutex::new(());
        self.workers.run(cancel, WORKER_TIMEOUT, move |task| {
            let _exclusive = FETCH.lock().map_err(|_| LoadError::Failed)?;
            task.check()?;
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?
                .block_on(async {
                    // The timer wakes a stalled request. If a response arrives
                    // first, check cancellation before it can update the cache.
                    let mut fetch = std::pin::pin!(fetch_all_cancellable(
                        &context,
                        manual,
                        Some(deadline),
                        || task.check().is_err()
                    ));
                    let checked = std::future::poll_fn(|cx| {
                        task.check()?;
                        fetch.as_mut().poll(cx).map(Ok)
                    });
                    tokio::select! {
                        report = checked => report,
                        error = async {
                            loop {
                                tokio::time::sleep(Duration::from_millis(25)).await;
                                if let Err(error) = task.check() {
                                    break error;
                                }
                            }
                        } => Err(error),
                    }
                })
        })
    }
}

#[cfg(test)]
mod tests;
