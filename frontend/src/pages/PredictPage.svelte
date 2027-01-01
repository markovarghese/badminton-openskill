<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import DualRatingChart, { type H2hChartMarker } from '../components/DualRatingChart.svelte';
  import InfoTip from '../components/InfoTip.svelte';
  import {
    deltaClass,
    fmtDelta,
    fmtOrdinal,
    getPlayerDetail,
    isAbortError,
    isRateLimited,
    predictMatchup,
    searchPlayers,
    type CommonOpponent,
    type CommonOpponentMatch,
    type Discipline,
    type MetaResponse,
    type PlayerDetailResponse,
    type PlayerSearchItem,
    type PredictPlayerBreakdown,
    type PredictResponse,
    type RatingSet,
  } from '../lib/api';
  import { handleLinkClick, router } from '../lib/router.svelte';

  type Ladder = `${RatingSet}_${Discipline}`;
  /** A player in a slot or dropdown, with the ladder (set + discipline) their rating is for. */
  type SlotPlayer = PlayerSearchItem & { ladder: Ladder };

  interface Props {
    meta?: MetaResponse | null;
  }

  let { meta = null }: Props = $props();
  let provMin = $derived(meta?.openskill.provisional_min_matches ?? 5);
  let hasClubData = $derived((meta?.club_matches_count ?? 0) > 0);

  const initQs = router.queryParams();
  let ratingSet = $state<RatingSet>(initQs.get('set') === 'club' ? 'club' : 'usab');
  let discipline = $state<Discipline>(initQs.get('discipline') === 'doubles' ? 'doubles' : 'singles');
  let scoreFormat = $state<'15' | '21'>(initQs.get('format') === '21' ? '21' : '15');

  let teamA = $state<(SlotPlayer | null)[]>([null, null]);
  let teamB = $state<(SlotPlayer | null)[]>([null, null]);

  let queriesA = $state<string[]>(['', '']);
  let queriesB = $state<string[]>(['', '']);
  let resultsA = $state<SlotPlayer[][]>([[], []]);
  let resultsB = $state<SlotPlayer[][]>([[], []]);
  let searchingSlot = $state<string | null>(null);
  let openSlot = $state<string | null>(null);
  let activeOptIdx = $state<number>(-1);
  let pickerEl = $state<HTMLElement | null>(null);

  let prediction = $state<PredictResponse | null>(null);
  let predictError = $state<string | null>(null);
  // Shown in place of "No players found" when a search fails (e.g. rate limited).
  let searchError = $state<string | null>(null);
  // Shown when a shared matchup link couldn't load its players for a reason other than a bad key.
  let hydrateError = $state<string | null>(null);
  // True while a shared link's players are loading (first load, Back/Forward or Retry).
  let linkLoading = $state(false);
  // Shown when a partial matchup's ratings couldn't be updated after switching ladders.
  let refreshError = $state<string | null>(null);
  let refreshNonce = $state(0);
  let predicting = $state(false);
  let hydratedFromUrl = $state(false);

  // H2H & Common Opponents UI state
  let doublesH2hMode = $state<'exact' | 'all'>('all');
  let showAllDirectMatches = $state(false);
  let commonTimeframe = $state<'all' | '1y' | '6m'>('all');
  let showAllCommon = $state(false);
  let expandedOpponents = $state<Record<number, boolean>>({});
  let reloadNonce = $state(0);

  let slotCount = $derived(discipline === 'singles' ? 1 : 2);
  let ladder = $derived<Ladder>(`${ratingSet}_${discipline}`);
  let visibleSlots = $derived([...teamA.slice(0, slotCount), ...teamB.slice(0, slotCount)]);
  // Some players picked, but not all. Complete matchups get their ratings from /api/predict.
  let isPartial = $derived(visibleSlots.some((p) => p !== null) && visibleSlots.includes(null));
  let hasStaleSlot = $derived(visibleSlots.some((p) => p !== null && p.ladder !== ladder));

  function parseKeyList(raw: string | null): string[] {
    if (!raw) return [];
    return raw
      .split(',')
      .map((s) => s.trim())
      .filter((s) => s.length > 0)
      .slice(0, 2);
  }

  function toSlotPlayer(detail: PlayerDetailResponse, forLadder: Ladder): SlotPlayer {
    const card = detail.ratings[forLadder];
    const os = meta?.openskill;
    const defaultMu = os?.mu ?? 25;
    const defaultSig = os?.sigma ?? 25 / 3;
    const intlMu = os?.international_mu ?? 25;
    const intlSig = os?.international_sigma ?? 25 / 3;
    const defaultOrd =
      (os?.ordinal_target ?? 1500) +
      (os?.ordinal_alpha ?? 20) * (defaultMu - (os?.ordinal_z ?? 3) * defaultSig);
    const intlOrd =
      (os?.ordinal_target ?? 1500) +
      (os?.ordinal_alpha ?? 20) * (intlMu - (os?.ordinal_z ?? 3) * intlSig);
    return {
      player_id: detail.player_id,
      player_key: detail.player_key,
      player_url: detail.player_url,
      usab_id: detail.usab_id,
      name: detail.name,
      clubs: detail.clubs,
      states: detail.states,
      country: detail.country,
      is_international: detail.is_international,
      ordinal: card?.ordinal ?? (detail.is_international ? intlOrd : defaultOrd),
      mu: card?.mu ?? (detail.is_international ? intlMu : defaultMu),
      sigma: card?.sigma ?? (detail.is_international ? intlSig : defaultSig),
      matches_played: card?.matches_played ?? 0,
      is_provisional: card?.is_provisional ?? true,
      ladder: forLadder,
    };
  }

  // The shared link's player key for each slot, or null once the visitor has changed that slot
  // themselves, so a slow load or Retry never replaces their choice.
  let linkKeysA: (string | null)[] = [null, null];
  let linkKeysB: (string | null)[] = [null, null];

  let hydrateSeq = 0;
  let hydrateAbort: AbortController | null = null;

  /** Reset the page to the current URL, then load its players. */
  function hydrateFromCurrentUrl() {
    const qs = router.queryParams();
    ratingSet = qs.get('set') === 'club' && (meta === null || hasClubData) ? 'club' : 'usab';
    discipline = qs.get('discipline') === 'doubles' ? 'doubles' : 'singles';
    scoreFormat = qs.get('format') === '21' ? '21' : '15';
    const maxSlots = discipline === 'singles' ? 1 : 2;
    const aInit = parseKeyList(qs.get('a')).slice(0, maxSlots);
    const bInit = parseKeyList(qs.get('b')).slice(0, maxSlots);
    linkKeysA = [aInit[0] ?? null, aInit[1] ?? null];
    linkKeysB = [bInit[0] ?? null, bInit[1] ?? null];

    teamA = [null, null];
    teamB = [null, null];
    queriesA = ['', ''];
    queriesB = ['', ''];
    clearResults();
    prediction = null;
    openSlot = null;
    activeOptIdx = -1;
    loadLinkPlayers();
  }

  /** Load the link's players into the slots that are still empty. Retry calls this again. */
  async function loadLinkPlayers() {
    hydrateAbort?.abort();
    const controller = new AbortController();
    hydrateAbort = controller;
    const mySeq = ++hydrateSeq;
    hydrateError = null;
    linkLoading = true;

    const keys = [
      ...linkKeysA.filter((_, idx) => teamA[idx] === null),
      ...linkKeysB.filter((_, idx) => teamB[idx] === null),
    ].filter((k) => k !== null);
    const loaded = new Map<string, PlayerDetailResponse>();
    const limited = new Map<string, string>();
    await Promise.all(
      [...new Set(keys)].map(async (k) => {
        try {
          loaded.set(k, await getPlayerDetail(k, controller.signal));
        } catch (e) {
          // An unknown player key just leaves the slot empty; being rate limited keeps the shared
          // link intact and offers Retry.
          if (isRateLimited(e)) limited.set(k, e.message);
        }
      })
    );
    if (mySeq !== hydrateSeq || controller.signal.aborted) return;

    // The visitor may have picked players, swapped sides or switched ladders in the meantime, so
    // fill only what's still waiting for the link, using the ladder that's selected now.
    const nextA = [...teamA];
    const nextB = [...teamB];
    const picked = [...nextA, ...nextB].filter((p) => p !== null);
    const pickedKeys = new Set(picked.map((p) => p.player_key));
    const seenIds = new Set(picked.map((p) => p.player_id));
    let limitedMsg: string | null = null;
    const fill = (team: (SlotPlayer | null)[], linkKeys: (string | null)[], queries: string[]) => {
      for (let idx = 0; idx < slotCount; idx++) {
        const key = linkKeys[idx];
        if (key === null || team[idx] !== null || pickedKeys.has(key)) continue;
        limitedMsg ??= limited.get(key) ?? null;
        const detail = loaded.get(key);
        if (!detail || seenIds.has(detail.player_id)) continue;
        seenIds.add(detail.player_id);
        team[idx] = toSlotPlayer(detail, ladder);
        queries[idx] = detail.name;
      }
    };
    fill(nextA, linkKeysA, queriesA);
    fill(nextB, linkKeysB, queriesB);
    // Reassigning an unchanged team would repeat the prediction request.
    if (nextA.some((p, idx) => p !== teamA[idx])) teamA = nextA;
    if (nextB.some((p, idx) => p !== teamB[idx])) teamB = nextB;
    linkLoading = false;
    // If any player was rate limited, show the ones that loaded but leave `hydratedFromUrl` off
    // so the URL keeps the full shared matchup for Retry or a reload.
    hydrateError = limitedMsg;
    hydratedFromUrl = limitedMsg === null;
  }

  /** The visitor changed the matchup themselves, so the old link's error no longer applies. */
  function leaveLinkError() {
    if (hydrateError === null) return;
    hydrateError = null;
    hydratedFromUrl = true;
  }

  /** The visitor is filling this slot themselves, so a link that's still loading must skip it. */
  function releaseLinkSlot(side: 'A' | 'B', idx: number) {
    if (side === 'A') linkKeysA[idx] = null;
    else linkKeysB[idx] = null;
  }

  onMount(() => {
    hydrateFromCurrentUrl();
    const onDocPointerDown = (e: PointerEvent) => {
      if (openSlot && pickerEl && e.target instanceof Node && !pickerEl.contains(e.target)) {
        openSlot = null;
        activeOptIdx = -1;
      }
    };
    window.addEventListener('pointerdown', onDocPointerDown);
    return () => {
      window.removeEventListener('pointerdown', onDocPointerDown);
      if (searchTimer) window.clearTimeout(searchTimer);
      searchAbort?.abort();
      hydrateAbort?.abort();
    };
  });

  // Re-hydrate on explicit nav clicks (e.g., clicking "Matchup Predictor" to reset) or Back/Forward
  let lastNavVersion = router.navVersion;
  $effect(() => {
    const nv = router.navVersion;
    if (nv !== lastNavVersion) {
      lastNavVersion = nv;
      hydratedFromUrl = false;
      hydrateFromCurrentUrl();
    }
  });

  // Coerce `?set=club` back to `usab` when no active club matches exist
  $effect(() => {
    if (meta !== null && !hasClubData && ratingSet === 'club') {
      ratingSet = 'usab';
    }
  });

  // Update a partial matchup's ratings when they're for another ladder than the one selected, e.g.
  // after switching USAB/Club or Singles/Doubles, or clearing a player after such a switch.
  $effect(() => {
    void refreshNonce;
    const forLadder = ladder;
    refreshError = null;
    if (linkLoading || !isPartial) return;
    const keys = untrack(() =>
      visibleSlots.flatMap((p) => (p && p.ladder !== forLadder ? [p.player_key] : []))
    );

    const controller = new AbortController();
    let failedMsg: string | null = null;
    const refresh = async (key: string) => {
      try {
        const fresh = toSlotPlayer(await getPlayerDetail(key, controller.signal), forLadder);
        if (controller.signal.aborted) return;
        for (const team of [teamA, teamB]) {
          const idx = team.findIndex((p) => p?.player_id === fresh.player_id);
          if (idx >= 0) team[idx] = fresh;
        }
      } catch (e) {
        failedMsg = e instanceof Error ? e.message : String(e);
      }
    };
    Promise.all(keys.map(refresh)).then(() => {
      // Slots that failed hide their old rating (see slotStats) until Retry or the next change.
      if (!controller.signal.aborted) refreshError = failedMsg;
    });
    return () => controller.abort();
  });

  function selectRatingSet(next: RatingSet) {
    leaveLinkError();
    ratingSet = next;
    clearResults();
    openSlot = null;
    activeOptIdx = -1;
  }

  /** Search results carry ratings for the ladder they were fetched for, so drop them on a switch. */
  function clearResults() {
    resultsA = [[], []];
    resultsB = [[], []];
  }

  function selectDiscipline(next: Discipline) {
    if (next === 'singles' && discipline === 'doubles') {
      teamA[1] = null;
      teamB[1] = null;
      queriesA[1] = '';
      queriesB[1] = '';
      releaseLinkSlot('A', 1);
      releaseLinkSlot('B', 1);
    }
    leaveLinkError();
    discipline = next;
    clearResults();
    openSlot = null;
    activeOptIdx = -1;
  }

  let searchTimer: number | null = null;
  let searchSeq = 0;
  let searchAbort: AbortController | null = null;

  function scheduleSearch(side: 'A' | 'B', idx: number, q: string, immediate = false) {
    const slotId = `${side}${idx}`;
    if (openSlot !== slotId) activeOptIdx = -1;
    openSlot = slotId;
    if (searchTimer) {
      window.clearTimeout(searchTimer);
      searchTimer = null;
    }

    const execute = async () => {
      searchAbort?.abort();
      const controller = new AbortController();
      searchAbort = controller;
      const mySeq = ++searchSeq;
      searchingSlot = slotId;
      try {
        const forLadder = ladder;
        const found = await searchPlayers(q, ratingSet, discipline, 12, controller.signal);
        const items = found.map((p) => ({ ...p, ladder: forLadder }));
        if (mySeq !== searchSeq || openSlot !== slotId) return;
        if (side === 'A') resultsA[idx] = items;
        else resultsB[idx] = items;
        searchError = null;
        activeOptIdx = -1;
      } catch (e) {
        if (isAbortError(e)) return;
        if (mySeq !== searchSeq) return;
        if (side === 'A') resultsA[idx] = [];
        else resultsB[idx] = [];
        searchError = e instanceof Error ? e.message : String(e);
        activeOptIdx = -1;
      } finally {
        if (mySeq === searchSeq) searchingSlot = null;
      }
    };

    if (immediate) {
      execute();
    } else {
      searchTimer = window.setTimeout(execute, 200);
    }
  }

  function handleSlotKeydown(e: KeyboardEvent, side: 'A' | 'B', idx: number) {
    const slotId = `${side}${idx}`;
    const list = side === 'A' ? resultsA[idx] : resultsB[idx];
    if (e.key === 'Escape' || e.key === 'Tab') {
      openSlot = null;
      activeOptIdx = -1;
      return;
    }
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp' || e.key === 'Home' || e.key === 'End') {
      if (openSlot !== slotId) {
        scheduleSearch(side, idx, side === 'A' ? queriesA[idx] : queriesB[idx], true);
        return;
      }
      if (list.length === 0) return;
      e.preventDefault();
      const enabledIndices = list
        .map((item, i) => (isAlreadySelectedElsewhere(item.player_id, side, idx) ? -1 : i))
        .filter((i) => i >= 0);
      if (enabledIndices.length === 0) return;
      if (e.key === 'Home') {
        activeOptIdx = enabledIndices[0];
      } else if (e.key === 'End') {
        activeOptIdx = enabledIndices[enabledIndices.length - 1];
      } else if (e.key === 'ArrowDown') {
        const curPos = enabledIndices.indexOf(activeOptIdx);
        activeOptIdx = enabledIndices[(curPos + 1) % enabledIndices.length];
      } else {
        const curPos = enabledIndices.indexOf(activeOptIdx);
        activeOptIdx =
          curPos <= 0 ? enabledIndices[enabledIndices.length - 1] : enabledIndices[curPos - 1];
      }
      return;
    }
    if (e.key === 'Enter' && openSlot === slotId && activeOptIdx >= 0 && activeOptIdx < list.length) {
      const candidate = list[activeOptIdx];
      if (!isAlreadySelectedElsewhere(candidate.player_id, side, idx)) {
        e.preventDefault();
        pickPlayer(side, idx, candidate);
      }
    }
  }

  function isAlreadySelectedElsewhere(playerId: number, side: 'A' | 'B', idx: number): boolean {
    for (let i = 0; i < slotCount; i++) {
      if (!(side === 'A' && i === idx) && teamA[i]?.player_id === playerId) return true;
      if (!(side === 'B' && i === idx) && teamB[i]?.player_id === playerId) return true;
    }
    return false;
  }

  function pickPlayer(side: 'A' | 'B', idx: number, p: SlotPlayer) {
    if (isAlreadySelectedElsewhere(p.player_id, side, idx)) return;
    leaveLinkError();
    releaseLinkSlot(side, idx);
    // Picked from results that were fetched before a ladder switch.
    if (p.ladder !== ladder) refreshNonce += 1;
    if (side === 'A') {
      teamA[idx] = p;
      queriesA[idx] = p.name;
      resultsA[idx] = [];
    } else {
      teamB[idx] = p;
      queriesB[idx] = p.name;
      resultsB[idx] = [];
    }
    searchAbort?.abort();
    openSlot = null;
    activeOptIdx = -1;
  }

  function clearSlot(side: 'A' | 'B', idx: number) {
    leaveLinkError();
    releaseLinkSlot(side, idx);
    if (side === 'A') {
      teamA[idx] = null;
      queriesA[idx] = '';
      resultsA[idx] = [];
    } else {
      teamB[idx] = null;
      queriesB[idx] = '';
      resultsB[idx] = [];
    }
    prediction = null;
    openSlot = null;
    activeOptIdx = -1;
  }

  function swapSides() {
    leaveLinkError();
    const prevA = [...teamA];
    const prevQA = [...queriesA];
    teamA = [...teamB];
    queriesA = [...queriesB];
    teamB = prevA;
    queriesB = prevQA;
    [linkKeysA, linkKeysB] = [linkKeysB, linkKeysA];
    openSlot = null;
    activeOptIdx = -1;
  }

  let predictSeq = 0;

  // Sync shareable URL query params (including ?format=21 only when non-default)
  // without re-fetching /api/predict when switching scoring format client-side.
  $effect(() => {
    const aPicked = teamA.slice(0, slotCount).filter((p): p is SlotPlayer => p !== null);
    const bPicked = teamB.slice(0, slotCount).filter((p): p is SlotPlayer => p !== null);
    if (hydratedFromUrl) {
      router.replaceQuery({
        set: hasClubData && ratingSet !== 'usab' ? ratingSet : null,
        discipline: discipline !== 'singles' ? discipline : null,
        format: scoreFormat === '21' ? '21' : null,
        a: aPicked.length > 0 ? aPicked.map((p) => p.player_key).join(',') : null,
        b: bPicked.length > 0 ? bPicked.map((p) => p.player_key).join(',') : null,
      });
    }
  });

  $effect(() => {
    void reloadNonce;
    const aPicked = teamA.slice(0, slotCount).filter((p): p is SlotPlayer => p !== null);
    const bPicked = teamB.slice(0, slotCount).filter((p): p is SlotPlayer => p !== null);
    const aIds = aPicked.map((p) => p.player_id);
    const bIds = bPicked.map((p) => p.player_id);

    if (aIds.length !== slotCount || bIds.length !== slotCount) {
      predictSeq += 1;
      prediction = null;
      predictError = null;
      predicting = false;
      return;
    }

    const controller = new AbortController();
    const mySeq = ++predictSeq;
    predicting = true;
    predictError = null;
    expandedOpponents = {};
    showAllDirectMatches = false;
    showAllCommon = false;

    predictMatchup(
      {
        set: ratingSet,
        discipline,
        team_a: aIds,
        team_b: bIds,
      },
      controller.signal
    )
      .then((res) => {
        if (mySeq !== predictSeq) return;
        prediction = res;
        const hasExact = res.direct_matches.some((m) => m.is_exact_matchup);
        doublesH2hMode = hasExact ? 'exact' : 'all';
      })
      .catch((e) => {
        if (isAbortError(e)) return;
        if (mySeq !== predictSeq) return;
        prediction = null;
        predictError = e instanceof Error ? e.message : String(e);
      })
      .finally(() => {
        if (mySeq === predictSeq) predicting = false;
      });

    return () => controller.abort();
  });

  function qualityLabel(draw: number, maxWin: number, disc: Discipline): string {
    if (maxWin < 0.57) return 'Toss-Up Thriller';
    if (maxWin < 0.68) return 'Competitive Matchup';
    if (maxWin < 0.82) return 'Clear Favorite';
    const closeDrawThreshold = disc === 'doubles' ? 0.08 : 0.15;
    return draw > closeDrawThreshold ? 'Solid Favorite' : 'Heavy Favorite';
  }

  // Roughly the 25th and 62nd percentiles of live singles σ among active, non-provisional
  // players (docs/TUNING_REPORT.md, section 5).
  const CONFIDENCE_HIGH_MAX_SIGMA = 7.1;
  const CONFIDENCE_MEDIUM_MAX_SIGMA = 8.0;

  function confidenceInfo(sigma: number, isProv: boolean): { label: string; cls: string } {
    if (isProv) return { label: 'Provisional', cls: 'conf-low' };
    if (sigma <= CONFIDENCE_HIGH_MAX_SIGMA) return { label: 'High', cls: 'conf-high' };
    if (sigma <= CONFIDENCE_MEDIUM_MAX_SIGMA) return { label: 'Medium', cls: 'conf-med' };
    return { label: 'Low', cls: 'conf-low' };
  }

  // Round four set-outcome probabilities to 1 decimal percentage while locking
  // A(2-0) + A(2-1) === headline A% and B(1-2) + B(0-2) === headline B% (total === 100.0%).
  function roundCoherentSetPcts(
    aTenths: number,
    bTenths: number,
    a20Prob: number,
    b20Prob: number
  ): [string, string, string, string] {
    const a20 = Math.max(0, Math.min(aTenths, Math.round(a20Prob * 1000)));
    const a21 = aTenths - a20;
    const b20 = Math.max(0, Math.min(bTenths, Math.round(b20Prob * 1000)));
    const b21 = bTenths - b20;
    return [
      (a20 / 10).toFixed(1),
      (a21 / 10).toFixed(1),
      (b21 / 10).toFixed(1),
      (b20 / 10).toFixed(1),
    ];
  }

  function topPctText(rank: number | null, total: number): string | null {
    if (!rank || total <= 0) return null;
    const pct = (rank / total) * 100;
    if (pct > 50) return null;
    return pct < 1 ? 'Top 1%' : `Top ${Math.ceil(pct)}%`;
  }

  function fmtWinPct(wins: number, losses: number): string {
    const tot = wins + losses;
    if (tot === 0) return '—';
    return `${Math.round((wins / tot) * 100)}%`;
  }

  function playerAffiliation(p: PredictPlayerBreakdown): string {
    const parts: string[] = [];
    parts.push(p.age_group === 'open' ? 'Open' : p.age_group);
    if (p.clubs.length > 0) parts.push(p.clubs[0]);
    if (p.states.length > 0) parts.push(p.states[0]);
    else if (p.is_international && p.country) parts.push(p.country);
    return parts.join(' · ');
  }

  function slotStats(picked: SlotPlayer) {
    // Matched by player, not by slot: after a swap the prediction still has the old order until the
    // new one arrives.
    const live =
      prediction && prediction.set === ratingSet && prediction.discipline === discipline
        ? [...prediction.team_a_players, ...prediction.team_b_players].find(
            (p) => p.player_id === picked.player_id
          )
        : undefined;
    // A rating for another ladder is hidden rather than shown as if it were for this one.
    return live ?? (picked.ladder === ladder ? picked : null);
  }

  let ladderLabel = $derived(
    `${ratingSet === 'usab' ? 'USAB' : 'USAB + Club'} ${discipline === 'singles' ? 'Singles' : 'Doubles'}`
  );

  let predSummary = $derived.by(() => {
    if (!prediction) return null;
    const aTenths = Math.max(0, Math.min(1000, Math.round(prediction.team_a_win_prob * 1000)));
    const bTenths = 1000 - aTenths;
    return {
      pA: prediction.team_a_win_prob * 100,
      pB: prediction.team_b_win_prob * 100,
      aTenths,
      bTenths,
      pAStr: (aTenths / 10).toFixed(1),
      pBStr: (bTenths / 10).toFixed(1),
      maxP: Math.max(prediction.team_a_win_prob, prediction.team_b_win_prob),
      labelA: prediction.team_a_players.map((p) => p.name).join(' / '),
      labelB: prediction.team_b_players.map((p) => p.name).join(' / '),
    };
  });

  /**
   * Win probability follows μ, but displayed ratings subtract 3σ, so the favored side can have
   * the lower (combined) rating. Explains that case; null when the two agree.
   */
  let lowerRatedFavoriteNote = $derived.by(() => {
    if (!prediction || !predSummary || predSummary.aTenths === 500) return null;
    const aFavored = predSummary.aTenths > 500;
    const fav = aFavored ? prediction.team_a_players : prediction.team_b_players;
    const other = aFavored ? prediction.team_b_players : prediction.team_a_players;
    const shownRating = (players: PredictPlayerBreakdown[]) =>
      players.reduce((sum, p) => sum + Math.round(p.ordinal * 10), 0);
    if (shownRating(fav) >= shownRating(other)) return null;

    const favName = aFavored ? predSummary.labelA : predSummary.labelB;
    if (prediction.discipline === 'doubles') {
      return `${favName} have the higher estimated skill, but a lower combined rating because the model is less certain about them.`;
    }
    const reason =
      fav[0].matches_played < other[0].matches_played
        ? `of fewer rated matches (${fav[0].matches_played} vs. ${other[0].matches_played})`
        : 'the model is less certain about them';
    return `${favName} has the higher estimated skill, but a lower rating because ${reason}.`;
  });

  let activeProjection = $derived.by(() => {
    if (!prediction || !predSummary) return null;
    const proj = scoreFormat === '21' ? prediction.expected_score.pt21 : prediction.expected_score.pt15;
    const sp = proj.set_probs;
    const [pctA20, pctA21, pctB21, pctB20] = roundCoherentSetPcts(
      predSummary.aTenths,
      predSummary.bTenths,
      sp.a_2_0,
      sp.b_2_0
    );
    const target = proj.target_points;
    const typLoser = Math.round(proj.expected_loser_pts);
    const lowLoser = Math.round(proj.loser_pts_p25);
    const highLoser = Math.round(proj.loser_pts_p75);
    const favName =
      predSummary.aTenths === 500
        ? null
        : proj.favorite_side === 'A'
          ? predSummary.labelA
          : proj.favorite_side === 'B'
            ? predSummary.labelB
            : null;
    return {
      proj,
      hasProvisional: prediction.expected_score.has_provisional_player,
      target,
      typLoser,
      lowLoser,
      highLoser,
      favName,
      rows: [
        { key: 'a20', label: '2–0', side: 'A', pct: pctA20, width: sp.a_2_0 * 100, cls: 'set-a-20' },
        { key: 'a21', label: '2–1', side: 'A', pct: pctA21, width: sp.a_2_1 * 100, cls: 'set-a-21' },
        { key: 'b21', label: '1–2', side: 'B', pct: pctB21, width: sp.b_2_1 * 100, cls: 'set-b-21' },
        { key: 'b20', label: '0–2', side: 'B', pct: pctB20, width: sp.b_2_0 * 100, cls: 'set-b-20' },
      ],
    };
  });

  let singlesContext = $derived.by(() => {
    if (!prediction || prediction.discipline !== 'singles') return null;
    const pA = prediction.team_a_players[0];
    const pB = prediction.team_b_players[0];
    const sA = prediction.rating_stakes.team_a[0];
    const sB = prediction.rating_stakes.team_b[0];
    if (!pA || !pB || !sA || !sB) return null;
    return {
      pA,
      pB,
      sA,
      sB,
      confA: confidenceInfo(pA.sigma, pA.is_provisional),
      confB: confidenceInfo(pB.sigma, pB.is_provisional),
    };
  });

  let doublesBreakdowns = $derived.by(() => {
    if (!prediction || prediction.discipline !== 'doubles') return null;
    return {
      teamA: prediction.team_a_players.map((p) => ({
        p,
        conf: confidenceInfo(p.sigma, p.is_provisional),
      })),
      teamB: prediction.team_b_players.map((p) => ({
        p,
        conf: confidenceInfo(p.sigma, p.is_provisional),
      })),
    };
  });

  let exactDirectMatches = $derived(
    prediction ? prediction.direct_matches.filter((m) => m.is_exact_matchup) : []
  );

  let filteredDirectMatches = $derived.by(() => {
    if (!prediction) return [];
    if (prediction.discipline === 'singles') return prediction.direct_matches;
    return doublesH2hMode === 'exact' ? exactDirectMatches : prediction.direct_matches;
  });

  let visibleDirectMatches = $derived(
    showAllDirectMatches ? filteredDirectMatches : filteredDirectMatches.slice(0, 10)
  );

  let h2hChartMarkers = $derived<H2hChartMarker[]>(
    prediction && prediction.discipline === 'singles'
      ? prediction.direct_matches
          .filter((m) => m.status === 'completed' || m.status === 'retired')
          .map((m) => ({
            date: m.played_date,
            winner: m.winner_team,
            score: m.raw_score,
            event: m.event_name,
          }))
      : []
  );

  interface FilteredCommonRow {
    opponent: CommonOpponent['opponent'];
    oppConf: { label: string; cls: string };
    aMatches: CommonOpponentMatch[];
    bMatches: CommonOpponentMatch[];
    aWins: number;
    aLosses: number;
    bWins: number;
    bLosses: number;
  }

  let commonTimeframeLabel = $derived(
    commonTimeframe === '1y' ? 'past yr' : commonTimeframe === '6m' ? 'past 6m' : ''
  );

  let commonCutoffIso = $derived.by(() => {
    if (commonTimeframe === 'all' || !prediction) return '';
    let latestMs = 0;
    for (const pt of prediction.team_a_history)
      latestMs = Math.max(latestMs, Date.parse(`${pt.played_date}T00:00:00Z`));
    for (const pt of prediction.team_b_history)
      latestMs = Math.max(latestMs, Date.parse(`${pt.played_date}T00:00:00Z`));
    for (const co of prediction.common_opponents) {
      for (const m of co.a_matches)
        latestMs = Math.max(latestMs, Date.parse(`${m.played_date}T00:00:00Z`));
      for (const m of co.b_matches)
        latestMs = Math.max(latestMs, Date.parse(`${m.played_date}T00:00:00Z`));
    }
    const base = new Date(latestMs || Date.parse(`${prediction.as_of_date}T00:00:00Z`));
    if (commonTimeframe === '1y') base.setUTCFullYear(base.getUTCFullYear() - 1);
    else if (commonTimeframe === '6m') base.setUTCMonth(base.getUTCMonth() - 6);
    return base.toISOString().slice(0, 10);
  });

  let filteredCommonOpponents = $derived.by<FilteredCommonRow[]>(() => {
    if (!prediction || prediction.discipline !== 'singles') return [];
    const cutoff = commonCutoffIso;
    const rows: FilteredCommonRow[] = [];
    for (const co of prediction.common_opponents) {
      const aMatches = cutoff ? co.a_matches.filter((m) => m.played_date >= cutoff) : co.a_matches;
      const bMatches = cutoff ? co.b_matches.filter((m) => m.played_date >= cutoff) : co.b_matches;
      if (aMatches.length === 0 || bMatches.length === 0) continue;
      let aWins = 0;
      let aLosses = 0;
      for (const m of aMatches) {
        if (m.won) aWins += 1;
        else aLosses += 1;
      }
      let bWins = 0;
      let bLosses = 0;
      for (const m of bMatches) {
        if (m.won) bWins += 1;
        else bLosses += 1;
      }
      rows.push({
        opponent: co.opponent,
        oppConf: confidenceInfo(co.opponent.sigma, co.opponent.is_provisional),
        aMatches,
        bMatches,
        aWins,
        aLosses,
        bWins,
        bLosses,
      });
    }
    return rows;
  });

  let commonTotals = $derived.by(() => {
    let aWins = 0;
    let aLosses = 0;
    let bWins = 0;
    let bLosses = 0;
    for (const r of filteredCommonOpponents) {
      aWins += r.aWins;
      aLosses += r.aLosses;
      bWins += r.bWins;
      bLosses += r.bLosses;
    }
    return { aWins, aLosses, bWins, bLosses };
  });

  let visibleCommonOpponents = $derived(
    showAllCommon ? filteredCommonOpponents : filteredCommonOpponents.slice(0, 12)
  );

  function toggleCommonExpand(oppId: number) {
    expandedOpponents = {
      ...expandedOpponents,
      [oppId]: !expandedOpponents[oppId],
    };
  }
</script>

{#snippet ratingText(p: Pick<SlotPlayer, 'ordinal' | 'mu' | 'sigma' | 'matches_played'>)}
  Rating {fmtOrdinal(p.ordinal)} (μ {p.mu.toFixed(2)} ± σ {p.sigma.toFixed(2)}, {p.matches_played} matches)
{/snippet}

{#snippet slotRating(picked: SlotPlayer, stats: ReturnType<typeof slotStats>)}
  <div class="selected-meta mono">
    {#if stats}
      <span>{@render ratingText(stats)}</span>
    {:else}
      <!-- The slot's stored rating is invisible and only keeps the line's height, as it wraps on phones. -->
      <span class="rating-spacer" aria-hidden="true">{@render ratingText(picked)}</span>
      <span>{refreshError || predictError ? 'Rating unavailable' : 'Loading rating…'}</span>
    {/if}
  </div>
{/snippet}

<div class="page-header">
  <div>
    <h1 class="page-title">Head-to-Head &amp; Matchup Predictor</h1>
    <p class="page-subtitle">
      Compare win probability, rating stakes, head-to-head history, and common opponents (higher
      ratings indicate stronger players).
    </p>
  </div>

  <div class="toggles-group">
    {#if hasClubData}
      <div class="toggle-with-tip">
        <div class="segmented" role="group" aria-label="Rating set">
          <button type="button" aria-pressed={ratingSet === 'usab'} class={{ active: ratingSet === 'usab' }} onclick={() => selectRatingSet('usab')}>USAB Only</button>
          <button type="button" aria-pressed={ratingSet === 'club'} class={{ active: ratingSet === 'club' }} onclick={() => selectRatingSet('club')}>
            + Club Matches
          </button>
        </div>
        <InfoTip
          align="right"
          label="About USAB Only vs + Club Matches"
          text="USAB Only rates official USAB tournaments from 16feathers.org. + Club Matches adds local club ladder and challenge matches on the same rating scale."
        />
      </div>
    {/if}

    <div class="segmented" role="group" aria-label="Discipline">
      <button type="button" aria-pressed={discipline === 'singles'} class={{ active: discipline === 'singles' }} onclick={() => selectDiscipline('singles')}>
        1v1 Singles
      </button>
      <button type="button" aria-pressed={discipline === 'doubles'} class={{ active: discipline === 'doubles' }} onclick={() => selectDiscipline('doubles')}>
        2v2 Doubles
      </button>
    </div>
  </div>
</div>

<div class="picker-grid" style="margin-bottom: 18px;" bind:this={pickerEl}>
  <div class="card">
    <h2 class="team-heading team-a-title">Team A</h2>
    {#each Array.from({ length: slotCount }, (_, i) => i) as idx}
      <div class="slot-wrap">
        <label class="slot-label" for="team-a-{idx}">
          {slotCount === 1 ? 'Player A' : `Player A${idx + 1}`}
        </label>
        <div class="slot-input-row">
          <input
            id="team-a-{idx}"
            class="input"
            style="width: 100%;"
            role="combobox"
            aria-autocomplete="list"
            aria-expanded={openSlot === `A${idx}`}
            aria-controls="dropdown-a-{idx}"
            aria-activedescendant={openSlot === `A${idx}` && activeOptIdx >= 0 ? `opt-a-${idx}-${activeOptIdx}` : undefined}
            placeholder="Type player name or USAB ID..."
            value={queriesA[idx]}
            onfocus={() => scheduleSearch('A', idx, queriesA[idx], true)}
            oninput={(e) => {
              const val = (e.currentTarget as HTMLInputElement).value;
              queriesA[idx] = val;
              if (linkLoading) releaseLinkSlot('A', idx);
              if (teamA[idx] && val !== teamA[idx]!.name) {
                teamA[idx] = null;
              }
              scheduleSearch('A', idx, val, false);
            }}
            onkeydown={(e) => handleSlotKeydown(e, 'A', idx)}
          />
          {#if teamA[idx] || queriesA[idx]}
            <button
              type="button"
              class="btn"
              onclick={() => clearSlot('A', idx)}
              aria-label="Clear {slotCount === 1 ? 'Player A' : `Player A${idx + 1}`}"
            >
              ✕
            </button>
          {/if}
        </div>
        {#if openSlot === `A${idx}`}
          <div id="dropdown-a-{idx}" class="dropdown" role="listbox">
            {#if resultsA[idx].length > 0}
              {#each resultsA[idx] as item, optIdx (item.player_id)}
                <button
                  id="opt-a-{idx}-{optIdx}"
                  type="button"
                  role="option"
                  aria-selected={teamA[idx]?.player_id === item.player_id}
                  class={['drop-item', { 'active-opt': activeOptIdx === optIdx }]}
                  disabled={isAlreadySelectedElsewhere(item.player_id, 'A', idx)}
                  onclick={() => pickPlayer('A', idx, item)}
                >
                  <span>
                    <strong>{item.name}</strong>
                    {#if item.usab_id}<span class="mono sub"> · {item.usab_id}</span>{/if}
                    {#if isAlreadySelectedElsewhere(item.player_id, 'A', idx)}
                      <span class="sub"> (selected)</span>
                    {/if}
                  </span>
                  <span class="mono ord-pill">{fmtOrdinal(item.ordinal)}</span>
                </button>
              {/each}
            {:else if searchingSlot === `A${idx}`}
              <div class="drop-empty">Searching…</div>
            {:else if searchError}
              <div class="drop-empty drop-error" role="alert">{searchError}</div>
            {:else}
              <div class="drop-empty">No players found</div>
            {/if}
          </div>
        {/if}
        {#if teamA[idx]}
          {@render slotRating(teamA[idx]!, slotStats(teamA[idx]!))}
        {/if}
      </div>
    {/each}
  </div>

  <div class="swap-col">
    <button
      type="button"
      class="btn swap-btn"
      title="Swap Team A and Team B"
      aria-label="Swap Team A and Team B"
      onclick={swapSides}
    >
      ⇄
    </button>
  </div>

  <div class="card">
    <h2 class="team-heading team-b-title">Team B</h2>
    {#each Array.from({ length: slotCount }, (_, i) => i) as idx}
      <div class="slot-wrap">
        <label class="slot-label" for="team-b-{idx}">
          {slotCount === 1 ? 'Player B' : `Player B${idx + 1}`}
        </label>
        <div class="slot-input-row">
          <input
            id="team-b-{idx}"
            class="input"
            style="width: 100%;"
            role="combobox"
            aria-autocomplete="list"
            aria-expanded={openSlot === `B${idx}`}
            aria-controls="dropdown-b-{idx}"
            aria-activedescendant={openSlot === `B${idx}` && activeOptIdx >= 0 ? `opt-b-${idx}-${activeOptIdx}` : undefined}
            placeholder="Type player name or USAB ID..."
            value={queriesB[idx]}
            onfocus={() => scheduleSearch('B', idx, queriesB[idx], true)}
            oninput={(e) => {
              const val = (e.currentTarget as HTMLInputElement).value;
              queriesB[idx] = val;
              if (linkLoading) releaseLinkSlot('B', idx);
              if (teamB[idx] && val !== teamB[idx]!.name) {
                teamB[idx] = null;
              }
              scheduleSearch('B', idx, val, false);
            }}
            onkeydown={(e) => handleSlotKeydown(e, 'B', idx)}
          />
          {#if teamB[idx] || queriesB[idx]}
            <button
              type="button"
              class="btn"
              onclick={() => clearSlot('B', idx)}
              aria-label="Clear {slotCount === 1 ? 'Player B' : `Player B${idx + 1}`}"
            >
              ✕
            </button>
          {/if}
        </div>
        {#if openSlot === `B${idx}`}
          <div id="dropdown-b-{idx}" class="dropdown" role="listbox">
            {#if resultsB[idx].length > 0}
              {#each resultsB[idx] as item, optIdx (item.player_id)}
                <button
                  id="opt-b-{idx}-{optIdx}"
                  type="button"
                  role="option"
                  aria-selected={teamB[idx]?.player_id === item.player_id}
                  class={['drop-item', { 'active-opt': activeOptIdx === optIdx }]}
                  disabled={isAlreadySelectedElsewhere(item.player_id, 'B', idx)}
                  onclick={() => pickPlayer('B', idx, item)}
                >
                  <span>
                    <strong>{item.name}</strong>
                    {#if item.usab_id}<span class="mono sub"> · {item.usab_id}</span>{/if}
                    {#if isAlreadySelectedElsewhere(item.player_id, 'B', idx)}
                      <span class="sub"> (selected)</span>
                    {/if}
                  </span>
                  <span class="mono ord-pill">{fmtOrdinal(item.ordinal)}</span>
                </button>
              {/each}
            {:else if searchingSlot === `B${idx}`}
              <div class="drop-empty">Searching…</div>
            {:else if searchError}
              <div class="drop-empty drop-error" role="alert">{searchError}</div>
            {:else}
              <div class="drop-empty">No players found</div>
            {/if}
          </div>
        {/if}
        {#if teamB[idx]}
          {@render slotRating(teamB[idx]!, slotStats(teamB[idx]!))}
        {/if}
      </div>
    {/each}
  </div>
</div>

{#if hydrateError}
  <div class="alert-error error-row" role="alert">
    <span>Couldn't load the players in this matchup link. {hydrateError}</span>
    <button type="button" class="btn" onclick={() => loadLinkPlayers()}>Retry</button>
  </div>
{/if}

{#if refreshError && hasStaleSlot}
  <div class="alert-error error-row" role="alert">
    <span>Couldn't update the ratings for this matchup. {refreshError}</span>
    <button type="button" class="btn" onclick={() => (refreshNonce += 1)}>Retry</button>
  </div>
{/if}

{#if predictError}
  <div class="alert-error error-row">
    <span>{predictError}</span>
    <button type="button" class="btn" onclick={() => (reloadNonce += 1)}>Retry</button>
  </div>
{/if}

{#if predicting && !prediction}
  <div class="card empty-pred">Calculating Head-to-Head analytics…</div>
{:else if prediction && predSummary}
  <!-- 1. Win Probability, Stakes & Mirrored Head-to-Head Summary -->
  <div class={['card', 'result-card', { refreshing: predicting }]} style="margin-bottom: 18px;">
    <div class="prob-header">
      <div class="prob-side-a">
        <div class="prob-team team-a-title">{predSummary.labelA}</div>
        <div class="prob-pct num" style="color: #0f766e;">{predSummary.pAStr}%</div>
      </div>

      <div class="quality-center">
        <span class="badge badge-info-pill">
          {qualityLabel(prediction.draw_quality, predSummary.maxP, prediction.discipline)}
        </span>
        <div class="quality-num mono">
          Match Competitiveness: {(prediction.draw_quality * 100).toFixed(1)}%
          <InfoTip
            align="center"
            label="About Match Competitiveness"
            text="How evenly matched the two sides are based on their ratings and uncertainty (OpenSkill predictDraw). Higher means a closer matchup."
          />
        </div>
        {#if prediction.h2h_exact_a_wins + prediction.h2h_exact_b_wins > 0}
          <div class="h2h-tally-pill mono">
            Direct H2H:
            <strong style="color: #0f766e;">{prediction.h2h_exact_a_wins}</strong>
            –
            <strong style="color: #1d4ed8;">{prediction.h2h_exact_b_wins}</strong>
          </div>
        {/if}
      </div>

      <div class="prob-side-b">
        <div class="prob-team team-b-title">{predSummary.labelB}</div>
        <div class="prob-pct num" style="color: #1d4ed8;">{predSummary.pBStr}%</div>
      </div>
    </div>

    <div class="prob-bar" aria-label="Win probability bar">
      <div class="prob-fill-a" style="width: {predSummary.pA.toFixed(2)}%"></div>
      <div class="prob-fill-b" style="width: {predSummary.pB.toFixed(2)}%"></div>
    </div>

    {#if lowerRatedFavoriteNote}
      <p class="prob-note">{lowerRatedFavoriteNote}</p>
    {/if}

    <!-- Expected Match Projection (Best-of-3 Set Breakdown & Typical Game Score Band) -->
    {#if activeProjection}
      <div class="proj-box" aria-label="Expected Match Projection">
        <div class="proj-header">
          <div class="proj-title-row">
            <strong>Expected Match Projection</strong>
            <InfoTip
              align="left"
              label="About Expected Match Projection"
              text="Calibrated from historical USAB Best-of-3 matches: 2–0 / 2–1 probabilities are mathematically locked to the headline win probability above, and typical game scores reflect the 25th–75th percentile (middle 50%) of historical games at this matchup strength."
            />
            {#if activeProjection.hasProvisional}
              <span
                class="badge badge-prov"
                title="At least one selected player has fewer than {provMin} rated matches; expect wider score variance."
              >
                Provisional · wider uncertainty
              </span>
            {/if}
          </div>

          <div class="segmented segmented-sm" role="group" aria-label="Scoring format">
            <button
              type="button"
              aria-pressed={scoreFormat === '15'}
              class={{ active: scoreFormat === '15' }}
              onclick={() => (scoreFormat = '15')}
            >
              15-pt
            </button>
            <button
              type="button"
              aria-pressed={scoreFormat === '21'}
              class={{ active: scoreFormat === '21' }}
              onclick={() => (scoreFormat = '21')}
            >
              21-pt
            </button>
          </div>
        </div>

        <div class="proj-grid">
          <div class="proj-sets">
            <div class="proj-subhead">Expected Set Breakdown (Best of 3)</div>
            <div class="set-bars">
              {#each activeProjection.rows as r (r.key)}
                <div class="set-row">
                  <span class="set-label mono {r.side === 'A' ? 'team-a-title' : 'team-b-title'}">
                    {r.label}
                  </span>
                  <div class="set-track" aria-hidden="true">
                    <div class="set-fill {r.cls}" style="width: {Math.max(1, r.width).toFixed(1)}%"></div>
                  </div>
                  <span class="set-pct mono">{r.pct}%</span>
                </div>
              {/each}
            </div>
          </div>

          <div class="proj-score-panel">
            <div class="proj-subhead">
              Typical Game Score ({activeProjection.target}-pt)
              <InfoTip
                align="right"
                label="About Typical Game Score Band"
                text="Typical range is the calibrated interquartile range (25th–75th percentile, ~50% of historical games) for the predicted favorite's game score — or typical per-game margin in a 50/50 toss-up."
              />
            </div>
            <div class="typical-score mono">
              ~{activeProjection.target}–{activeProjection.typLoser}
            </div>
            <div class="typical-range mono">
              Typical range: {activeProjection.target}–{activeProjection.lowLoser} to {activeProjection.target}–{activeProjection.highLoser}
            </div>
            <div class="typical-context">
              {#if activeProjection.favName}
                Projected typical game for
                <strong class={activeProjection.proj.favorite_side === 'A' ? 'team-a-title' : 'team-b-title'}>
                  {activeProjection.favName}
                </strong>
              {:else}
                Even toss-up — typical winning game score
              {/if}
            </div>
            <div class="typical-sample">
              Calibrated on {activeProjection.proj.sample_size.toLocaleString()} {prediction.discipline} {activeProjection.target}-pt matches
            </div>
          </div>
        </div>
      </div>
    {/if}

    <!-- Projected Rating Stakes -->
    <div class="stakes-bar">
      <div class="stakes-title">
        <strong>Projected Rating Stakes</strong>
        <InfoTip
          align="left"
          label="About Rating Stakes"
          text="Estimated rating gain/loss if they played today: lower end is a close win (e.g. 15–13 or 21–18), higher end is a dominant win (e.g. 15–6 or 21–10)."
        />
      </div>
      {#if singlesContext}
        <div class="stakes-grid">
          <div class="stake-pill stake-a">
            <span class="stake-scenario">If <strong>{singlesContext.sA.name}</strong> wins:</span>
            <span class="mono">
              <span class={deltaClass(singlesContext.sA.dominant_win_delta)}>{fmtDelta(singlesContext.sA.close_win_delta)} to {fmtDelta(singlesContext.sA.dominant_win_delta)}</span>
              <span class="stake-opp">({singlesContext.sB.name}: <span class={deltaClass(singlesContext.sB.dominant_loss_delta)}>{fmtDelta(singlesContext.sB.close_loss_delta)} to {fmtDelta(singlesContext.sB.dominant_loss_delta)}</span>)</span>
            </span>
          </div>
          <div class="stake-pill stake-b">
            <span class="stake-scenario">If <strong>{singlesContext.sB.name}</strong> wins:</span>
            <span class="mono">
              <span class={deltaClass(singlesContext.sB.dominant_win_delta)}>{fmtDelta(singlesContext.sB.close_win_delta)} to {fmtDelta(singlesContext.sB.dominant_win_delta)}</span>
              <span class="stake-opp">({singlesContext.sA.name}: <span class={deltaClass(singlesContext.sA.dominant_loss_delta)}>{fmtDelta(singlesContext.sA.close_loss_delta)} to {fmtDelta(singlesContext.sA.dominant_loss_delta)}</span>)</span>
            </span>
          </div>
        </div>
      {:else}
        <div class="stakes-grid">
          <div class="stake-pill stake-a">
            <div class="stake-scenario">If <strong>Team A</strong> wins:</div>
            {#each prediction.rating_stakes.team_a as s}
              <div class="mono stake-line">
                {s.name}: <span class={deltaClass(s.dominant_win_delta)}>{fmtDelta(s.close_win_delta)} to {fmtDelta(s.dominant_win_delta)}</span>
              </div>
            {/each}
            {#each prediction.rating_stakes.team_b as s}
              <div class="mono stake-line stake-loss-line">
                {s.name}: <span class={deltaClass(s.dominant_loss_delta)}>{fmtDelta(s.close_loss_delta)} to {fmtDelta(s.dominant_loss_delta)}</span>
              </div>
            {/each}
          </div>
          <div class="stake-pill stake-b">
            <div class="stake-scenario">If <strong>Team B</strong> wins:</div>
            {#each prediction.rating_stakes.team_b as s}
              <div class="mono stake-line">
                {s.name}: <span class={deltaClass(s.dominant_win_delta)}>{fmtDelta(s.close_win_delta)} to {fmtDelta(s.dominant_win_delta)}</span>
              </div>
            {/each}
            {#each prediction.rating_stakes.team_a as s}
              <div class="mono stake-line stake-loss-line">
                {s.name}: <span class={deltaClass(s.dominant_loss_delta)}>{fmtDelta(s.close_loss_delta)} to {fmtDelta(s.dominant_loss_delta)}</span>
              </div>
            {/each}
          </div>
        </div>
      {/if}
    </div>

    <!-- Mirrored Head-to-Head Stat Comparison -->
    {#if singlesContext}
      <div class="h2h-compare-wrap">
        <table class="h2h-compare-table">
          <thead>
            <tr>
              <th scope="col" class="cmp-side cmp-a">
                <a
                  href="{singlesContext.pA.player_url}?ladder={ratingSet}_{discipline}"
                  onclick={(e) =>
                    handleLinkClick(e, `${singlesContext!.pA.player_url}?ladder=${ratingSet}_${discipline}`)}
                >
                  {singlesContext.pA.name}
                </a>
              </th>
              <th scope="col" class="cmp-label-head">Tale of the Tape ({ladderLabel})</th>
              <th scope="col" class="cmp-side cmp-b">
                <a
                  href="{singlesContext.pB.player_url}?ladder={ratingSet}_{discipline}"
                  onclick={(e) =>
                    handleLinkClick(e, `${singlesContext!.pB.player_url}?ladder=${ratingSet}_${discipline}`)}
                >
                  {singlesContext.pB.name}
                </a>
              </th>
            </tr>
          </thead>
          <tbody>
            <tr>
              <td class="cmp-val cmp-a num {singlesContext.pA.ordinal > singlesContext.pB.ordinal ? 'cmp-lead-a' : ''}">
                {fmtOrdinal(singlesContext.pA.ordinal)}
              </td>
              <td class="cmp-metric">Rating ↑</td>
              <td class="cmp-val cmp-b num {singlesContext.pB.ordinal > singlesContext.pA.ordinal ? 'cmp-lead-b' : ''}">
                {fmtOrdinal(singlesContext.pB.ordinal)}
              </td>
            </tr>
            <tr>
              <td class="cmp-val cmp-a">
                <span class="conf-dot {singlesContext.confA.cls}"></span>
                {singlesContext.confA.label}
                <span class="mono cmp-sub">(μ {singlesContext.pA.mu.toFixed(1)} ± σ {singlesContext.pA.sigma.toFixed(2)})</span>
              </td>
              <td class="cmp-metric">
                Confidence
                <InfoTip
                  align="center"
                  label="About Rating Confidence"
                  text="Based on uncertainty (σ) and matches played — not skill level. σ grows after time away from competition. High (σ ≤ {CONFIDENCE_HIGH_MAX_SIGMA.toFixed(1)}), Medium (σ ≤ {CONFIDENCE_MEDIUM_MAX_SIGMA.toFixed(1)}), Low (above that), or Provisional (< {provMin} rated matches)."
                />
              </td>
              <td class="cmp-val cmp-b">
                <span class="conf-dot {singlesContext.confB.cls}"></span>
                {singlesContext.confB.label}
                <span class="mono cmp-sub">(μ {singlesContext.pB.mu.toFixed(1)} ± σ {singlesContext.pB.sigma.toFixed(2)})</span>
              </td>
            </tr>
            <tr>
              <td class="cmp-val cmp-a mono">
                {#if singlesContext.pA.rank_overall}
                  #{singlesContext.pA.rank_overall.toLocaleString()} / {singlesContext.pA.ladder_total.toLocaleString()}
                  {#if topPctText(singlesContext.pA.rank_overall, singlesContext.pA.ladder_total)}
                    <span class="cmp-pct">{topPctText(singlesContext.pA.rank_overall, singlesContext.pA.ladder_total)}</span>
                  {/if}
                {:else}
                  Unrated
                {/if}
              </td>
              <td class="cmp-metric">Ladder Rank</td>
              <td class="cmp-val cmp-b mono">
                {#if singlesContext.pB.rank_overall}
                  #{singlesContext.pB.rank_overall.toLocaleString()} / {singlesContext.pB.ladder_total.toLocaleString()}
                  {#if topPctText(singlesContext.pB.rank_overall, singlesContext.pB.ladder_total)}
                    <span class="cmp-pct">{topPctText(singlesContext.pB.rank_overall, singlesContext.pB.ladder_total)}</span>
                  {/if}
                {:else}
                  Unrated
                {/if}
              </td>
            </tr>
            <tr>
              <td class="cmp-val cmp-a mono">
                {singlesContext.pA.wins}W–{singlesContext.pA.losses}L <span class="cmp-sub">({fmtWinPct(singlesContext.pA.wins, singlesContext.pA.losses)})</span>
              </td>
              <td class="cmp-metric">Overall Record</td>
              <td class="cmp-val cmp-b mono">
                {singlesContext.pB.wins}W–{singlesContext.pB.losses}L <span class="cmp-sub">({fmtWinPct(singlesContext.pB.wins, singlesContext.pB.losses)})</span>
              </td>
            </tr>
            <tr>
              <td class="cmp-val cmp-a">{playerAffiliation(singlesContext.pA)}</td>
              <td class="cmp-metric">Age / Club</td>
              <td class="cmp-val cmp-b">{playerAffiliation(singlesContext.pB)}</td>
            </tr>
            <tr>
              <td class="cmp-val cmp-a mono">
                {#if prediction.h2h_exact_a_wins + prediction.h2h_exact_b_wins > 0}
                  {prediction.h2h_exact_a_wins}W–{prediction.h2h_exact_b_wins}L
                {:else}
                  —
                {/if}
              </td>
              <td class="cmp-metric">Direct H2H</td>
              <td class="cmp-val cmp-b mono">
                {#if prediction.h2h_exact_a_wins + prediction.h2h_exact_b_wins > 0}
                  {prediction.h2h_exact_b_wins}W–{prediction.h2h_exact_a_wins}L
                {:else}
                  —
                {/if}
              </td>
            </tr>
            {#if filteredCommonOpponents.length > 0}
              <tr>
                <td class="cmp-val cmp-a mono">
                  {commonTotals.aWins}W–{commonTotals.aLosses}L
                  <span class="cmp-sub">({fmtWinPct(commonTotals.aWins, commonTotals.aLosses)})</span>
                </td>
                <td class="cmp-metric">
                  vs Common Opponents ({filteredCommonOpponents.length}{#if commonTimeframeLabel}, {commonTimeframeLabel}{/if})
                </td>
                <td class="cmp-val cmp-b mono">
                  {commonTotals.bWins}W–{commonTotals.bLosses}L
                  <span class="cmp-sub">({fmtWinPct(commonTotals.bWins, commonTotals.bLosses)})</span>
                </td>
              </tr>
            {/if}
          </tbody>
        </table>
      </div>
    {:else if doublesBreakdowns}
      <!-- 2v2 Doubles Breakdown -->
      <div class="grid-2" style="margin-top: 18px;">
        <div>
          <h3 class="breakdown-title team-a-title">
            Team A Breakdown
            <InfoTip
              align="left"
              label="About Rating Confidence"
              text="Confidence reflects rating uncertainty (σ) and matches played — not skill level. σ grows after time away from competition. High (σ ≤ {CONFIDENCE_HIGH_MAX_SIGMA.toFixed(1)}), Medium (σ ≤ {CONFIDENCE_MEDIUM_MAX_SIGMA.toFixed(1)}), Low (above that), or Provisional (< {provMin} rated matches)."
            />
          </h3>
          {#each doublesBreakdowns.teamA as { p, conf }}
            <div class="breakdown-row">
              <div>
                <a
                  href="{p.player_url}?ladder={ratingSet}_{discipline}"
                  onclick={(e) => handleLinkClick(e, `${p.player_url}?ladder=${ratingSet}_${discipline}`)}
                >
                  <strong>{p.name}</strong>
                </a>
                <div class="sub">{playerAffiliation(p)} · {p.wins}W–{p.losses}L</div>
              </div>
              <div class="mono" style="text-align: right;">
                <strong>{fmtOrdinal(p.ordinal)}</strong>
                <div class="sub" title="Skill μ {p.mu.toFixed(2)} ± uncertainty σ {p.sigma.toFixed(2)}">
                  <span class="conf-dot {conf.cls}"></span>{conf.label === 'Provisional'
                    ? 'Provisional'
                    : `${conf.label} confidence`} · {p.rank_overall ? `Rank #${p.rank_overall.toLocaleString()}` : 'Unrated'}
                </div>
              </div>
            </div>
          {/each}
        </div>

        <div>
          <h3 class="breakdown-title team-b-title">
            Team B Breakdown
            <InfoTip
              align="right"
              label="About Rating Confidence"
              text="Confidence reflects rating uncertainty (σ) and matches played — not skill level. σ grows after time away from competition. High (σ ≤ {CONFIDENCE_HIGH_MAX_SIGMA.toFixed(1)}), Medium (σ ≤ {CONFIDENCE_MEDIUM_MAX_SIGMA.toFixed(1)}), Low (above that), or Provisional (< {provMin} rated matches)."
            />
          </h3>
          {#each doublesBreakdowns.teamB as { p, conf }}
            <div class="breakdown-row">
              <div>
                <a
                  href="{p.player_url}?ladder={ratingSet}_{discipline}"
                  onclick={(e) => handleLinkClick(e, `${p.player_url}?ladder=${ratingSet}_${discipline}`)}
                >
                  <strong>{p.name}</strong>
                </a>
                <div class="sub">{playerAffiliation(p)} · {p.wins}W–{p.losses}L</div>
              </div>
              <div class="mono" style="text-align: right;">
                <strong>{fmtOrdinal(p.ordinal)}</strong>
                <div class="sub" title="Skill μ {p.mu.toFixed(2)} ± uncertainty σ {p.sigma.toFixed(2)}">
                  <span class="conf-dot {conf.cls}"></span>{conf.label === 'Provisional'
                    ? 'Provisional'
                    : `${conf.label} confidence`} · {p.rank_overall ? `Rank #${p.rank_overall.toLocaleString()}` : 'Unrated'}
                </div>
              </div>
            </div>
          {/each}
        </div>
      </div>
    {/if}
  </div>

  <!-- 2. Dual-Line Rating History Comparison (1v1 Singles) -->
  {#if singlesContext && (prediction.team_a_history.length > 0 || prediction.team_b_history.length > 0)}
    <div class="card" style="margin-bottom: 18px;">
      <DualRatingChart
        nameA={singlesContext.pA.name}
        nameB={singlesContext.pB.name}
        pointsA={prediction.team_a_history}
        pointsB={prediction.team_b_history}
        liveA={{
          asOfDate: prediction.as_of_date,
          ordinal: singlesContext.pA.ordinal,
          sigma: singlesContext.pA.sigma,
        }}
        liveB={{
          asOfDate: prediction.as_of_date,
          ordinal: singlesContext.pB.ordinal,
          sigma: singlesContext.pB.sigma,
        }}
        h2hMarkers={h2hChartMarkers}
        label={ladderLabel}
      />
    </div>
  {/if}

  <!-- 3. Direct Head-to-Head Match History -->
  <div class="card" style="margin-bottom: 18px;">
    <div class="section-header">
      <div>
        <h2 class="section-title">
          Direct Match History ({filteredDirectMatches.length})
        </h2>
        {#if singlesContext && prediction.h2h_exact_a_wins + prediction.h2h_exact_b_wins > 0}
          <p class="section-sub">
            {singlesContext.pA.name}
            {prediction.h2h_exact_a_wins > prediction.h2h_exact_b_wins
              ? 'leads'
              : prediction.h2h_exact_a_wins < prediction.h2h_exact_b_wins
                ? 'trails'
                : 'is tied'}
            <strong class="mono">{prediction.h2h_exact_a_wins}–{prediction.h2h_exact_b_wins}</strong>
            on the {ladderLabel} ladder.
          </p>
        {/if}
      </div>
      {#if prediction.discipline === 'doubles' && prediction.direct_matches.length > 0}
        <div class="segmented" role="group" aria-label="Doubles H2H scope">
          <button
            type="button"
            aria-pressed={doublesH2hMode === 'exact'}
            class={{ active: doublesH2hMode === 'exact' }}
            onclick={() => {
              doublesH2hMode = 'exact';
              showAllDirectMatches = false;
            }}
          >
            Exact Pairings ({exactDirectMatches.length})
          </button>
          <button
            type="button"
            aria-pressed={doublesH2hMode === 'all'}
            class={{ active: doublesH2hMode === 'all' }}
            onclick={() => {
              doublesH2hMode = 'all';
              showAllDirectMatches = false;
            }}
          >
            All Meetings ({prediction.direct_matches.length})
          </button>
        </div>
      {/if}
    </div>

    {#if filteredDirectMatches.length === 0}
      <p class="empty-inline">
        No direct matches recorded between these {prediction.discipline === 'singles' ? 'players' : 'teams'} on the {ladderLabel} ladder yet.
      </p>
    {:else}
      <div class="table-wrap">
        <table>
          <thead>
            <tr>
              <th scope="col">Date</th>
              <th scope="col">Event / Round</th>
              <th scope="col">Type</th>
              <th scope="col">Winner</th>
              <th scope="col">Score</th>
              <th scope="col" class="text-right">
                Rating Δ<InfoTip
                  align="right"
                  label="About Rating Change"
                  text="Rating change from this match shown as Team A / Team B. Green (+) is a gain, red (−) is a loss, and '—' means unrated (e.g. walkover)."
                />
              </th>
            </tr>
          </thead>
          <tbody>
            {#each visibleDirectMatches as m (m.match_id)}
              <tr>
                <td class="mono" style="white-space: nowrap;">{m.played_date}</td>
                <td>
                  <div style="font-weight: 500;">{m.event_name}</div>
                  <div class="sub">
                    {m.category ?? m.discipline}{m.age_group ? ` ${m.age_group}` : ''}
                    {m.round_name ? ` · ${m.round_name}` : ''}
                    {#if prediction.discipline === 'doubles' && !m.is_exact_matchup}
                      · <span class="badge badge-muted">Diff. partner</span>
                    {/if}
                  </div>
                </td>
                <td>
                  <span class="badge badge-muted">{m.source}</span>
                </td>
                <td>
                  {#if m.status === 'walkover'}
                    <span class="badge badge-prov">Walkover</span>
                  {:else if m.status === 'nullified'}
                    <span class="badge badge-muted">Nullified</span>
                  {:else}
                    <span class={m.winner_team === 'A' ? 'winner-a' : 'winner-b'}>
                      {#each m.winner_team === 'A' ? m.side_a_players : m.side_b_players as wp, i}
                        {#if i > 0}{' / '}{/if}
                        <a
                          href="{wp.player_url}?ladder={ratingSet}_{discipline}"
                          class={m.winner_team === 'A' ? 'winner-a' : 'winner-b'}
                          onclick={(e) => handleLinkClick(e, `${wp.player_url}?ladder=${ratingSet}_${discipline}`)}
                        >
                          {wp.name}
                        </a>
                      {/each}
                    </span>
                    {#if m.status === 'retired'}
                      <span class="badge badge-prov" style="margin-left: 4px;">Retired</span>
                    {/if}
                  {/if}
                  {#if prediction.discipline === 'doubles' && !m.is_exact_matchup}
                    <div class="sub">
                      {m.side_a_players.map((p) => p.name).join(' / ')} vs {m.side_b_players.map((p) => p.name).join(' / ')}
                    </div>
                  {/if}
                </td>
                <td class="mono" style="white-space: nowrap;">{m.raw_score ?? '—'}</td>
                <td class="text-right num" style="white-space: nowrap;">
                  {#if m.team_a_delta !== null || m.team_b_delta !== null}
                    <span class={deltaClass(m.team_a_delta)}>
                      {m.team_a_delta !== null ? fmtDelta(m.team_a_delta) : '—'}
                    </span>
                    <span class="sub"> / </span>
                    <span class={deltaClass(m.team_b_delta)}>
                      {m.team_b_delta !== null ? fmtDelta(m.team_b_delta) : '—'}
                    </span>
                  {:else}
                    <span class="delta-zero">—</span>
                  {/if}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
      {#if filteredDirectMatches.length > 10}
        <div class="show-more-row">
          <button type="button" class="btn" onclick={() => (showAllDirectMatches = !showAllDirectMatches)}>
            {showAllDirectMatches
              ? 'Show fewer matches'
              : `Show all ${filteredDirectMatches.length} direct matches`}
          </button>
        </div>
      {/if}
    {/if}
  </div>

  <!-- 4. Competitors in Common (1v1 Singles, WTN-style grouped table + expandable match scores) -->
  {#if singlesContext}
    <div class="card">
      <div class="section-header">
        <div>
          <h2 class="section-title">
            Competitors in Common ({filteredCommonOpponents.length})
            <InfoTip
              align="left"
              label="About Competitors in Common"
              text="Opponents that both players have faced in rated matches on this ladder, sorted strongest first. Click any row to expand exact match scores and dates."
            />
          </h2>
          <p class="section-sub">
            Click or press Enter on any opponent row to compare exact scores, dates, and events side-by-side.
          </p>
        </div>

        <div class="segmented" role="group" aria-label="Common opponents timeframe">
          <button
            type="button"
            aria-pressed={commonTimeframe === 'all'}
            class={{ active: commonTimeframe === 'all' }}
            onclick={() => {
              commonTimeframe = 'all';
              showAllCommon = false;
            }}
          >
            All time
          </button>
          <button
            type="button"
            aria-pressed={commonTimeframe === '1y'}
            class={{ active: commonTimeframe === '1y' }}
            onclick={() => {
              commonTimeframe = '1y';
              showAllCommon = false;
            }}
          >
            Past year
          </button>
          <button
            type="button"
            aria-pressed={commonTimeframe === '6m'}
            class={{ active: commonTimeframe === '6m' }}
            onclick={() => {
              commonTimeframe = '6m';
              showAllCommon = false;
            }}
          >
            Past 6 mos
          </button>
        </div>
      </div>

      {#if filteredCommonOpponents.length === 0}
        <p class="empty-inline">
          No shared opponents found in this timeframe on the {ladderLabel} ladder.
        </p>
      {:else}
        <div class="table-wrap">
          <table class="common-table">
            <thead>
              <tr class="common-group-head">
                <th scope="col" rowspan="2" style="vertical-align: bottom;">Common Opponent · Rating</th>
                <th scope="colgroup" colspan="2" class="group-a">{singlesContext.pA.name}</th>
                <th scope="colgroup" colspan="2" class="group-b">{singlesContext.pB.name}</th>
              </tr>
              <tr class="common-sub-head">
                <th scope="col" class="text-right">W–L</th>
                <th scope="col" class="text-right">Win %</th>
                <th scope="col" class="text-right">W–L</th>
                <th scope="col" class="text-right">Win %</th>
              </tr>
            </thead>
            <tbody>
              {#each visibleCommonOpponents as row (row.opponent.player_id)}
                <tr
                  class={['common-row', { expanded: !!expandedOpponents[row.opponent.player_id] }]}
                  tabindex="0"
                  aria-expanded={!!expandedOpponents[row.opponent.player_id]}
                  onclick={(e) => {
                    if (e.target instanceof Element && e.target.closest('a, button')) return;
                    toggleCommonExpand(row.opponent.player_id);
                  }}
                  onkeydown={(e) => {
                    if (e.target instanceof Element && e.target.closest('a, button')) return;
                    if (e.key === 'Enter' || e.key === ' ') {
                      e.preventDefault();
                      toggleCommonExpand(row.opponent.player_id);
                    }
                  }}
                >
                  <td>
                    <div class="common-opp-cell">
                      <span class="expand-caret" aria-hidden="true">
                        {expandedOpponents[row.opponent.player_id] ? '▾' : '▸'}
                      </span>
                      <a
                        href="{row.opponent.player_url}?ladder={ratingSet}_{discipline}"
                        class="opp-link"
                        onclick={(e) => {
                          e.stopPropagation();
                          handleLinkClick(e, `${row.opponent.player_url}?ladder=${ratingSet}_${discipline}`);
                        }}
                      >
                        {row.opponent.name}
                      </a>
                      <span class="mono opp-rating" title="Opponent's current rating (higher is stronger)">
                        {fmtOrdinal(row.opponent.ordinal)}
                      </span>
                      <span
                        class="conf-dot {row.oppConf.cls}"
                        title="Confidence: {row.oppConf.label} (σ {row.opponent.sigma.toFixed(2)})"
                      ></span>
                      {#if row.opponent.is_international && row.opponent.country}
                        <span class="badge badge-intl">{row.opponent.country}</span>
                      {/if}
                    </div>
                  </td>
                  <td class="text-right mono common-stat">
                    {row.aWins}–{row.aLosses}
                  </td>
                  <td class="text-right mono common-pct">
                    {fmtWinPct(row.aWins, row.aLosses)}
                  </td>
                  <td class="text-right mono common-stat">
                    {row.bWins}–{row.bLosses}
                  </td>
                  <td class="text-right mono common-pct">
                    {fmtWinPct(row.bWins, row.bLosses)}
                  </td>
                </tr>

                {#if expandedOpponents[row.opponent.player_id]}
                  <tr class="common-detail-row">
                    <td colspan="5">
                      <div class="common-detail-grid">
                        <div class="common-side-box">
                          <div class="common-side-title team-a-title">
                            {singlesContext.pA.name} vs {row.opponent.name} ({row.aMatches.length})
                          </div>
                          {#each row.aMatches as m (m.match_id)}
                            <div class="mini-match">
                              <span class="mono mini-date">{m.played_date}</span>
                              <span class="badge {m.won ? 'badge-win' : 'badge-loss'}">
                                {m.won ? 'Win' : 'Loss'}
                              </span>
                              {#if m.status === 'retired'}
                                <span class="badge badge-prov">Retired</span>
                              {/if}
                              <span class="mono mini-score">{m.raw_score ?? '—'}</span>
                              <span class="mini-event">
                                {m.event_name}{m.round_name ? ` · ${m.round_name}` : ''}
                              </span>
                              {#if m.delta_ordinal !== null}
                                <span class="mono mini-delta {deltaClass(m.delta_ordinal)}">
                                  {fmtDelta(m.delta_ordinal)}
                                </span>
                              {/if}
                            </div>
                          {/each}
                        </div>

                        <div class="common-side-box">
                          <div class="common-side-title team-b-title">
                            {singlesContext.pB.name} vs {row.opponent.name} ({row.bMatches.length})
                          </div>
                          {#each row.bMatches as m (m.match_id)}
                            <div class="mini-match">
                              <span class="mono mini-date">{m.played_date}</span>
                              <span class="badge {m.won ? 'badge-win' : 'badge-loss'}">
                                {m.won ? 'Win' : 'Loss'}
                              </span>
                              {#if m.status === 'retired'}
                                <span class="badge badge-prov">Retired</span>
                              {/if}
                              <span class="mono mini-score">{m.raw_score ?? '—'}</span>
                              <span class="mini-event">
                                {m.event_name}{m.round_name ? ` · ${m.round_name}` : ''}
                              </span>
                              {#if m.delta_ordinal !== null}
                                <span class="mono mini-delta {deltaClass(m.delta_ordinal)}">
                                  {fmtDelta(m.delta_ordinal)}
                                </span>
                              {/if}
                            </div>
                          {/each}
                        </div>
                      </div>
                    </td>
                  </tr>
                {/if}
              {/each}
            </tbody>
            <tfoot>
              <tr class="common-total-row">
                <td>TOTAL ({filteredCommonOpponents.length} shared opponents)</td>
                <td class="text-right mono">{commonTotals.aWins}–{commonTotals.aLosses}</td>
                <td class="text-right mono">{fmtWinPct(commonTotals.aWins, commonTotals.aLosses)}</td>
                <td class="text-right mono">{commonTotals.bWins}–{commonTotals.bLosses}</td>
                <td class="text-right mono">{fmtWinPct(commonTotals.bWins, commonTotals.bLosses)}</td>
              </tr>
            </tfoot>
          </table>
        </div>

        {#if filteredCommonOpponents.length > 12}
          <div class="show-more-row">
            <button type="button" class="btn" onclick={() => (showAllCommon = !showAllCommon)}>
              {showAllCommon
                ? 'Show fewer opponents'
                : `Show all ${filteredCommonOpponents.length} common opponents`}
            </button>
          </div>
        {/if}
      {/if}
    </div>
  {/if}
{:else}
  <div class="card empty-pred">
    Select {slotCount === 1 ? 'a player for each side' : 'two players per side'} above to compare
    win probability, rating stakes, head-to-head history, and competitors in common.
  </div>
{/if}

<style>
  .toggles-group {
    display: flex;
    gap: 10px;
    flex-wrap: wrap;
    align-items: center;
  }
  .toggle-with-tip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }
  .drop-error {
    color: var(--loss);
  }

  .error-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }
  .refreshing {
    opacity: 0.65;
    transition: opacity 0.12s;
  }
  .picker-grid {
    display: grid;
    grid-template-columns: 1fr auto 1fr;
    gap: 14px;
    align-items: stretch;
  }
  .swap-col {
    display: flex;
    align-items: center;
    justify-content: center;
  }
  .swap-btn {
    padding: 8px 11px;
    font-size: 1rem;
    border-radius: 999px;
  }
  @media (max-width: 780px) {
    .picker-grid {
      grid-template-columns: 1fr;
    }
    .swap-col {
      padding: 0;
    }
  }
  .team-heading {
    margin: 0 0 14px;
    font-size: 1.05rem;
  }
  .team-a-title {
    color: #0f766e;
  }
  .team-b-title {
    color: #1d4ed8;
  }
  .slot-wrap {
    position: relative;
    margin-bottom: 14px;
  }
  .slot-label {
    display: block;
    font-size: 0.8rem;
    font-weight: 600;
    color: var(--text-subtle);
    margin-bottom: 4px;
  }
  .slot-input-row {
    display: flex;
    gap: 6px;
  }
  .dropdown {
    position: absolute;
    left: 0;
    right: 0;
    top: calc(100% + 4px);
    background: var(--surface);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-sm);
    box-shadow: var(--shadow);
    z-index: 25;
    max-height: 240px;
    overflow-y: auto;
  }
  .drop-item {
    width: 100%;
    text-align: left;
    border: none;
    background: transparent;
    padding: 9px 12px;
    display: flex;
    justify-content: space-between;
    align-items: center;
    cursor: pointer;
    font-size: 0.88rem;
    color: var(--text);
  }
  .drop-item:hover:not(:disabled),
  .drop-item.active-opt:not(:disabled) {
    background: var(--surface-muted);
  }
  .drop-item:disabled {
    opacity: 0.5;
    cursor: not-allowed;
  }
  .drop-empty {
    padding: 10px 12px;
    font-size: 0.85rem;
    color: var(--text-subtle);
  }
  .prob-note {
    margin: 0.75rem auto 0;
    max-width: 46rem;
    text-align: center;
    text-wrap: balance;
    font-size: 0.85rem;
    line-height: 1.5;
    color: #475569;
  }

  .sub {
    color: var(--text-subtle);
    font-size: 0.79rem;
  }
  .ord-pill {
    font-weight: 700;
    color: var(--accent);
  }
  .selected-meta {
    margin-top: 5px;
    font-size: 0.8rem;
    color: var(--text-muted);
    display: grid;
  }
  .selected-meta > span {
    grid-area: 1 / 1;
  }
  .rating-spacer {
    visibility: hidden;
  }
  .prob-header {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
    flex-wrap: wrap;
    margin-bottom: 12px;
  }
  .prob-side-b {
    text-align: right;
  }
  @media (max-width: 600px) {
    .prob-side-b {
      text-align: left;
    }
  }
  .prob-team {
    font-size: 0.84rem;
    font-weight: 700;
    text-transform: uppercase;
    letter-spacing: 0.02em;
  }
  .prob-pct {
    font-size: 2rem;
    font-weight: 800;
    line-height: 1.1;
  }
  .quality-center {
    text-align: center;
  }
  .badge-info-pill {
    background: var(--accent-soft);
    color: var(--accent-soft-text);
    padding: 4px 10px;
    font-size: 0.78rem;
  }
  .quality-num {
    font-size: 0.82rem;
    color: var(--text-muted);
    margin-top: 5px;
  }
  .h2h-tally-pill {
    display: inline-block;
    margin-top: 6px;
    padding: 2px 10px;
    border-radius: 999px;
    background: var(--surface-muted);
    border: 1px solid var(--border);
    font-size: 0.82rem;
    color: var(--text);
  }
  .prob-bar {
    display: flex;
    height: 16px;
    border-radius: 999px;
    overflow: hidden;
    background: var(--surface-muted);
  }
  .prob-fill-a {
    background: linear-gradient(90deg, #0f766e, #14b8a6);
    transition: width 0.25s ease;
  }
  .prob-fill-b {
    background: linear-gradient(90deg, #2563eb, #1d4ed8);
    transition: width 0.25s ease;
  }
  .proj-box {
    margin-top: 16px;
    padding: 14px 16px;
    background: #f8fafc;
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
  }
  .proj-header {
    display: flex;
    justify-content: space-between;
    align-items: center;
    flex-wrap: wrap;
    gap: 10px;
    margin-bottom: 12px;
  }
  .proj-title-row {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
    font-size: 0.86rem;
    color: var(--text);
  }
  .segmented-sm button {
    padding: 4px 10px;
    font-size: 0.78rem;
  }
  .proj-grid {
    display: grid;
    grid-template-columns: minmax(240px, 1.35fr) minmax(220px, 1fr);
    gap: 16px;
    align-items: center;
  }
  @media (max-width: 680px) {
    .proj-grid {
      grid-template-columns: 1fr;
    }
  }
  .proj-subhead {
    font-size: 0.75rem;
    font-weight: 700;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--text-subtle);
    margin-bottom: 8px;
    display: flex;
    align-items: center;
  }
  .set-bars {
    display: flex;
    flex-direction: column;
    gap: 7px;
  }
  .set-row {
    display: grid;
    grid-template-columns: 36px 1fr 48px;
    align-items: center;
    gap: 10px;
    font-size: 0.83rem;
  }
  .set-label {
    font-weight: 700;
  }
  .set-track {
    height: 11px;
    border-radius: 999px;
    background: var(--surface);
    border: 1px solid var(--border);
    overflow: hidden;
  }
  .set-fill {
    height: 100%;
    border-radius: 999px;
    transition: width 0.2s ease;
  }
  .set-a-20 {
    background: #0f766e;
  }
  .set-a-21 {
    background: #14b8a6;
  }
  .set-b-21 {
    background: #60a5fa;
  }
  .set-b-20 {
    background: #1d4ed8;
  }
  .set-pct {
    text-align: right;
    font-weight: 600;
    color: var(--text);
  }
  .proj-score-panel {
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    padding: 12px 14px;
  }
  .typical-score {
    font-size: 1.65rem;
    font-weight: 800;
    color: var(--text);
    line-height: 1.15;
  }
  .typical-range {
    font-size: 0.82rem;
    font-weight: 600;
    color: var(--accent);
    margin-top: 3px;
  }
  .typical-context {
    font-size: 0.8rem;
    color: var(--text-muted);
    margin-top: 6px;
  }
  .typical-sample {
    font-size: 0.74rem;
    color: var(--text-subtle);
    margin-top: 4px;
  }
  .stakes-bar {
    margin-top: 16px;
    padding: 12px 14px;
    background: #f8fafc;
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
  }
  .stakes-title {
    font-size: 0.82rem;
    color: var(--text-muted);
    margin-bottom: 8px;
    display: flex;
    align-items: center;
  }
  .stakes-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(260px, 1fr));
    gap: 10px;
  }
  .stake-pill {
    background: var(--surface);
    border: 1px solid var(--border);
    border-left-width: 3px;
    border-radius: 6px;
    padding: 8px 10px;
    font-size: 0.82rem;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }
  .stake-a {
    border-left-color: #0f766e;
  }
  .stake-b {
    border-left-color: #1d4ed8;
  }
  .stake-scenario {
    color: var(--text);
  }
  .stake-opp {
    color: var(--text-subtle);
    font-size: 0.78rem;
    margin-left: 6px;
  }
  .stake-line {
    font-size: 0.8rem;
    color: var(--text-muted);
  }
  .stake-loss-line {
    opacity: 0.88;
  }
  .h2h-compare-wrap {
    margin-top: 18px;
    overflow-x: auto;
  }
  .h2h-compare-table {
    width: 100%;
    min-width: 480px;
    border-collapse: collapse;
    font-size: 0.88rem;
  }
  .h2h-compare-table th {
    padding: 9px 12px;
    border-bottom: 2px solid var(--border);
  }
  .cmp-side {
    width: 36%;
    font-size: 0.92rem;
    text-transform: none;
    letter-spacing: 0;
  }
  .cmp-a {
    text-align: right;
  }
  .cmp-b {
    text-align: left;
  }
  .cmp-side.cmp-a a {
    color: #0f766e;
  }
  .cmp-side.cmp-b a {
    color: #1d4ed8;
  }
  .cmp-label-head {
    text-align: center;
    width: 28%;
    color: var(--text-subtle);
  }
  .cmp-metric {
    text-align: center;
    background: var(--surface-muted);
    color: var(--text-subtle);
    font-size: 0.75rem;
    font-weight: 700;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    padding: 9px 10px;
  }
  .cmp-val {
    padding: 9px 12px;
    color: var(--text);
  }
  .cmp-lead-a {
    font-weight: 800;
    color: #0f766e;
    font-size: 1rem;
  }
  .cmp-lead-b {
    font-weight: 800;
    color: #1d4ed8;
    font-size: 1rem;
  }
  .cmp-sub {
    color: var(--text-subtle);
    font-size: 0.78rem;
  }
  .cmp-pct {
    margin-left: 5px;
    font-size: 0.74rem;
    font-weight: 600;
    color: var(--accent);
  }
  .conf-dot {
    display: inline-block;
    width: 8px;
    height: 8px;
    border-radius: 999px;
    margin-right: 5px;
    vertical-align: middle;
  }
  .conf-high {
    background: #047857;
  }
  .conf-med {
    background: #b45309;
  }
  .conf-low {
    background: #64748b;
  }
  .breakdown-title {
    margin: 0 0 8px;
    font-size: 0.92rem;
  }
  .breakdown-row {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 10px;
    padding: 8px 0;
    border-bottom: 1px solid var(--border);
    font-size: 0.88rem;
  }
  .section-header {
    display: flex;
    justify-content: space-between;
    align-items: flex-start;
    flex-wrap: wrap;
    gap: 10px;
    margin-bottom: 14px;
  }
  .section-title {
    margin: 0;
    font-size: 1.08rem;
    display: inline-flex;
    align-items: center;
  }
  .section-sub {
    margin: 3px 0 0;
    font-size: 0.83rem;
    color: var(--text-subtle);
  }
  .winner-a {
    color: #0f766e;
    font-weight: 600;
  }
  .winner-b {
    color: #1d4ed8;
    font-weight: 600;
  }
  .common-group-head th {
    border-bottom: 1px solid var(--border);
  }
  .group-a {
    text-align: center;
    background: #f0fdfa;
    color: #0f766e;
    border-left: 1px solid var(--border);
  }
  .group-b {
    text-align: center;
    background: #eff6ff;
    color: #1d4ed8;
    border-left: 1px solid var(--border);
  }
  .common-sub-head th {
    background: var(--surface-muted);
    font-size: 0.72rem;
  }
  .common-row {
    cursor: pointer;
    transition: background 0.12s;
  }
  .common-row.expanded {
    background: #f8fafc;
  }
  .common-opp-cell {
    display: flex;
    align-items: center;
    gap: 7px;
    flex-wrap: wrap;
  }
  .expand-caret {
    color: var(--text-subtle);
    font-size: 0.78rem;
    width: 12px;
    display: inline-block;
  }
  .opp-link {
    font-weight: 600;
    color: var(--text);
  }
  .opp-link:hover {
    color: var(--accent);
  }
  .opp-rating {
    font-size: 0.82rem;
    font-weight: 600;
    color: var(--text-muted);
    background: var(--surface-muted);
    padding: 1px 6px;
    border-radius: 5px;
  }
  .common-stat {
    font-weight: 600;
    white-space: nowrap;
  }
  .common-pct {
    color: var(--text-muted);
    white-space: nowrap;
  }
  .common-detail-row td {
    background: #f8fafc;
    padding: 12px 14px;
  }
  .common-detail-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(240px, 1fr));
    gap: 14px;
  }
  .common-side-box {
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    padding: 10px 12px;
  }
  .common-side-title {
    font-size: 0.8rem;
    font-weight: 700;
    margin-bottom: 7px;
  }
  .mini-match {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
    padding: 5px 0;
    border-top: 1px solid var(--border);
    font-size: 0.8rem;
  }
  .mini-date {
    color: var(--text-subtle);
    font-size: 0.76rem;
  }
  .mini-score {
    font-weight: 600;
    color: var(--text);
  }
  .mini-event {
    color: var(--text-muted);
    flex: 1 1 140px;
  }
  .mini-delta {
    margin-left: auto;
    font-size: 0.78rem;
  }
  .common-total-row td {
    background: var(--surface-muted);
    font-weight: 700;
    border-top: 2px solid var(--border-strong);
    border-bottom: none;
  }
  .show-more-row {
    margin-top: 12px;
    text-align: center;
  }
  .empty-inline {
    color: var(--text-subtle);
    margin: 6px 0 4px;
    font-size: 0.9rem;
  }
  .empty-pred {
    text-align: center;
    color: var(--text-subtle);
    padding: 32px 20px;
  }
</style>
