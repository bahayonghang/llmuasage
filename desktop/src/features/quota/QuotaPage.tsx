import { useEffect, useRef, useState } from "react";
import type { Copy } from "../../app/i18n";
import type { QuotaResponse, UsageOutput } from "../../app/types";
import { invokeCommand, normalizeInvokeError } from "../../runtime/invoke";

function QuotaResetTime({ value, copy }: { value?: string | null; copy: Copy }) {
  const timestamp = value?.trim();
  if (!timestamp) return <>—</>;
  // Preserve a provider's wall-clock time when it supplies no UTC offset.
  if (!/(?:Z|GMT|UTC|[+-]\d{2}:?\d{2})$/i.test(timestamp)) {
    return <>{timestamp} ({copy.quotaUnspecifiedZone})</>;
  }
  const date = new Date(timestamp);
  if (Number.isNaN(date.getTime())) return <>—</>;
  const utc = date.toISOString();
  return <time dateTime={utc}>{utc.slice(0, 19).replace("T", " ")} UTC</time>;
}

export function QuotaPage({ copy }: { copy: Copy }) {
  const [response, setResponse] = useState<QuotaResponse | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [hideEmail, setHideEmail] = useState(true);
  const generationRef = useRef(0);

  async function load(bypassCache: boolean): Promise<void> {
    const generation = ++generationRef.current;
    setLoading(true);
    setError(null);
    try {
      const next = await invokeCommand<QuotaResponse>("fetch_quota", {
        bypassCache,
      });
      if (generation !== generationRef.current) {
        return;
      }
      setResponse(next);
    } catch (cause) {
      if (generation !== generationRef.current) {
        return;
      }
      setError(normalizeInvokeError(cause).message);
    } finally {
      if (generation === generationRef.current) {
        setLoading(false);
      }
    }
  }

  useEffect(() => {
    void load(false);
  }, []);

  const outputs = response?.report.outputs ?? [];
  const diagnostics = response?.report.diagnostics ?? [];
  const empty = !loading && !error && outputs.length === 0 && diagnostics.length === 0;

  return (
    <section id="quota" className="block" data-testid="quota-panel">
      <div className="ready-widget-head quota-head">
        <h2 className="section-title">{copy.quotaTitle}</h2>
        <div className="quota-actions">
          <button
            type="button"
            className="btn"
            data-testid="quota-email-toggle"
            onClick={() => setHideEmail((current) => !current)}
          >
            {hideEmail ? copy.quotaShowEmail : copy.quotaHideEmail}
          </button>
          <button
            type="button"
            className="btn"
            data-testid="quota-refresh"
            disabled={loading}
            onClick={() => void load(true)}
          >
            {copy.quotaRefresh}
          </button>
        </div>
      </div>
      {response ? (
        <p className="quota-source muted" data-testid="quota-cache-hit" data-cache-hit={String(response.cache_hit)}>
          {response.cache_hit ? copy.quotaCached : copy.quotaFresh}
        </p>
      ) : null}
      {loading ? (
        <p className="muted" role="status" data-testid="quota-loading">
          {copy.quotaLoading}
        </p>
      ) : null}
      {error ? (
        <p className="alert" role="alert" data-testid="quota-error">
          {copy.quotaFailed}: {error}
        </p>
      ) : null}
      {empty ? (
        <p className="muted" data-testid="quota-empty">
          {copy.quotaEmpty}
        </p>
      ) : null}
      {outputs.length > 0 ? (
        <div className="quota-outputs" data-testid="quota-outputs">
          {outputs.map((output) => (
            <QuotaOutputCard key={output.provider} output={output} hideEmail={hideEmail} copy={copy} />
          ))}
        </div>
      ) : null}
      {diagnostics.length > 0 ? (
        <div data-testid="quota-diagnostics">
          <h3>{copy.diagnosticsTitle}</h3>
          <ul>
            {diagnostics.map((row) => (
              <li key={`${row.provider}-${row.message}`}>
                {row.provider}: {row.message}
              </li>
            ))}
          </ul>
        </div>
      ) : null}
    </section>
  );
}

function QuotaOutputCard({
  output,
  hideEmail,
  copy,
}: {
  output: UsageOutput;
  hideEmail: boolean;
  copy: Copy;
}) {
  const slug = output.provider.replaceAll(" ", "-").toLowerCase();
  const email = output.email?.trim();
  return (
    <article className="quota-card" data-testid={`quota-output-${slug}`} data-provider={output.provider}>
      <h3>{output.provider}</h3>
      <p>
        {copy.quotaPlan}: {output.plan || "-"}
      </p>
      <p data-testid={`quota-email-${slug}`}>{email ? (hideEmail ? copy.quotaEmailHidden : email) : "—"}</p>
      {output.metrics.length > 0 ? (
        <table className="quota-windows" aria-label={output.provider}>
          <thead>
            <tr>
              <th scope="col">{copy.quotaWindow}</th>
              <th scope="col">{copy.quotaRemaining}</th>
              <th scope="col">{copy.quotaResetsAt}</th>
            </tr>
          </thead>
          <tbody>
            {output.metrics.map((metric, index) => (
              <tr key={index}>
                <th scope="row">{metric.label}</th>
                <td>{metric.remaining_label || `${metric.remaining_percent.toFixed(0)}%`}</td>
                <td><QuotaResetTime value={metric.resets_at} copy={copy} /></td>
              </tr>
            ))}
          </tbody>
        </table>
      ) : (
        <p className="muted">{copy.quotaNoWindows}</p>
      )}
    </article>
  );
}
