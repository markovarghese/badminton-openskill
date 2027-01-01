import type { HistoryPoint } from './api';

/** A player's current rating as served by the API, including inactivity growth. */
export interface LiveRating {
  /** US Central calendar date the rating applies to (YYYY-MM-DD). */
  asOfDate: string;
  ordinal: number;
  sigma: number;
}

/** The "Today" end of the dashed segment drawn after a player's last match. */
export interface DriftPoint {
  ms: number;
  asOfDate: string;
  ordinal: number;
  sigma: number;
  lastMatchDate: string;
  change: number;
}

const MIN_VISIBLE_DRIFT = 0.05;

export function parseDateMs(iso: string): number {
  return Date.parse(`${iso}T00:00:00Z`);
}

/** Null when the live rating still equals the rating after the last match. */
export function driftPoint(points: HistoryPoint[], live: LiveRating | null): DriftPoint | null {
  const last = points.at(-1);
  if (!last || !live || live.asOfDate <= last.played_date) return null;
  const change = live.ordinal - last.ordinal_after;
  if (Math.abs(change) <= MIN_VISIBLE_DRIFT) return null;
  return {
    ms: parseDateMs(live.asOfDate),
    asOfDate: live.asOfDate,
    ordinal: live.ordinal,
    sigma: live.sigma,
    lastMatchDate: last.played_date,
    change,
  };
}

/**
 * Matches on or after `cutoffMs`. When a drift segment is shown, the last match is always
 * kept so the segment has a starting point even if the whole timeframe was inactive.
 */
export function pointsInTimeframe(
  points: HistoryPoint[],
  cutoffMs: number,
  drift: DriftPoint | null
): HistoryPoint[] {
  const visible = points.filter((p) => parseDateMs(p.played_date) >= cutoffMs);
  return visible.length === 0 && drift ? points.slice(-1) : visible;
}
