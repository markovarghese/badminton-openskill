export type RatingSet = 'usab' | 'club';
export type Discipline = 'singles' | 'doubles';

export interface OpenSkillParams {
  mu: number;
  sigma: number;
  beta: number;
  tau: number;
  kappa: number;
  limit_sigma: boolean;
  pairwise_margin: boolean;
  margin: number | null;
  ordinal_z: number;
  ordinal_alpha: number;
  ordinal_target: number;
  international_mu: number;
  international_sigma: number;
  provisional_min_matches: number;
  sigma_decay_annual_tau: number;
  sigma_decay_grace_days: number;
}

export interface ModelValidationSummary {
  dataset_snapshot: string;
  heldout_window: string;
  heldout_matches: number;
  openskill_log_loss: number;
  openskill_brier: number;
  openskill_pick_accuracy: number;
  openskill_ece: number;
  v1_openskill_log_loss: number;
  v1_openskill_pick_accuracy: number;
  v1_openskill_ece: number;
  stock_openskill_log_loss: number;
  stock_openskill_ece: number;
  elo_best_k: number;
  elo_log_loss: number;
  elo_pick_accuracy: number;
  elo_ece: number;
  pt15_2026_matches: number;
  pt15_2026_pick_accuracy: number;
  pt21_2026_matches: number;
  pt21_2026_pick_accuracy: number;
}

export interface MetaResponse {
  /** Latest rated match date (YYYY-MM-DD) that live ratings are projected to. */
  as_of_date: string;
  /** Same, for the combined club rating set. */
  club_as_of_date: string;
  app_version: string;
  git_sha: string;
  openskill: OpenSkillParams;
  model_validation: ModelValidationSummary;
  facets: {
    clubs: string[];
    states: string[];
    age_groups: string[];
  };
  feathers_db_mtime: string | null;
  csv_bundle_hash: string | null;
  last_sync_started_at: string | null;
  last_sync_completed_at: string | null;
  last_recompute_duration_ms: number | null;
  cache_loaded_at: string;
  players_count: number;
  matches_count: number;
  club_matches_count: number;
}

export interface RankingRow {
  rank_overall: number;
  filtered_rank: number;
  player_id: number;
  player_key: string;
  player_url: string;
  usab_id: string | null;
  feathers_url: string | null;
  name: string;
  gender: string | null;
  clubs: string[];
  states: string[];
  age_group: string;
  country: string | null;
  is_international: boolean;
  is_provisional: boolean;
  ordinal: number;
  mu: number;
  sigma: number;
  matches_played: number;
  wins: number;
  losses: number;
  last_delta_ordinal: number;
  last_match_date: string | null;
}

export interface RankingsResponse {
  /** Latest rated match date (YYYY-MM-DD) that live ratings are projected to. */
  as_of_date: string;
  set: RatingSet;
  discipline: Discipline;
  total: number;
  page: number;
  page_size: number;
  items: RankingRow[];
}

export interface RatingCard {
  ordinal: number;
  mu: number;
  sigma: number;
  matches_played: number;
  wins: number;
  losses: number;
  is_provisional: boolean;
  rank_overall: number;
  ladder_total: number;
  last_delta_ordinal: number;
  last_match_date: string | null;
}

export interface HistoryPoint {
  match_id: number;
  played_date: string;
  mu_after: number;
  sigma_after: number;
  ordinal_after: number;
  delta_ordinal: number;
}

export interface PlayerRefSummary {
  player_id: number;
  player_key: string;
  player_url: string;
  name: string;
  usab_id: string | null;
  country: string | null;
  is_international: boolean;
}

export interface PlayerMatch {
  match_id: number;
  played_date: string;
  source: 'usab' | 'club';
  discipline: Discipline;
  event_name: string;
  category: string | null;
  age_group: string | null;
  round_name: string | null;
  status: 'completed' | 'retired' | 'walkover' | 'nullified';
  won: boolean;
  raw_score: string | null;
  partner: PlayerRefSummary | null;
  opponents: PlayerRefSummary[];
  delta_ordinal_usab: number | null;
  delta_ordinal_club: number | null;
}

export interface PlayerDetailResponse {
  /** Latest rated match date (YYYY-MM-DD) that live ratings are projected to. */
  as_of_date: string;
  /** Same, for the combined club rating set. */
  club_as_of_date: string;
  player_id: number;
  player_key: string;
  player_url: string;
  usab_id: string | null;
  feathers_url: string | null;
  name: string;
  gender: string | null;
  clubs: string[];
  states: string[];
  age_group: string;
  country: string | null;
  is_international: boolean;
  ratings: {
    usab_singles: RatingCard | null;
    usab_doubles: RatingCard | null;
    club_singles: RatingCard | null;
    club_doubles: RatingCard | null;
  };
  history: {
    usab_singles: HistoryPoint[];
    usab_doubles: HistoryPoint[];
    club_singles: HistoryPoint[];
    club_doubles: HistoryPoint[];
  };
  matches: PlayerMatch[];
}

export interface PlayerSearchItem {
  player_id: number;
  player_key: string;
  player_url: string;
  usab_id: string | null;
  name: string;
  clubs: string[];
  states: string[];
  country: string | null;
  is_international: boolean;
  ordinal: number;
  mu: number;
  sigma: number;
  matches_played: number;
  is_provisional: boolean;
}

export interface PredictPlayerBreakdown {
  player_id: number;
  player_key: string;
  player_url: string;
  name: string;
  usab_id: string | null;
  feathers_url: string | null;
  gender: string | null;
  age_group: string;
  clubs: string[];
  states: string[];
  country: string | null;
  ordinal: number;
  mu: number;
  sigma: number;
  rank_overall: number | null;
  ladder_total: number;
  matches_played: number;
  wins: number;
  losses: number;
  is_provisional: boolean;
  is_international: boolean;
}

export interface PlayerStake {
  player_id: number;
  name: string;
  close_win_delta: number;
  dominant_win_delta: number;
  close_loss_delta: number;
  dominant_loss_delta: number;
}

export interface RatingStakes {
  team_a: PlayerStake[];
  team_b: PlayerStake[];
}

export interface H2hMatch {
  match_id: number;
  played_date: string;
  source: 'usab' | 'club';
  discipline: Discipline;
  event_name: string;
  category: string | null;
  age_group: string | null;
  round_name: string | null;
  status: 'completed' | 'retired' | 'walkover' | 'nullified';
  raw_score: string | null;
  winner_team: 'A' | 'B';
  is_exact_matchup: boolean;
  side_a_players: PlayerRefSummary[];
  side_b_players: PlayerRefSummary[];
  team_a_delta: number | null;
  team_b_delta: number | null;
}

export interface CommonOpponentInfo {
  player_id: number;
  player_key: string;
  player_url: string;
  name: string;
  usab_id: string | null;
  country: string | null;
  is_international: boolean;
  ordinal: number;
  mu: number;
  sigma: number;
  rank_overall: number | null;
  matches_played: number;
  is_provisional: boolean;
}

export interface CommonOpponentMatch {
  match_id: number;
  played_date: string;
  source: 'usab' | 'club';
  event_name: string;
  round_name: string | null;
  status: 'completed' | 'retired' | 'walkover' | 'nullified';
  won: boolean;
  raw_score: string | null;
  delta_ordinal: number | null;
}

export interface CommonOpponent {
  opponent: CommonOpponentInfo;
  a_matches: CommonOpponentMatch[];
  b_matches: CommonOpponentMatch[];
}

export interface SetProbabilities {
  a_2_0: number;
  a_2_1: number;
  b_2_1: number;
  b_2_0: number;
}

export interface FormatScoreProjection {
  target_points: number;
  set_probs: SetProbabilities;
  favorite_side: 'A' | 'B' | 'even';
  expected_loser_pts: number;
  loser_pts_p25: number;
  loser_pts_p75: number;
  sample_size: number;
}

export interface ExpectedScoreProjection {
  has_provisional_player: boolean;
  pt15: FormatScoreProjection;
  pt21: FormatScoreProjection;
}

export interface PredictResponse {
  /** Latest rated match date (YYYY-MM-DD) that live ratings are projected to. */
  as_of_date: string;
  set: RatingSet;
  discipline: Discipline;
  team_a_win_prob: number;
  team_b_win_prob: number;
  draw_quality: number;
  expected_score: ExpectedScoreProjection;
  team_a_players: PredictPlayerBreakdown[];
  team_b_players: PredictPlayerBreakdown[];
  rating_stakes: RatingStakes;
  h2h_exact_a_wins: number;
  h2h_exact_b_wins: number;
  direct_matches: H2hMatch[];
  common_opponents: CommonOpponent[];
  team_a_history: HistoryPoint[];
  team_b_history: HistoryPoint[];
}

export function isAbortError(err: unknown): boolean {
  return err instanceof DOMException && err.name === 'AbortError';
}

/** An API request that the server answered with an error status. */
export class ApiError extends Error {
  readonly status: number;
  constructor(message: string, status: number) {
    super(message);
    this.name = 'ApiError';
    this.status = status;
  }
}

/** True when the server turned a request away for being over the per-visitor rate limit. */
export function isRateLimited(err: unknown): err is ApiError {
  return err instanceof ApiError && err.status === 429;
}

async function fetchJson<T>(url: string, init?: RequestInit): Promise<T> {
  const resp = await fetch(url, init);
  if (!resp.ok) {
    let msg = `HTTP ${resp.status}`;
    try {
      const body = await resp.json();
      if (body && typeof body.error === 'string') msg = body.error;
    } catch {
      // ignore json parse failure
    }
    throw new ApiError(msg, resp.status);
  }
  return (await resp.json()) as T;
}

export function getMeta(signal?: AbortSignal): Promise<MetaResponse> {
  return fetchJson<MetaResponse>('/api/meta', { signal });
}

export function getRankings(
  params: {
    set: RatingSet;
    discipline: Discipline;
    gender?: string;
    age_group?: string;
    club?: string;
    state?: string;
    include_provisional: boolean;
    include_international: boolean;
    q?: string;
    page: number;
    page_size: number;
  },
  signal?: AbortSignal
): Promise<RankingsResponse> {
  const qs = new URLSearchParams();
  qs.set('set', params.set);
  qs.set('discipline', params.discipline);
  if (params.gender && params.gender !== 'all') qs.set('gender', params.gender);
  if (params.age_group && params.age_group !== 'all') qs.set('age_group', params.age_group);
  if (params.club && params.club !== 'all') qs.set('club', params.club);
  if (params.state && params.state !== 'all') qs.set('state', params.state);
  qs.set('include_provisional', String(params.include_provisional));
  qs.set('include_international', String(params.include_international));
  if (params.q && params.q.trim()) qs.set('q', params.q.trim());
  qs.set('page', String(params.page));
  qs.set('page_size', String(params.page_size));
  return fetchJson<RankingsResponse>(`/api/rankings?${qs.toString()}`, { signal });
}

export function getPlayerDetail(
  keyOrId: string | number,
  signal?: AbortSignal
): Promise<PlayerDetailResponse> {
  const raw = String(keyOrId);
  if (raw.startsWith('usab:')) {
    return fetchJson<PlayerDetailResponse>(
      `/api/players/usab/${encodeURIComponent(raw.slice(5))}`,
      { signal }
    );
  }
  if (raw.startsWith('club:')) {
    return fetchJson<PlayerDetailResponse>(
      `/api/players/club/${encodeURIComponent(raw.slice(5))}`,
      { signal }
    );
  }
  if (raw.startsWith('intl:')) {
    const rest = raw.slice(5);
    const colon = rest.indexOf(':');
    if (colon > 0) {
      const country = rest.slice(0, colon);
      const slug = rest.slice(colon + 1);
      return fetchJson<PlayerDetailResponse>(
        `/api/players/intl/${encodeURIComponent(country)}/${encodeURIComponent(slug)}`,
        { signal }
      );
    }
  }
  return fetchJson<PlayerDetailResponse>(`/api/players/${encodeURIComponent(raw)}`, { signal });
}

export function searchPlayers(
  q: string,
  set: RatingSet,
  discipline: Discipline,
  limit = 12,
  signal?: AbortSignal
): Promise<PlayerSearchItem[]> {
  const qs = new URLSearchParams({
    q,
    set,
    discipline,
    limit: String(limit),
  });
  return fetchJson<PlayerSearchItem[]>(`/api/players/search?${qs.toString()}`, { signal });
}

export function predictMatchup(
  body: {
    set: RatingSet;
    discipline: Discipline;
    team_a: number[];
    team_b: number[];
  },
  signal?: AbortSignal
): Promise<PredictResponse> {
  return fetchJson<PredictResponse>('/api/predict', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
    signal,
  });
}

export function fmtOrdinal(n: number): string {
  return n.toFixed(1);
}

export function fmtDelta(n: number): string {
  if (Math.abs(n) < 0.05) return '0.0';
  const sign = n > 0 ? '+' : '';
  return `${sign}${n.toFixed(1)}`;
}

export function deltaClass(n: number | null | undefined): string {
  if (n === null || n === undefined || Math.abs(n) < 0.05) return 'delta-zero';
  return n > 0 ? 'delta-pos' : 'delta-neg';
}
