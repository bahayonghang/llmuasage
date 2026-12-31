//! An owned confirmation surface. Reads and admission both run off-thread.
use std::sync::Arc;

use gpui::{
    Context, Div, FocusHandle, KeyDownEvent, ScrollHandle, Window, div, prelude::*, px, rgb,
};
use llmusage::sync::SyncPreview;

use crate::{
    model::{LoadError, status::import_preview},
    workbench::{Chrome, Workbench, filters::action, live_status},
};

pub(super) enum Preview {
    Checking,
    Unverified,
    Ready(SyncPreview),
}

pub(super) struct Review {
    invoker: FocusHandle,
    back: FocusHandle,
    approve: FocusHandle,
    scroll: ScrollHandle,
    request: Arc<()>,
    preview: Preview,
    opening: bool,
}

impl Workbench {
    pub(super) fn review_sync(
        &mut self,
        invoker: FocusHandle,
        preview: Preview,
        cx: &mut Context<Self>,
    ) {
        if self.status.sync_busy() {
            return;
        }
        self.timer = None;
        self.hint = None;
        self.export.clear();
        let checking = matches!(preview, Preview::Checking);
        let request = Arc::new(());
        self.status.review = Some(Review {
            invoker,
            back: cx.focus_handle().tab_index(10).tab_stop(true),
            approve: cx.focus_handle().tab_index(11).tab_stop(true),
            scroll: ScrollHandle::new(),
            request: request.clone(),
            preview,
            opening: true,
        });
        cx.notify();
        // 准入核对失败时保留这次结果，等用户重试再读取，不自动重试。
        if !checking {
            return;
        }
        let paths = self.paths.clone();
        let read = cx.background_spawn(async move { import_preview(&paths) });
        cx.spawn(async move |this, cx| {
            let preview = read.await;
            let _ = this.update(cx, |view, cx| {
                if let Some(state) = &mut view.status.review
                    && Arc::ptr_eq(&state.request, &request)
                {
                    state.preview = match preview {
                        Ok(preview) => Preview::Ready(preview),
                        Err(_) => Preview::Unverified,
                    };
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(in crate::workbench) fn reviewing_sync(&self) -> bool {
        self.status.review.is_some()
    }

    pub(in crate::workbench) fn exit_sync_review(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(state) = self.status.review.take() {
            window.focus(&state.invoker, cx);
            self.schedule(cx);
            cx.notify();
        }
    }

    pub(in crate::workbench) fn sync_review(
        &mut self,
        chrome: Chrome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let state = self.status.review.as_mut().expect("active sync review");
        let sky = chrome.sky;
        let p = self.prefs;
        if state.opening {
            window.focus(&state.back, cx);
            state.opening = false;
        }
        let back = state.back.clone();
        let cancel = p.tr("返回", "Back");
        let scroll = state.scroll.clone();
        let gap = sky.metrics.gap(16.);
        let mut bar = div().flex().flex_wrap().items_center().gap(px(8.)).child(
            action("sync-back", cancel, 10, false, sky)
                .track_focus(&back)
                .min_w(px(45.))
                .min_h(px(45.))
                .accessibility_id("sync-back")
                .when(!sky.high_contrast, |el| {
                    el.active(move |s| s.bg(rgb(sky.rail)).text_color(rgb(sky.ink)).rounded(px(2.)))
                })
                .on_click(cx.listener(|view, _, window, cx| view.exit_sync_review(window, cx))),
        );
        let mut body = div()
            .id("sync-preview-body")
            .flex()
            .flex_col()
            .gap(gap)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&scroll);
        if self.status.task.phase == super::Phase::Failed(LoadError::Changed) {
            body = body.child(live_status("sync-changed", super::Phase::changed_notice(p)));
        }
        let label = |id: &'static str, text: String| {
            div()
                .id(id)
                .flex_shrink_0()
                .role(gpui::Role::Label)
                .aria_value(text.clone())
                .child(text)
        };
        body = body.child(label("sync-notice", p.tr(
            "报表筛选不再限制同步。只导入新用量，跳过旧口径来源并保留历史。统计刷新只读。",
            "Report filters no longer limit sync. Legacy sources are skipped and history stays intact. Refresh only reads statistics.").into()).text_color(rgb(sky.secondary)));
        match &state.preview {
            Preview::Checking => body = body.child(live_status("sync-reading",p.tr("正在核对范围…","Checking scope…"))),
            Preview::Unverified => body = body.child(live_status("sync-invalid",p.tr(
                "无法核对范围。请检查共享配置、目录和主机登记，返回后重试。",
                "Cannot verify scope. Check policy, paths and registrations, then go back and retry."))),
            Preview::Ready(preview) => {
                let section = |id: &'static str, title:&'static str, detail:String| {
                    div().flex().flex_col().gap(px(4.)).flex_shrink_0().child(sky.section(title)).child(label(id, detail))
                };
                if !preview.has_targets() {
                    body = body.child(live_status("sync-empty",p.tr("没有同步目标","No targets")))
                        .child(label("sync-remedy", p.tr("请在设置中启用本地来源或 SSH 主机。","Enable a local source or SSH host in Settings.").into()));
                } else {
                    let approval = state.request.clone();
                    bar = bar.child(sky.primary("sync-confirm",p.tr("开始同步","Start sync"), &state.approve)
                        .min_h(px(45.)).on_click(cx.listener(move |view,_,window,cx| {
                            let Some(current) = &view.status.review else {return};
                            if view.syncing() || !Arc::ptr_eq(&current.request,&approval) {return}
                            let Preview::Ready(preview) = &current.preview else {return};
                            let preview = preview.clone();
                            let invoker = current.invoker.clone();
                            view.exit_sync_review(window,cx);
                            view.start_import(preview,invoker,cx);
                        })));
                }
                let days = preview.recent_days().map_or_else(||p.tr("不限","All time").to_string(),
                    |n|if p.english {format!("Last {n} {}", p.unit(n as u64, "天", "day", "days"))} else {format!("最近 {n} 天")});
                let workers = preview.parallelism().map_or_else(||p.tr("自动","Automatic").to_owned(),|n|n.to_string());
                let scope = format!("{days} · UTC     {} {workers}",p.tr("并发","Concurrency"));
                let hosts = preview.hosts().collect::<Vec<_>>();
                let remotes = if hosts.is_empty() {p.tr("无","None").to_owned()} else {format!("{} · {}",
                    hosts.join(" · "),p.tr("各主机按水位导入，不限本地天数","Each host uses its watermark, independent of local days"))};
                let sources = preview.sources().map(|(source,count)| {
                    let name = source.as_str();
                    if count==0 { format!("{name} ({})",p.tr("自动","auto")) }
                    else {format!("{name} ({} {count})",p.unit(count as u64,"指定路径","path","paths"))}
                }).collect::<Vec<_>>();
                let local = if sources.is_empty() {p.tr("本地全部停用","All local sources disabled").to_owned()} else {sources.join(" · ")};
                body = body.child(section("sync-window", p.tr("本地时间范围与并发","Local window and workers"),scope))
                    .child(section("sync-locals", p.tr("本地来源","Local sources"),local))
                    .child(section("sync-hosts", p.tr("SSH 主机","SSH hosts"), remotes))
                    .child(section("sync-prices", p.tr("价格","Pricing"),if preview.online_pricing() {
                        p.tr("缓存过期时可能联网更新公开价格。","May fetch public prices online when the cache expires.")
                    } else {p.tr("不联网更新价格。","No online price updates.")}.to_owned()));
            }
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .bg(chrome.strip)
                    .px(gap)
                    .pt(sky.metrics.px(4.))
                    .pb(sky.metrics.px(8.))
                    .child(chrome.heading(p.tr("确认同步范围", "Review sync"))),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(gap)
                    .bg(chrome.content)
                    .border_t_1()
                    .border_color(rgb(sky.divider))
                    .p(gap)
                    .flex_1()
                    .min_h_0()
                    .child(body)
                    .child(bar.flex_shrink_0()),
            )
            .on_key_down(cx.listener(move |_, event: &KeyDownEvent, _, cx| {
                let mut offset = scroll.offset();
                let page = scroll.bounds().size.height;
                offset.y = match event.keystroke.key.as_str() {
                    "up" => offset.y + px(48.),
                    "down" => offset.y - px(48.),
                    "pageup" => offset.y + page,
                    "pagedown" => offset.y - page,
                    "home" => px(0.),
                    "end" => -scroll.max_offset().y,
                    _ => {
                        cx.propagate();
                        return;
                    }
                };
                scroll.set_offset(offset);
                cx.notify();
            }))
    }
}
