"""Checked Rust insertion sites for #98. No runtime data appears in event names."""


def _rendered(patch):
    # Synthetic fixtures only. Keep row order and a stable checksum, never the raw key.
    anchor = "let appearance = platform::appearance(window, prefs.light);"
    patch(
        "workbench.rs",
        anchor,
        anchor + """
        let spec97_page = match self.page {
            Page::Overview => 1, Page::Records => 2, Page::Sessions => 3,
            Page::Behavior => 4, Page::Usage => 5, Page::Status => 6, Page::Quota => 7,
        };
        gpui::spec97::metric("surface.render", spec97_page, self.editor.is_some() as i64,
            self.syncing() as i64, self.pending.is_some() as i64);""",
        "surface.render",
    )
    anchor = "let search = input.to_lowercase();"
    patch(
        "workbench/filters.rs",
        anchor,
        anchor + """
        gpui::spec97::metric("picker.render", input.len() as i64, options.is_some() as i64, 0, 0);""",
        "picker.render",
    )
    anchor = "for (index, row) in page.rows.iter().enumerate() {"
    patch(
        "workbench/records/view.rs",
        anchor,
        anchor + """
            let key = row.event_key.as_bytes();
            let id = key.iter().fold(0xcbf29ce484222325u64, |h, b|
                (h ^ u64::from(*b)).wrapping_mul(0x100000001b3));
            gpui::spec97::metric("records.row.render", index as i64, key.len() as i64,
                id as i64, page.rows.len() as i64);""",
        "records.row.render",
    )


def instrument(patch):
    _rendered(patch)
    anchor = "if report.outputs.is_empty() && report.diagnostics.is_empty() {"
    patch(
        "workbench/quota.rs",
        anchor,
        anchor + ' gpui::spec97::mark("quota.offline.render");',
        "quota.offline.render",
    )

    def span(file, expression, label, *, alternative=None, condition=None):
        labels = [label]
        selector = f'"{label}"'
        if alternative:
            labels.append(alternative)
            selector = f'if {condition} {{ "{label}" }} else {{ "{alternative}" }}'
        measured = (
            f"{{ let _spec97_span = gpui::spec97::span({selector}); {expression} }}"
        )
        patch(file, expression, measured, *labels)

    span(
        "model/sessions.rs",
        """db.ranked_sessions(&TopSessionsQuery {
                filter,
                sort,
                limit: 10,
            })""",
        "query.sessions.duration",
        alternative="query.sessions.other",
        condition="sort == TopSessionsSort::Duration",
    )
    span(
        "model.rs",
        "lock.fenced_store().bootstrap()",
        "migration.bootstrap",
        alternative="bootstrap.existing",
        condition="_probe.is_none()",
    )
    span("model.rs", "dashboard.statistics_summary(filter)", "query.summary")
    span(
        "model.rs",
        "dashboard.statistics_summary_with_history(filter)",
        "query.summary.history",
    )
    patch(
        "model.rs",
        "return Ok((summary.clone(), None));",
        'gpui::spec97::mark("cache.summary.hit"); return Ok((summary.clone(), None));',
        "cache.summary.hit",
    )
    span(
        "model/insights.rs",
        "dashboard.statistics_distribution(&resolved.filter, StatisticsMetric::Tokens)",
        "query.trend",
    )
    for section, method in (
        ("sources", "source_options"),
        ("models", "model_breakdown"),
        ("hosts", "host_breakdown"),
        ("projects", "project_breakdown"),
    ):
        span(
            "model.rs",
            f"dashboard\n                .{method}(&filter)",
            f"query.options.{section}",
        )
    span(
        "model/records.rs",
        "dashboard.record_summary(&resolved.filter, &drill.exact)",
        "query.records.summary",
    )
    span(
        "model/records.rs",
        """dashboard.record_logs(
                &LogsQuery {
                    filter,
                    page_size: PAGE_SIZE,
                    cursor: position.cursor.clone(),
                    ..LogsQuery::default()
                },
                &position.selection.drill.exact,
            )""",
        "query.records.logs",
    )
    span("model/status.rs", "db.cost_breakdown(filter)", "query.status.costs")
    span("model/status.rs", "db.statistics_summary(&pair)", "query.status.price")
    span("model/behavior.rs", "dashboard.activity_breakdown(filter)", "query.activity")
    span("model/usage.rs", "dashboard.explorer_with_coverage(&query)", "query.explorer")
    span(
        "model/status/import.rs",
        "UsageRevisionObserver::default()\n                        .observe_runtime(&store)",
        "query.sync.preflight",
    )
    _requests(patch)
    _input_and_sync(patch)


# All guards below are scoped to synchronous code. In particular, the guard in
# the foreground callback is created only after polling the GPUI task to Ready.
_RESPONSE = """
fn spec97_request(name: &'static str) -> u64 {
    let _origin = gpui::spec97::span("request.dispatch");
    let id = gpui::spec97::request();
    let _scope = gpui::spec97::enter(id);
    gpui::spec97::mark(name);
    id
}

struct Spec97Response { ok: bool, handled: bool }

impl Spec97Response {
    fn received(ok: bool) -> Self {
        gpui::spec97::mark("request.received");
        if !ok {
            gpui::spec97::mark("request.error");
        }
        Self { ok, handled: false }
    }

    fn applied(&mut self) {
        self.handled = true;
        if self.ok {
            gpui::spec97::mark("request.applied");
        }
    }

    fn rejected(&mut self) {
        self.handled = true;
        if self.ok {
            gpui::spec97::mark("request.error");
        }
    }
}

impl Drop for Spec97Response {
    fn drop(&mut self) {
        if !self.handled {
            gpui::spec97::mark("request.discarded");
        }
    }
}

"""


def _requests(patch):
    anchor = "pub fn bind_keys(cx: &mut App) {"
    patch(
        "workbench.rs",
        anchor,
        _RESPONSE + anchor,
        "request.dispatch",
        "request.received",
        "request.applied",
        "request.error",
        "request.discarded",
    )
    anchor = "thread::Builder::new().spawn(move || {"
    patch(
        "model/worker.rs",
        anchor,
        "let spec97_id = gpui::spec97::current();\n        "
        + anchor
        + """
            let _spec97_thread = gpui::spec97::enter(spec97_id);
            let _spec97_attempt = gpui::spec97::span("worker.attempt");""",
        "worker.attempt",
    )

    def flow(
        module, name, begin, jobs, published, *, task="read", context="", accepted=None
    ):
        file = f"workbench/{module}.rs" if module else "workbench.rs"
        label = "request." + name
        patch(
            file,
            begin,
            f'let spec97_id = crate::workbench::spec97_request("{label}");\n        '
            + begin,
            label,
        )
        for first in jobs:
            start = "async move {" + first
            patch(
                file,
                start,
                "async move { let _spec97_job = gpui::spec97::enter(spec97_id);"
                + first,
                "context.background",
            )
        end = f"let result = {task}.await;"
        patch(
            file,
            end + context,
            end
            + """
            let _spec97_reply = gpui::spec97::enter(spec97_id);
            let mut spec97_response = crate::workbench::Spec97Response::received(result.is_ok());"""
            + context,
            "context.foreground",
        )
        patch(
            file,
            published,
            published + (accepted or " spec97_response.applied();"),
            "context.commit",
        )

    flow(
        "",
        "summary",
        "let read = cx.background_spawn(",
        ["\n            if importing {"],
        "view.summary = Some(result);",
    )
    flow(
        "filters",
        "options",
        "let read = cx.background_spawn(",
        [" reader.options("],
        "editor.options = Some(result);",
    )
    flow(
        "insights",
        "trend",
        "let read =\n            cx.background_spawn(",
        [" reader.insights("],
        "state.data = Some(result);",
    )
    flow(
        "sessions",
        "sessions",
        "let read = cx.background_spawn(",
        [" fetch(&selection,"],
        "target.result = Some(result);",
    )
    flow(
        "records",
        "records",
        "let read = if let Some(request) = request {",
        [
            " reader.records(",
            "\n                reader\n                    .check_records(",
        ],
        "\n                        state.page = Some(page);",
        context="""
            let _ = this.update(cx, |view, cx| {
                let state = &mut view.records;
                if view.page != Page::Records
                    || !state""",
    )
    patch(
        "workbench/records.rs",
        "Ok(None) => (),",
        'Ok(None) => { spec97_response.handled = true; gpui::spec97::mark("request.unchanged"); },',
        "request.unchanged",
    )
    flow(
        "status",
        "status",
        "let task = cx.background_spawn(",
        ["\n            reader.status("],
        "state.report = Some(report);",
        task="task",
    )
    flow(
        "behavior",
        "behavior",
        "let task = cx.background_spawn(",
        ["\n            reader.behavior("],
        """                            view.read_behavior(peer, cx);
                        }
                    }
                }""",
        task="task",
        accepted="""
                if view.behavior.slots[section as usize].result.as_ref().is_some_and(|r| r.is_ok()) {
                    spec97_response.applied();
                } else {
                    spec97_response.rejected();
                }""",
    )
    flow(
        "usage",
        "usage",
        "let job =\n            cx.background_spawn(",
        [" reader.usage("],
        "state.result = Some(result);",
        task="job",
    )


def _input_and_sync(patch):
    # Record only the category of a message received by this window. No text,
    # key value, pointer location, Windows hook, or mouse-move traffic.
    events = {
        0x0201: "input.mouse.down",
        0x0202: "input.mouse.up",
        0x0100: "input.key.down",
        0x0101: "input.key.up",
        0x0102: "input.char",
        0x020A: "input.wheel",
    }
    cases = "\n".join(
        f'        0x{msg:04x} => Some("{label}"),' for msg, label in events.items()
    )
    anchor = ") -> LRESULT {\n    match message {\n        SAVE_CSV => {"
    patch(
        "platform.rs",
        anchor,
        """) -> LRESULT {
    let _spec97_input = (match message {
"""
        + cases
        + """
        _ => None,
    }).map(|name| {
        let scope = gpui::spec97::enter(gpui::spec97::request());
        gpui::spec97::mark(name);
        scope
    });
    match message {
        SAVE_CSV => {""",
        *events.values(),
    )

    file = "workbench/status.rs"
    anchor = "fn start_import(&mut self, cx: &mut Context<Self>) {"
    patch(
        file,
        anchor,
        anchor
        + """
        let spec97_sync = crate::workbench::spec97_request("sync.start");
        let _spec97_scope = gpui::spec97::enter(spec97_sync);""",
        "sync.start",
    )
    anchor = "self.status.phase = Phase::Failed(error);"
    patch(file, anchor, anchor + ' gpui::spec97::mark("sync.failed");', "sync.failed")
    anchor = "let terminal = phase.terminal();"
    patch(
        file,
        anchor,
        anchor
        + """
                let _spec97_scope = gpui::spec97::enter(spec97_sync);
                if terminal {
                    gpui::spec97::mark("sync.received");
                }""",
        "sync.received",
    )
    anchor = "*current = phase;\n                        if terminal {"
    patch(
        file,
        anchor,
        anchor
        + """
                            gpui::spec97::mark(match &*current {
                                Phase::Completed { .. } => "sync.completed",
                                Phase::Cancelled => "sync.cancelled",
                                _ => "sync.failed",
                            });
                            gpui::spec97::mark("sync.terminal");""",
        "sync.completed",
        "sync.cancelled",
        "sync.failed",
        "sync.terminal",
    )

    file = "model/status/import.rs"
    anchor = "let handle = thread::Builder::new()"
    patch(
        file,
        anchor,
        "let spec97_sync = gpui::spec97::current();\n        " + anchor,
        "context.import",
    )
    anchor = "let result = run(&reader, paths, options, &registry, &running, &tx);"
    patch(
        file,
        anchor,
        """let _spec97_scope = gpui::spec97::enter(spec97_sync);
                gpui::spec97::mark("sync.run");
                """
        + anchor
        + ' gpui::spec97::mark("sync.returned");',
        "sync.run",
        "sync.returned",
    )
    anchor = "JobEvent::LockAcquired { .. } => Phase::Acquired,"
    patch(
        file,
        anchor,
        'JobEvent::LockAcquired { .. } => { gpui::spec97::mark("sync.acquired"); Phase::Acquired },',
        "sync.acquired",
    )
    anchor = "JobEvent::Finished { summary } => {"
    patch(
        file, anchor, anchor + ' gpui::spec97::mark("sync.finished");', "sync.finished"
    )
