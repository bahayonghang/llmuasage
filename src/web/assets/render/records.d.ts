export type RecordDrill = {
  filter: { since?: string; until?: string; start_at?: string; end_at?: string; source?: string; model?: string };
  label: string;
  calendar?: string;
};
export type RecordMetric = "tokens" | "records" | "cost";
export type RecordSplit = "model" | "source";
type Metrics = { total_tokens: number; event_count: number; priced_records: number; cost_usd: number | null };
export type RecordDistribution = {
  periods: (Metrics & { label: string; unit: string; since: string; until: string; start_at: string; end_at: string })[];
  models: (Metrics & { name: string | null })[];
  sources: (Metrics & { name: string | null })[];
  series?: (Metrics & { period: number; rank: number })[];
};
export function applyRecordDrills<T extends Record<string, unknown>>(base: T, trail: RecordDrill[]): T & RecordDrill["filter"];
export function renderRecordChart(root: HTMLElement, options: {
  data?: RecordDistribution | null; status: "loading" | "ready" | "error"; error?: string; locale: string; timezone?: string | null;
  trail: RecordDrill[]; metric: RecordMetric; split: RecordSplit;
  onChange: (name: "metric" | "split", value: string) => void; onDrill: (drill: RecordDrill) => void; onUndo: () => void; onRetry: () => void;
}): void;
