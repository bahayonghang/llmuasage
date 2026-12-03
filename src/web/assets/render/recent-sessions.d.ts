interface RecentRow {
  session_id: string; session_label: string | null; source: string | null; project_label: string | null;
  last_event_at: string; total_tokens: number; event_count: number; priced_records: number; cost_usd: number;
}
export interface RecentPage { rows: RecentRow[]; first_cursor?: string; next_cursor: string | null }
export class RecentSessions {
  key: string | null;
  index: number;
  version: number;
  focus: string | null;
  activate(key: string, read: (cursor: string | null) => Promise<RecentPage>, paint: () => void): Promise<void>;
}
export function renderRecentSessions(root: HTMLElement, list: RecentSessions, options: {
  locale: string; timezone?: string; snapshot?: boolean; onOpen: (id:string,label:string) => void;
}): void;
