import type { HistoryPoint } from './api';

/** A player's current rating as served by the API, including inactivity growth. */
export interface LiveRating {
  /** Latest rated match date in the rating set (YYYY-MM-DD). */
  asOfDate: string;
  ordinal: number;
  sigma: number;
}

/** The "As of" end of the dashed segment drawn after a player's last match. */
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

/** Matches on or after `cutoffMs`. */
export function pointsInTimeframe(points: HistoryPoint[], cutoffMs: number): HistoryPoint[] {
  return points.filter((p) => parseDateMs(p.played_date) >= cutoffMs);
}

/** Where the dashed segment starts inside the selected timeframe. */
export interface DriftStart {
  ms: number;
  ordinal: number;
  /** True when the last match is before the timeframe, so the segment is cut at `cutoffMs`. */
  clipped: boolean;
}

export function driftStart(
  points: HistoryPoint[],
  cutoffMs: number,
  drift: DriftPoint | null
): DriftStart | null {
  const last = points.at(-1);
  if (!last || !drift) return null;
  const lastMs = parseDateMs(last.played_date);
  if (lastMs >= cutoffMs) return { ms: lastMs, ordinal: last.ordinal_after, clipped: false };
  const elapsed = (cutoffMs - lastMs) / (drift.ms - lastMs);
  return { ms: cutoffMs, ordinal: last.ordinal_after + drift.change * elapsed, clipped: true };
}
