export interface StatisticsSummary {
  total_tokens: number;
  input_tokens: number;
  cache_creation_tokens: number;
  cache_read_tokens: number;
  output_tokens: number;
  reasoning_output_tokens: number;
  separate_reasoning_tokens?: number;
  unclassified_tokens: number;
  excess_tokens: number;
  event_count: number;
  session_count: number;
  active_days: number;
  latest_matching_event_at?: string;
  priced_records: number;
  source_reported_records: number;
  cost_usd: number | null;
  cache_read_share: number | null;
}
export interface StatisticsPeriod {
  label: string;
  unit: string;
  since: string;
  until: string;
  start_at: string;
  end_at: string;
  total_tokens: number;
  input_tokens: number;
  output_tokens: number;
  event_count: number;
  priced_records: number;
  cost_usd: number | null;
}
export interface StatisticsDistribution {
  periods: StatisticsPeriod[];
  sources: { name: string | null; total_tokens: number }[];
  models: { name: string | null; total_tokens: number }[];
}
type RankFilters = {source?: string | null; model?: string | null; range?: string | null; since?: string | null; until?: string | null};
export function summaryMarkup(summary: StatisticsSummary, locale: string, timezone?: string | null): string;
export function distributionMarkup(data: StatisticsDistribution | null, status: string, locale: string, filters?: RankFilters, index?: number): string;
export function clearMarkup(filters: RankFilters, locale: string): string;
export function periodReadout(period: StatisticsPeriod, locale: string): string;
export function csvSummary(s: StatisticsSummary): {total_sessions:number;total_requests:number;total_tokens:number;total_cost_usd:number;active_days:number;cache_efficiency:number};
