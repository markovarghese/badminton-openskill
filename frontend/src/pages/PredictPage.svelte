<script lang="ts">
  import { onMount } from 'svelte';
  import DualRatingChart, { type H2hChartMarker } from '../components/DualRatingChart.svelte';
  import InfoTip from '../components/InfoTip.svelte';
  import {
    fmtDelta,
    fmtOrdinal,
    getPlayerDetail,
    predictMatchup,
    searchPlayers,
    type CommonOpponent,
    type CommonOpponentMatch,
    type Discipline,
    type PlayerSearchItem,
    type PredictPlayerBreakdown,
    type PredictResponse,
    type RatingSet,
  } from '../lib/api';
  import { router } from '../lib/router.svelte';

  const initQs = router.queryParams();
  let ratingSet = $state<RatingSet>(initQs.get('set') === 'usab' ? 'usab' : 'club');
  let discipline = $state<Discipline>(initQs.get('discipline') === 'doubles' ? 'doubles' : 'singles');

  let teamA = $state<(PlayerSearchItem | null)[]>([null, null]);
  let teamB = $state<(PlayerSearchItem | null)[]>([null, null]);

  let queriesA = $state<string[]>(['', '']);
  let queriesB = $state<string[]>(['', '']);
  let resultsA = $state<PlayerSearchItem[][]>([[], []]);
  let resultsB = $state<PlayerSearchItem[][]>([[], []]);
  let openSlot = $state<string | null>(null);

  let prediction = $state<PredictResponse | null>(null);
  let predictError = $state<string | null>(null);
  let predicting = $state(false);
  let hydratedFromUrl = $state(false);

  // H2H & Common Opponents UI state
  let doublesH2hMode = $state<'exact' | 'all'>('all');
  let showAllDirectMatches = $state(false);
  let commonTimeframe = $state<'all' | '1y' | '6m'>('all');
  let showAllCommon = $state(false);
  let expandedOpponents = $state<Record<number, boolean>>({});

  let slotCount = $derived(discipline === 'singles' ? 1 : 2);

  function parseKeyList(raw: string | null): string[] {
    if (!raw) return [];
    return raw
      .split(',')
      .map((s) => s.trim())
      .filter((s) => s.length > 0)
      .slice(0, 2);
  }

  async function hydrateSlot(side: 'A' | 'B', idx: number, keyOrId: string) {
    try {
      const detail = await getPlayerDetail(keyOrId);
      const key = `${ratingSet}_${discipline}` as
        | 'usab_singles'
        | 'usab_doubles'
        | 'club_singles'
        | 'club_doubles';
      const card = detail.ratings[key];
      const item: PlayerSearchItem = {
        player_id: detail.player_id,
        player_key: detail.player_key,
        player_url: detail.player_url,
        usab_id: detail.usab_id,
        name: detail.name,
        clubs: detail.clubs,
        states: detail.states,
        country: detail.country,
        is_international: detail.is_international,
        ordinal: card?.ordinal ?? (detail.is_international ? 1780 : 1500),
        mu: card?.mu ?? (detail.is_international ? 32 : 25),
        sigma: card?.sigma ?? (detail.is_international ? 6 : 25 / 3),
        matches_played: card?.matches_played ?? 0,
        is_provisional: card?.is_provisional ?? true,
      };
      if (side === 'A') {
        teamA[idx] = item;
        queriesA[idx] = item.name;
      } else {
        teamB[idx] = item;
        queriesB[idx] = item.name;
      }
    } catch {
      // Ignore invalid player keys in shared URL
    }
  }

  onMount(async () => {
    const aInit = parseKeyList(initQs.get('a'));
    const bInit = parseKeyList(initQs.get('b'));
    await Promise.all([
      ...aInit.map((k, idx) => hydrateSlot('A', idx, k)),
      ...bInit.map((k, idx) => hydrateSlot('B', idx, k)),
    ]);
    hydratedFromUrl = true;
  });

  async function runSearch(side: 'A' | 'B', idx: number, q: string) {
    openSlot = `${side}${idx}`;
    try {
      const items = await searchPlayers(q, ratingSet, discipline, 10);
      if (side === 'A') resultsA[idx] = items;
      else resultsB[idx] = items;
    } catch {
      if (side === 'A') resultsA[idx] = [];
      else resultsB[idx] = [];
    }
  }

  function pickPlayer(side: 'A' | 'B', idx: number, p: PlayerSearchItem) {
    if (side === 'A') {
      teamA[idx] = p;
      queriesA[idx] = p.name;
      resultsA[idx] = [];
    } else {
      teamB[idx] = p;
      queriesB[idx] = p.name;
      resultsB[idx] = [];
    }
    openSlot = null;
  }

  function clearSlot(side: 'A' | 'B', idx: number) {
    if (side === 'A') {
      teamA[idx] = null;
      queriesA[idx] = '';
    } else {
      teamB[idx] = null;
      queriesB[idx] = '';
    }
    prediction = null;
  }

  function swapSides() {
    const prevA = [...teamA];
    const prevQA = [...queriesA];
    teamA = [...teamB];
    queriesA = [...queriesB];
    teamB = prevA;
    queriesB = prevQA;
    openSlot = null;
  }

  $effect(() => {
    const aPicked = teamA.slice(0, slotCount).filter((p): p is PlayerSearchItem => p !== null);
    const bPicked = teamB.slice(0, slotCount).filter((p): p is PlayerSearchItem => p !== null);
    const aIds = aPicked.map((p) => p.player_id);
    const bIds = bPicked.map((p) => p.player_id);

    if (hydratedFromUrl) {
      router.replaceQuery({
        set: ratingSet !== 'club' ? ratingSet : null,
        discipline: discipline !== 'singles' ? discipline : null,
        a: aPicked.length > 0 ? aPicked.map((p) => p.player_key).join(',') : null,
        b: bPicked.length > 0 ? bPicked.map((p) => p.player_key).join(',') : null,
      });
    }

    if (aIds.length !== slotCount || bIds.length !== slotCount) {
      prediction = null;
      predictError = null;
      return;
    }

    predicting = true;
    predictError = null;
    expandedOpponents = {};
    showAllDirectMatches = false;
    showAllCommon = false;

    predictMatchup({
      set: ratingSet,
      discipline,
      team_a: aIds,
      team_b: bIds,
    })
      .then((res) => {
        prediction = res;
        // Default doubles H2H tab to exact if exact meetings exist, otherwise all meetings
        const hasExact = res.direct_matches.some((m) => m.is_exact_matchup);
        doublesH2hMode = hasExact ? 'exact' : 'all';
      })
      .catch((e) => {
        prediction = null;
        predictError = e instanceof Error ? e.message : String(e);
      })
      .finally(() => {
        predicting = false;
      });
  });

  function qualityLabel(draw: number, maxWin: number): string {
    if (maxWin < 0.57) return 'Toss-Up Thriller';
    if (maxWin < 0.68) return 'Competitive Matchup';
    if (maxWin < 0.82) return 'Clear Favorite';
    return draw > 0.15 ? 'Solid Favorite' : 'Heavy Favorite';
  }

  function confidenceInfo(sigma: number, isProv: boolean): { label: string; cls: string } {
    if (isProv) return { label: 'Provisional', cls: 'conf-low' };
    if (sigma <= 4.5) return { label: 'High', cls: 'conf-high' };
    if (sigma <= 6.2) return { label: 'Medium', cls: 'conf-med' };
    return { label: 'Low', cls: 'conf-low' };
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

  function slotStats(side: 'A' | 'B', idx: number) {
    const live =
      side === 'A' ? prediction?.team_a_players[idx] : prediction?.team_b_players[idx];
    const picked = side === 'A' ? teamA[idx] : teamB[idx];
    return live ?? picked;
  }

  let ladderLabel = $derived(
    `${ratingSet === 'usab' ? 'USAB' : 'Club'} ${discipline === 'singles' ? 'Singles' : 'Doubles'}`
  );

  let predSummary = $derived(
    prediction
      ? {
          pA: prediction.team_a_win_prob * 100,
          pB: prediction.team_b_win_prob * 100,
          maxP: Math.max(prediction.team_a_win_prob, prediction.team_b_win_prob),
          labelA: prediction.team_a_players.map((p) => p.name).join(' / '),
          labelB: prediction.team_b_players.map((p) => p.name).join(' / '),
        }
      : null
  );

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

  // Direct H2H matches filtered by doubles exact/all toggle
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

  // Common opponents filtered client-side by selected timeframe (instantaneous!)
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

  let commonCutoffIso = $derived.by(() => {
    if (commonTimeframe === 'all' || !prediction) return '';
    // Anchor relative to the latest match date across both players or common opponents
    let latestMs = 0;
    for (const pt of prediction.team_a_history) latestMs = Math.max(latestMs, Date.parse(`${pt.played_date}T00:00:00Z`));
    for (const pt of prediction.team_b_history) latestMs = Math.max(latestMs, Date.parse(`${pt.played_date}T00:00:00Z`));
    for (const co of prediction.common_opponents) {
      for (const m of co.a_matches) latestMs = Math.max(latestMs, Date.parse(`${m.played_date}T00:00:00Z`));
      for (const m of co.b_matches) latestMs = Math.max(latestMs, Date.parse(`${m.played_date}T00:00:00Z`));
    }
    const base = new Date(latestMs || Date.now());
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

<div class="page-header">
  <div>
    <h1 class="page-title">Head-to-Head &amp; Matchup Predictor</h1>
    <p class="page-subtitle">
      Compare win probability, rating stakes, head-to-head history, and common opponents (higher
      ratings indicate stronger players).
    </p>
  </div>

  <div class="toggles-group">
    <div class="segmented" role="group" aria-label="Rating set">
      <button class={{ active: ratingSet === 'usab' }} onclick={() => (ratingSet = 'usab')}>USAB</button>
      <button class={{ active: ratingSet === 'club' }} onclick={() => (ratingSet = 'club')}>
        Club (Combined)
      </button>
    </div>

    <div class="segmented" role="group" aria-label="Discipline">
      <button class={{ active: discipline === 'singles' }} onclick={() => (discipline = 'singles')}>
        1v1 Singles
      </button>
      <button class={{ active: discipline === 'doubles' }} onclick={() => (discipline = 'doubles')}>
        2v2 Doubles
      </button>
    </div>
  </div>
</div>

<div class="picker-grid" style="margin-bottom: 18px;">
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
            placeholder="Type player name or USAB ID..."
            value={queriesA[idx]}
            onfocus={() => runSearch('A', idx, queriesA[idx])}
            oninput={(e) => {
              queriesA[idx] = (e.currentTarget as HTMLInputElement).value;
              runSearch('A', idx, queriesA[idx]);
            }}
          />
          {#if teamA[idx]}
            <button class="btn" onclick={() => clearSlot('A', idx)} aria-label="Clear slot">✕</button>
          {/if}
        </div>
        {#if openSlot === `A${idx}` && resultsA[idx].length > 0}
          <div class="dropdown">
            {#each resultsA[idx] as item (item.player_id)}
              <button class="drop-item" onclick={() => pickPlayer('A', idx, item)}>
                <span>
                  <strong>{item.name}</strong>
                  {#if item.usab_id}<span class="mono sub"> · {item.usab_id}</span>{/if}
                </span>
                <span class="mono ord-pill">{fmtOrdinal(item.ordinal)}</span>
              </button>
            {/each}
          </div>
        {/if}
        {#if teamA[idx]}
          <div class="selected-meta mono">
            Rating {fmtOrdinal(slotStats('A', idx)!.ordinal)} (μ {slotStats('A', idx)!.mu.toFixed(2)} ± σ {slotStats('A', idx)!.sigma.toFixed(2)}, {slotStats('A', idx)!.matches_played} matches)
          </div>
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
            placeholder="Type player name or USAB ID..."
            value={queriesB[idx]}
            onfocus={() => runSearch('B', idx, queriesB[idx])}
            oninput={(e) => {
              queriesB[idx] = (e.currentTarget as HTMLInputElement).value;
              runSearch('B', idx, queriesB[idx]);
            }}
          />
          {#if teamB[idx]}
            <button class="btn" onclick={() => clearSlot('B', idx)} aria-label="Clear slot">✕</button>
          {/if}
        </div>
        {#if openSlot === `B${idx}` && resultsB[idx].length > 0}
          <div class="dropdown">
            {#each resultsB[idx] as item (item.player_id)}
              <button class="drop-item" onclick={() => pickPlayer('B', idx, item)}>
                <span>
                  <strong>{item.name}</strong>
                  {#if item.usab_id}<span class="mono sub"> · {item.usab_id}</span>{/if}
                </span>
                <span class="mono ord-pill">{fmtOrdinal(item.ordinal)}</span>
              </button>
            {/each}
          </div>
        {/if}
        {#if teamB[idx]}
          <div class="selected-meta mono">
            Rating {fmtOrdinal(slotStats('B', idx)!.ordinal)} (μ {slotStats('B', idx)!.mu.toFixed(2)} ± σ {slotStats('B', idx)!.sigma.toFixed(2)}, {slotStats('B', idx)!.matches_played} matches)
          </div>
        {/if}
      </div>
    {/each}
  </div>
</div>

{#if predictError}
  <div class="alert-error">{predictError}</div>
{/if}

{#if prediction && predSummary}
  <!-- 1. Win Probability, Stakes & Mirrored Head-to-Head Summary -->
  <div class="card result-card" style="margin-bottom: 18px;">
    <div class="prob-header">
      <div>
        <div class="prob-team team-a-title">{predSummary.labelA}</div>
        <div class="prob-pct num" style="color: #0f766e;">{predSummary.pA.toFixed(1)}%</div>
      </div>

      <div class="quality-center">
        <span class="badge badge-info-pill">
          {qualityLabel(prediction.draw_quality, predSummary.maxP)}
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

      <div style="text-align: right;">
        <div class="prob-team team-b-title">{predSummary.labelB}</div>
        <div class="prob-pct num" style="color: #1d4ed8;">{predSummary.pB.toFixed(1)}%</div>
      </div>
    </div>

    <div class="prob-bar" aria-label="Win probability bar">
      <div class="prob-fill-a" style="width: {predSummary.pA.toFixed(2)}%"></div>
      <div class="prob-fill-b" style="width: {predSummary.pB.toFixed(2)}%"></div>
    </div>

    <!-- Projected Rating Stakes -->
    <div class="stakes-bar">
      <div class="stakes-title">
        <strong>Projected Rating Stakes</strong>
        <InfoTip
          align="left"
          label="About Rating Stakes"
          text="Estimated rating gain/loss if they played today: lower end is a close win (e.g. 21–18), higher end is a dominant win (e.g. 21–10)."
        />
      </div>
      {#if singlesContext}
        <div class="stakes-grid">
          <div class="stake-pill stake-a">
            <span class="stake-scenario">If <strong>{singlesContext.sA.name}</strong> wins:</span>
            <span class="mono">
              <span class="delta-pos">{fmtDelta(singlesContext.sA.close_win_delta)} to {fmtDelta(singlesContext.sA.dominant_win_delta)}</span>
              <span class="stake-opp">({singlesContext.sB.name}: <span class="delta-neg">{fmtDelta(singlesContext.sB.close_loss_delta)} to {fmtDelta(singlesContext.sB.dominant_loss_delta)}</span>)</span>
            </span>
          </div>
          <div class="stake-pill stake-b">
            <span class="stake-scenario">If <strong>{singlesContext.sB.name}</strong> wins:</span>
            <span class="mono">
              <span class="delta-pos">{fmtDelta(singlesContext.sB.close_win_delta)} to {fmtDelta(singlesContext.sB.dominant_win_delta)}</span>
              <span class="stake-opp">({singlesContext.sA.name}: <span class="delta-neg">{fmtDelta(singlesContext.sA.close_loss_delta)} to {fmtDelta(singlesContext.sA.dominant_loss_delta)}</span>)</span>
            </span>
          </div>
        </div>
      {:else}
        <div class="stakes-grid">
          <div class="stake-pill stake-a">
            <div class="stake-scenario">If <strong>Team A</strong> wins:</div>
            {#each prediction.rating_stakes.team_a as s}
              <div class="mono stake-line">
                {s.name}: <span class="delta-pos">{fmtDelta(s.close_win_delta)} to {fmtDelta(s.dominant_win_delta)}</span>
              </div>
            {/each}
          </div>
          <div class="stake-pill stake-b">
            <div class="stake-scenario">If <strong>Team B</strong> wins:</div>
            {#each prediction.rating_stakes.team_b as s}
              <div class="mono stake-line">
                {s.name}: <span class="delta-pos">{fmtDelta(s.close_win_delta)} to {fmtDelta(s.dominant_win_delta)}</span>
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
              <th class="cmp-side cmp-a">
                <a
                  href="{singlesContext.pA.player_url}?ladder={ratingSet}_{discipline}"
                  onclick={(e) => {
                    e.preventDefault();
                    router.navigate(`${singlesContext!.pA.player_url}?ladder=${ratingSet}_${discipline}`);
                  }}
                >
                  {singlesContext.pA.name}
                </a>
              </th>
              <th class="cmp-label-head">Tale of the Tape ({ladderLabel})</th>
              <th class="cmp-side cmp-b">
                <a
                  href="{singlesContext.pB.player_url}?ladder={ratingSet}_{discipline}"
                  onclick={(e) => {
                    e.preventDefault();
                    router.navigate(`${singlesContext!.pB.player_url}?ladder=${ratingSet}_${discipline}`);
                  }}
                >
                  {singlesContext.pB.name}
                </a>
              </th>
            </tr>
          </thead>
          <tbody>
            <tr>
              <td class="cmp-val cmp-a num {singlesContext.pA.ordinal >= singlesContext.pB.ordinal ? 'cmp-lead-a' : ''}">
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
                <span class="mono cmp-sub">(μ {singlesContext.pA.mu.toFixed(1)} ± σ {singlesContext.pA.sigma.toFixed(1)})</span>
              </td>
              <td class="cmp-metric">
                Confidence
                <InfoTip
                  align="center"
                  label="About Rating Confidence"
                  text="Based on uncertainty (σ) and matches played. High (σ ≤ 4.5), Medium (σ ≤ 6.2), or Provisional (< 5 rated matches)."
                />
              </td>
              <td class="cmp-val cmp-b">
                <span class="conf-dot {singlesContext.confB.cls}"></span>
                {singlesContext.confB.label}
                <span class="mono cmp-sub">(μ {singlesContext.pB.mu.toFixed(1)} ± σ {singlesContext.pB.sigma.toFixed(1)})</span>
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
                <td class="cmp-metric">vs Common Opponents ({filteredCommonOpponents.length})</td>
                <td class="cmp-val cmp-b mono">
                  {commonTotals.bWins}W–{commonTotals.bLosses}L
                  <span class="cmp-sub">({fmtWinPct(commonTotals.bWins, commonTotals.bLosses)})</span>
                </td>
              </tr>
            {/if}
          </tbody>
        </table>
      </div>
    {:else}
      <!-- 2v2 Doubles Breakdown -->
      <div class="grid-2" style="margin-top: 18px;">
        <div>
          <h3 class="breakdown-title team-a-title">
            Team A Breakdown
            <InfoTip
              align="left"
              label="About Rating Confidence"
              text="Confidence reflects rating uncertainty (σ) and matches played — not skill level. High (σ ≤ 4.5), Medium (σ ≤ 6.2), Low (σ > 6.2), or Provisional (< 5 rated matches)."
            />
          </h3>
          {#each prediction.team_a_players as p}
            <div class="breakdown-row">
              <div>
                <a
                  href="{p.player_url}?ladder={ratingSet}_{discipline}"
                  onclick={(e) => {
                    e.preventDefault();
                    router.navigate(`${p.player_url}?ladder=${ratingSet}_${discipline}`);
                  }}
                >
                  <strong>{p.name}</strong>
                </a>
                <div class="sub">{playerAffiliation(p)} · {p.wins}W–{p.losses}L</div>
              </div>
              <div class="mono" style="text-align: right;">
                <strong>{fmtOrdinal(p.ordinal)}</strong>
                <div class="sub" title="Skill μ {p.mu.toFixed(2)} ± uncertainty σ {p.sigma.toFixed(2)}">
                  <span class="conf-dot {confidenceInfo(p.sigma, p.is_provisional).cls}"></span>{confidenceInfo(p.sigma, p.is_provisional).label === 'Provisional'
                    ? 'Provisional'
                    : `${confidenceInfo(p.sigma, p.is_provisional).label} confidence`} · {p.rank_overall ? `Rank #${p.rank_overall.toLocaleString()}` : 'Unrated'}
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
              text="Confidence reflects rating uncertainty (σ) and matches played — not skill level. High (σ ≤ 4.5), Medium (σ ≤ 6.2), Low (σ > 6.2), or Provisional (< 5 rated matches)."
            />
          </h3>
          {#each prediction.team_b_players as p}
            <div class="breakdown-row">
              <div>
                <a
                  href="{p.player_url}?ladder={ratingSet}_{discipline}"
                  onclick={(e) => {
                    e.preventDefault();
                    router.navigate(`${p.player_url}?ladder=${ratingSet}_{discipline}`);
                  }}
                >
                  <strong>{p.name}</strong>
                </a>
                <div class="sub">{playerAffiliation(p)} · {p.wins}W–{p.losses}L</div>
              </div>
              <div class="mono" style="text-align: right;">
                <strong>{fmtOrdinal(p.ordinal)}</strong>
                <div class="sub" title="Skill μ {p.mu.toFixed(2)} ± uncertainty σ {p.sigma.toFixed(2)}">
                  <span class="conf-dot {confidenceInfo(p.sigma, p.is_provisional).cls}"></span>{confidenceInfo(p.sigma, p.is_provisional).label === 'Provisional'
                    ? 'Provisional'
                    : `${confidenceInfo(p.sigma, p.is_provisional).label} confidence`} · {p.rank_overall ? `Rank #${p.rank_overall.toLocaleString()}` : 'Unrated'}
                </div>
              </div>
            </div>
          {/each}
        </div>
      </div>
    {/if}
  </div>

  <!-- 2. Dual-Line Rating History Comparison (1v1 Singles) -->
  {#if prediction.discipline === 'singles' && (prediction.team_a_history.length > 0 || prediction.team_b_history.length > 0)}
    <div class="card" style="margin-bottom: 18px;">
      <DualRatingChart
        nameA={prediction.team_a_players[0].name}
        nameB={prediction.team_b_players[0].name}
        pointsA={prediction.team_a_history}
        pointsB={prediction.team_b_history}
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
        {#if prediction.discipline === 'singles' && prediction.h2h_exact_a_wins + prediction.h2h_exact_b_wins > 0}
          <p class="section-sub">
            {prediction.team_a_players[0].name}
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
            class={{ active: doublesH2hMode === 'exact' }}
            onclick={() => {
              doublesH2hMode = 'exact';
              showAllDirectMatches = false;
            }}
          >
            Exact Pairings ({exactDirectMatches.length})
          </button>
          <button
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
              <th>Date</th>
              <th>Event / Round</th>
              <th>Type</th>
              <th>Winner</th>
              <th>Score</th>
              <th class="text-right">
                Rating Δ<InfoTip
                  align="right"
                  label="About Rating Change"
                  text="Rating change from this match for Team A (teal) / Team B (blue). '—' means unrated (e.g. walkover)."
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
                          onclick={(e) => {
                            e.preventDefault();
                            router.navigate(`${wp.player_url}?ladder=${ratingSet}_{discipline}`);
                          }}
                        >
                          {wp.name}
                        </a>
                      {/each}
                    </span>
                    {#if m.status === 'retired'}
                      <span class="badge badge-prov" style="margin-left: 4px;">Ret.</span>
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
                    <span class={(m.team_a_delta ?? 0) >= 0 ? 'delta-pos' : 'delta-neg'}>
                      {m.team_a_delta !== null ? fmtDelta(m.team_a_delta) : '—'}
                    </span>
                    <span class="sub"> / </span>
                    <span class={(m.team_b_delta ?? 0) >= 0 ? 'delta-pos' : 'delta-neg'}>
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
          <button class="btn" onclick={() => (showAllDirectMatches = !showAllDirectMatches)}>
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
            Click any opponent row to compare exact scores, dates, and events side-by-side.
          </p>
        </div>

        <div class="segmented" role="group" aria-label="Common opponents timeframe">
          <button
            class={{ active: commonTimeframe === 'all' }}
            onclick={() => {
              commonTimeframe = 'all';
              showAllCommon = false;
            }}
          >
            All time
          </button>
          <button
            class={{ active: commonTimeframe === '1y' }}
            onclick={() => {
              commonTimeframe = '1y';
              showAllCommon = false;
            }}
          >
            Past year
          </button>
          <button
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
                <th rowspan="2" style="vertical-align: bottom;">Common Opponent · Rating</th>
                <th colspan="2" class="group-a">{singlesContext.pA.name}</th>
                <th colspan="2" class="group-b">{singlesContext.pB.name}</th>
              </tr>
              <tr class="common-sub-head">
                <th class="text-right">W–L</th>
                <th class="text-right">Win %</th>
                <th class="text-right">W–L</th>
                <th class="text-right">Win %</th>
              </tr>
            </thead>
            <tbody>
              {#each visibleCommonOpponents as row (row.opponent.player_id)}
                <tr
                  class={['common-row', { expanded: !!expandedOpponents[row.opponent.player_id] }]}
                  onclick={() => toggleCommonExpand(row.opponent.player_id)}
                >
                  <td>
                    <div class="common-opp-cell">
                      <span class="expand-caret">{expandedOpponents[row.opponent.player_id] ? '▾' : '▸'}</span>
                      <a
                        href="{row.opponent.player_url}?ladder={ratingSet}_{discipline}"
                        class="opp-link"
                        onclick={(e) => {
                          e.preventDefault();
                          e.stopPropagation();
                          router.navigate(`${row.opponent.player_url}?ladder=${ratingSet}_{discipline}`);
                        }}
                      >
                        {row.opponent.name}
                      </a>
                      <span class="mono opp-rating" title="Opponent's current rating (higher is stronger)">
                        {fmtOrdinal(row.opponent.ordinal)}
                      </span>
                      <span
                        class="conf-dot {row.oppConf.cls}"
                        title="Confidence: {row.oppConf.label} (σ {row.opponent.sigma.toFixed(1)})"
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
                              <span class="mono mini-score">{m.raw_score ?? '—'}</span>
                              <span class="mini-event">
                                {m.event_name}{m.round_name ? ` · ${m.round_name}` : ''}
                              </span>
                              {#if m.delta_ordinal !== null}
                                <span class="mono mini-delta {m.delta_ordinal >= 0 ? 'delta-pos' : 'delta-neg'}">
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
                              <span class="mono mini-score">{m.raw_score ?? '—'}</span>
                              <span class="mini-event">
                                {m.event_name}{m.round_name ? ` · ${m.round_name}` : ''}
                              </span>
                              {#if m.delta_ordinal !== null}
                                <span class="mono mini-delta {m.delta_ordinal >= 0 ? 'delta-pos' : 'delta-neg'}">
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
            <button class="btn" onclick={() => (showAllCommon = !showAllCommon)}>
              {showAllCommon
                ? 'Show fewer opponents'
                : `Show all ${filteredCommonOpponents.length} common opponents`}
            </button>
          </div>
        {/if}
      {/if}
    </div>
  {/if}
{:else if !predicting}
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
  }
  .drop-item:hover {
    background: var(--surface-muted);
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
  }
  .prob-header {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
    flex-wrap: wrap;
    margin-bottom: 12px;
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
  .h2h-compare-wrap {
    margin-top: 18px;
    overflow-x: auto;
  }
  .h2h-compare-table {
    width: 100%;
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
    white-space: nowrap;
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
    background: #059669;
  }
  .conf-med {
    background: #d97706;
  }
  .conf-low {
    background: #94a3b8;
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
    grid-template-columns: repeat(auto-fit, minmax(290px, 1fr));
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
