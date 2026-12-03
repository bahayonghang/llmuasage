import { Fragment, useEffect, useRef, useState } from "react";
import type { Copy } from "../../app/i18n";
import type { createSectionQueue } from "../../app/secondary";

import type {
  FilterDto,
  FilterState,
  LogRecord,
  LogsDto,
  LogsPage,
} from "../../app/types";
import { allocateRequestId, invokeCommand, normalizeInvokeError } from "../../runtime/invoke";

export const LOGS_PAGE_SIZE = 20;

export function toLogsDto(args: {
  requestId: number;
  filter: FilterDto;
  cursor?: string | null;
  includeRawJson: boolean;
  session?: string | null;
  eventKey?: string | null;
}): LogsDto {
  return {
    request_id: args.requestId,
    filter: args.filter,
    page_size: LOGS_PAGE_SIZE,
    cursor: args.cursor ?? null,
    include_total: false,
    include_raw_json: args.includeRawJson,
    session: args.session ?? null,
    event_key: args.eventKey ?? null,
  };
}

type LogsQuery = { state: FilterState; filter: FilterDto };

export function LogsPage({ query, copy, session, sessionLabel, backLabel, onRankBack, onClearSession, schedule, read = invokeCommand }: {
  query: LogsQuery;
  read?: typeof invokeCommand;
  schedule: ReturnType<typeof createSectionQueue>;
  copy: Copy;
  session: string;
  onClearSession: () => void;
  sessionLabel?: string;
  backLabel?: string;
  onRankBack?: () => void;
}) {
  const [records, setRecords] = useState<LogRecord[]>([]);
  const [nextCursor, setNextCursor] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [attempt, retryFirst] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const [expanded, setExpanded] = useState<string | null>(null);
  const [rawMap, setRawMap] = useState<Record<string, string>>({});
  const generationRef = useRef(0);
  const panelRef = useRef<HTMLElement>(null);
  const focusPage = useRef(false);
  useEffect(() => {
    if (!focusPage.current || loading || !records.length) return;
    focusPage.current = false;
    if (document.activeElement === document.body || document.activeElement?.matches('[data-testid="logs-next"]')) {
      panelRef.current?.querySelector<HTMLElement>("[data-event-key]")?.focus();
    }
  }, [loading, records]);
  const inflight = useRef(new Set<number>());
  // A cursor belongs to its original cutoff, including when a manual refresh advances the clock.
  const { asOf: _cutoff, ...selection } = query.state;
  const selectionKey = JSON.stringify(selection);
  const [history, setHistory] = useState<{ query: LogsQuery; session: string; selectionKey: string } | null>(null);
  const applied = history?.selectionKey === selectionKey && history.session === session ? history.query : query;

  async function readLogs(options: { includeRawJson: boolean; cursor?: string; eventKey?: string }) {
    const requestId = allocateRequestId();
    const generation = generationRef.current;
    return schedule(`logs:${requestId}`, async () => {
      if (generation !== generationRef.current) throw new Error("cancelled");
      inflight.current.add(requestId);
      try {
        return await read<LogsPage>("logs", {
          request: toLogsDto({ ...options, requestId, filter: applied.filter, session: applied.filter.canonical_session ? null : session || null }),
        });
      } finally {
        inflight.current.delete(requestId);
      }
    });
  }

  useEffect(() => {
    const generation = ++generationRef.current;
    setHistory(null);
    setLoading(true);
    setError(null);
    setRecords([]);
    setNextCursor(null);
    setExpanded(null);
    setRawMap({});
    void readLogs({ includeRawJson: false })
      .then((page) => {
        if (generation !== generationRef.current) {
          return;
        }
        setRecords(page.records ?? []);
        setNextCursor(page.next_cursor ?? null);
      })
      .catch((cause) => {
        if (generation !== generationRef.current) {
          return;
        }
        setError(normalizeInvokeError(cause).message);
      })
      .finally(() => {
        if (generation === generationRef.current) {
          setLoading(false);
        }
      });
    return () => {
      generationRef.current++;
      const ids = [...inflight.current];
      inflight.current.clear();
      if (ids.length) void invokeCommand("cancel_queries", { request: { request_ids: ids } });
    };
  }, [applied, session, attempt]);

  function cancelRead() {
    generationRef.current++;
    const ids = [...inflight.current];
    if (ids.length) void invokeCommand("cancel_queries", { request: { request_ids: ids } });
    setLoading(false);
    setError(copy.logsCancelled);
  }

  async function loadNext(): Promise<void> {
    if (!nextCursor || loading) {
      return;
    }
    focusPage.current = true;
    const previousPage = history;
    setHistory({ query: applied, session, selectionKey });
    const generation = ++generationRef.current;
    setLoading(true);
    setError(null);
    try {
      const page = await readLogs({ includeRawJson: false, cursor: nextCursor });
      if (generation !== generationRef.current) {
        return;
      }
      setRecords(page.records ?? []);
      setNextCursor(page.next_cursor ?? null);
      setExpanded(null);
    } catch (cause) {
      if (generation !== generationRef.current) {
        return;
      }
      setHistory(previousPage);
      setError(normalizeInvokeError(cause).message);
    } finally {
      if (generation === generationRef.current) {
        setLoading(false);
      }
    }
  }

  async function toggleRaw(eventKey: string): Promise<void> {
    if (expanded === eventKey) {
      setExpanded(null);
      return;
    }
    setExpanded(eventKey);
    if (rawMap[eventKey] != null) {
      return;
    }
    const generation = generationRef.current;
    try {
      const page = await readLogs({ includeRawJson: true, eventKey });
      if (generation !== generationRef.current) return;
      const raw = page.records[0]?.raw_json || copy.logsRawUnavailable;
      setRawMap((current) => ({ ...current, [eventKey]: raw }));
    } catch (cause) {
      if (generation !== generationRef.current) return;
      setRawMap((current) => ({
        ...current,
        [eventKey]: normalizeInvokeError(cause).message,
      }));
    }
  }

  return (
    <section id="logs" tabIndex={-1} ref={panelRef} className="block" data-testid="logs-panel">
      <h2 className="section-title">{copy.logsTitle}</h2>
      {session ? (
        <div className="logs-session-filter" data-testid="logs-session-filter">
          <span>
            {copy.logsSession}: <strong>{sessionLabel || session}</strong>
          </span>
          {onRankBack && <button type="button" className="btn" data-rank-back onClick={onRankBack}>{backLabel ?? copy.rankBack}</button>}
          <button type="button" className="btn" data-testid="logs-clear-session" onClick={() => { focusPage.current = true; onClearSession(); }}>
            {copy.logsClear}
          </button>
        </div>
      ) : null}
      {error ? (
        <p className="alert" role="alert" data-testid="logs-error">
          {error} <button type="button" className="btn" onClick={() => nextCursor ? void loadNext() : retryFirst(value => value + 1)}>{copy.retry}</button>
        </p>
      ) : null}
      {loading && records.length === 0 ? (
        <p className="muted" data-testid="logs-loading">
          {copy.logsLoading}
        </p>
      ) : error && records.length === 0 ? null : records.length === 0 ? (
        <p className="muted" data-testid="logs-empty">
          {copy.logsEmpty}
        </p>
      ) : (
        <div className="logs-table-wrap">
          <table className="data-table logs-table">
            <thead>
              <tr>
                <th>{copy.logsTime}</th>
                <th>{copy.logsSource}</th>
                <th>{copy.logsModel}</th>
                <th>{copy.logsSession}</th>
                <th className="num">{copy.logsTokens}</th>
                <th className="num">{copy.logsCost}</th>
                <th>{copy.logsProject}</th>
              </tr>
            </thead>
            <tbody>
              {records.map((row) => (
                <Fragment key={row.event_key}>
                  <tr
                    data-testid={`logs-row-${row.event_key}`}
                    data-event-key={row.event_key}
                    tabIndex={0}
                    aria-expanded={expanded === row.event_key}
                    onClick={() => void toggleRaw(row.event_key)}
                    onKeyDown={(event) => {
                      if (event.key === "Enter" || event.key === " ") {
                        event.preventDefault();
                        void toggleRaw(row.event_key);
                      }
                    }}
                  >
                    <td>{row.event_at || "--"}</td>
                    <td>{row.source || "--"}</td>
                    <td>{row.model || "--"}</td>
                    <td>{row.session_label || row.session_id || "--"}</td>
                    <td className="num">{row.total_tokens}</td>
                    <td className="num">{!row.pricing_status || row.pricing_status === "unpriced" ? copy.unpriced :
                      <>{new Intl.NumberFormat("en-US", { style: "currency", currency: "USD", maximumFractionDigits: 8 }).format(row.cost_usd)} <small>{row.pricing_status === "source_reported" ? copy.reportedPrice : copy.catalogPrice}</small></>}</td>
                    <td>{row.project_label || "--"}</td>
                  </tr>
                  {expanded === row.event_key ? (
                    <tr className="log-raw-row" data-testid={`logs-raw-${row.event_key}`}>
                      <td colSpan={7}>
                        <dl className="record-detail">
                          {[[copy.inputTokens, row.input_tokens], [copy.cacheReadTokens, row.cache_read_tokens],
                            [copy.cacheCreationTokens, row.cache_creation_tokens], [copy.outputTokens, row.output_tokens],
                            [copy.reasoningTokens, row.reasoning_output_tokens], [copy.pricingStatus, row.pricing_source],
                            [copy.logsProject, row.project_path]].filter(([, value]) => value != null).map(([label, value]) =>
                            <div key={label}><dt>{label}</dt><dd>{value}</dd></div>)}
                        </dl>
                        <pre>{rawMap[row.event_key] ?? copy.logsRawLoading}</pre>
                      </td>
                    </tr>
                  ) : null}
                </Fragment>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {loading && <button type="button" className="btn" onClick={cancelRead}>{copy.logsCancel}</button>}
      {!nextCursor && !loading && records.length > 0 && <p className="muted" role="status">{copy.logsEnd}</p>}
      {nextCursor && !error ? (
        <button
          type="button"
          className="btn"
          data-testid="logs-next"
          disabled={loading}
          onClick={() => void loadNext()}
        >
          {copy.logsMore}
        </button>
      ) : null}
    </section>
  );
}
