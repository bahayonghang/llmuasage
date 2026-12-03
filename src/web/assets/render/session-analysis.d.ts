import type { StatisticsSummary } from './statistics.js';
type Day = { day: string; total_tokens: number; session_count: number; event_count: number };
type Group = { key: string | null; name: string | null; other: boolean; total_tokens: number; event_count: number };
export interface SessionAnalysis { summary: StatisticsSummary; days: Day[]; projects: Group[]; models: Group[] }
export function renderSessionAnalysis(root: HTMLElement, options: {
  data?: SessionAnalysis | null; status: string; locale: string; timezone?: string; scope?: string; onRetry: () => void;
}): void;
export function sessionCost(row: { priced_records?: number; cost_usd: number | null; event_count?: number }): string;
export function readableSessionLabel(row: {session_id: string; session_label?: string | null}): string;
