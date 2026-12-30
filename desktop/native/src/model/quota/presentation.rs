use std::{sync::mpsc, time::Duration};

use async_channel::Sender;
use llmusage::{
    AppPaths,
    subscription::{PROVIDER_NAMES, QuotaAccess, QuotaFetchOutcome},
};

pub(crate) struct Offer {
    access: QuotaAccess,
    accept: mpsc::SyncSender<()>,
}

pub(crate) struct Frame {
    pub data: QuotaFetchOutcome,
    pub reveal: Option<usize>,
}

impl Offer {
    pub(crate) fn publish(paths: &AppPaths, send: Sender<Self>) {
        // 写锁忙时直接关闭本轮通道，等 UI 腾出后再申请，不能占住后台线程等写锁。
        let (accept, receipt) = mpsc::sync_channel(1);
        QuotaAccess::try_present_at(paths, move |access| {
            if send.try_send(Self { access, accept }).is_ok() {
                let _ = receipt.recv_timeout(Duration::from_millis(8));
            }
            // 回执必须在共享锁释放之前失效，不能把授权快照当成永久许可。
            drop(receipt);
        });
    }

    pub(crate) fn present(
        self,
        queued: &mut Option<QuotaFetchOutcome>,
        reveal: Option<usize>,
    ) -> Option<Frame> {
        // GPUI 回调可能比另一个客户端的保存更晚执行。过期则保留候选供复核，
        // 不交给控件树，也不重新查询服务商。
        self.accept.try_send(()).ok()?;
        let mut data = queued.take()?;
        // 策略未变也可能跨过缓存时限。先记住原服务商及其行序，不能把旧索引
        // 用到过滤后的列表上；同一服务商的多条旧缓存记录也不能互相代替。
        let rows = &data.outcome.report.outputs;
        let target = reveal.filter(|_| self.access == data.access).and_then(|i| {
            let selected = rows.get(i)?;
            let provider = PROVIDER_NAMES
                .into_iter()
                .find(|name| *name == selected.provider)?;
            let ordinal = rows[..i]
                .iter()
                .filter(|row| row.provider == provider)
                .count();
            Some((provider, ordinal))
        });
        data.restrict_to(self.access);
        let reveal = target.and_then(|(provider, ordinal)| {
            data.outcome
                .report
                .outputs
                .iter()
                .enumerate()
                .filter(|(_, row)| row.provider == provider)
                .nth(ordinal)
                .map(|(i, _)| i)
        });
        Some(Frame { data, reveal })
    }
}
