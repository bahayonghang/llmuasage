use std::{sync::Mutex, time::Duration};

use llmusage::subscription::{FetchContext, QuotaFetchOutcome, fetch_all_with_presentation};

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
        // Grok can issue two sequential requests; the other providers run
        // concurrently. Let their own timeouts return per-provider diagnostics.
        const DEADLINE: Duration = Duration::from_secs(20);
        // One desktop profile per process. Even if a previous visit was
        // cancelled during cache I/O, its write cannot overtake the next one.
        static FETCH: Mutex<()> = Mutex::new(());
        self.workers.run(cancel, DEADLINE, move |task| {
            let _exclusive = FETCH.lock().map_err(|_| LoadError::Failed)?;
            task.check()?;
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?
                .block_on(async {
                    tokio::select! {
                        report = fetch_all_with_presentation(&context, manual) => Ok(report),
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
