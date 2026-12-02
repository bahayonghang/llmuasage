import type { ReactNode } from "react";
import type { Copy } from "../../app/i18n";
import type { JobSnapshot, SyncCommandCenterPayload } from "../../app/types";
import { STATUS_COPY, type RuntimeStatus } from "../status/StatusPanel";

export function SyncAction({ job, status, copy, pending, onAction, testId }: {
  job: JobSnapshot | null;
  status: RuntimeStatus;
  copy: Copy;
  pending: boolean;
  onAction: () => void;
  testId?: string;
}) {
  const running = job?.status === "running" || job?.status === "cancelling";
  const locked = status === "lock_busy" || status === "lock_lost";
  const waiting = pending || job?.status === "cancelling";
  return (
    <button type="button" className={running ? "btn" : "btn primary"}
      data-testid={testId || (running ? "cancel-sync-button" : "sync-button")}
      disabled={!running && locked}
      aria-disabled={waiting || undefined}
      onClick={waiting ? undefined : onAction}>
      {running ? copy.cancelSync : copy.sync}
    </button>
  );
}

export function SyncCenter({ center, job, copy, status, holder, error, action }: {
  center: SyncCommandCenterPayload;
  job: JobSnapshot | null;
  copy: Copy;
  status: RuntimeStatus;
  holder?: string | null;
  error?: string | null;
  action: ReactNode;
}) {
  const running = status === "running" || status === "cancelling";
  const locked = status === "lock_busy" || status === "lock_lost";
  const last = center.last_run;
  const finished = job?.finished_at ? job : last;
  const result = finished?.status;
  const resultLabels: Record<string, string> = {
    success: copy.statusCompleted,
    completed: copy.statusCompleted,
    cancelled: copy.statusCancelled,
    failed: copy.statusFailed,
  };
  const resultLabel = result && (resultLabels[result] || result);
  return (
    <section id="sync-center" className="block" data-testid="sync-center">
      <div className="sync-controls">
        <div>
          <h2 className="section-title">{copy.syncTitle}</h2>
          <strong className="sync-state" role="status" data-status={status}
            data-testid={locked ? "sync-lock-busy" : running ? "sync-running" : "sync-state"}>
            {copy[STATUS_COPY[status]]}{locked && holder ? ` · ${holder}` : ""}
          </strong>
        </div>
        {action}
      </div>
      <p data-testid="sync-lock">{copy.lockHolder}: {holder || (center.safety.worker_lock === "busy" ? copy.statusLockBusy : copy.noLock)}</p>
      {finished && <p>{copy.syncLastResult}: {resultLabel} · <time>{finished.finished_at || finished.started_at}</time></p>}
      {(error || job?.error) && <p className="sync-error" role="alert">{error || job?.error}</p>}
      <div className="kpi-grid">
        <div className="kpi"><div className="kpi-label">{copy.syncSeen}</div><div className="num">{center.metrics.events_seen}</div></div>
        <div className="kpi"><div className="kpi-label">{copy.syncStored}</div><div className="num">{center.metrics.stored_events}</div></div>
      </div>
      {center.sources.map((row) => (
        <div className="source-row" key={row.source}>
          <div>{row.source}</div><div className="muted">{row.status}</div><div className="num">{row.stored_events}</div>
        </div>
      ))}
    </section>
  );
}
