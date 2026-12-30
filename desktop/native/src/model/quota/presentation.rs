use std::{sync::mpsc, time::Duration};

use async_channel::Sender;
use llmusage::{
    AppPaths,
    subscription::{QuotaAccess, QuotaFetchOutcome},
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
        let reveal = reveal.filter(|_| self.access == data.access);
        if reveal.is_none() {
            data.restrict_to(self.access);
        }
        Some(Frame { data, reveal })
    }
}
