<script lang="ts">
  import { untrack } from 'svelte';
  import InfoTip from '../components/InfoTip.svelte';
  import RatingChart from '../components/RatingChart.svelte';
  import {
    deltaClass,
    fmtDelta,
    fmtOrdinal,
    getPlayerDetail,
    isAbortError,
    type HistoryPoint,
    type MetaResponse,
    type PlayerDetailResponse,
    type RatingCard,
  } from '../lib/api';
  import { handleLinkClick, router } from '../lib/router.svelte';

  interface Props {
    playerKey: string;
    meta?: MetaResponse | null;
  }

  let { playerKey, meta = null }: Props = $props();
  let provMin = $derived(meta?.openskill.provisional_min_matches ?? 5);
  let hasClubData = $derived((meta?.club_matches_count ?? 0) > 0);

  type LadderKey = 'usab_singles' | 'usab_doubles' | 'club_singles' | 'club_doubles';
  const validLadders: LadderKey[] = ['usab_singles', 'usab_doubles', 'club_singles', 'club_doubles'];

  function parseLadderParam(raw: string | null): LadderKey | null {
    return raw && validLadders.includes(raw as LadderKey) ? (raw as LadderKey) : null;
  }

  let loading = $state(true);
  let error = $state<string | null>(null);
  let player = $state<PlayerDetailResponse | null>(null);
  let selectedChart = $state<LadderKey>(
    parseLadderParam(router.queryParams().get('ladder')) ?? 'usab_singles'
  );
  let showAllMatches = $state(router.queryParams().get('matches') === 'all');
  let showAllRows = $state(false);
  let reloadNonce = $state(0);

  function syncUrl(canonicalPath?: string) {
    const path = canonicalPath ?? player?.player_url ?? window.location.pathname;
    router.replacePathAndQuery(path, {
      ladder: selectedChart,
      matches: showAllMatches ? 'all' : null,
    });
  }

  // Re-sync ladder/matches toggles on browser Back/Forward navigation on the same player
  let lastNavVersion = router.navVersion;
  $effect(() => {
    const nv = router.navVersion;
    if (nv !== lastNavVersion) {
      lastNavVersion = nv;
      const qs = router.queryParams();
      const urlLadder = parseLadderParam(qs.get('ladder'));
      if (urlLadder) selectedChart = urlLadder;
      showAllMatches = qs.get('matches') === 'all';
      showAllRows = false;
    }
  });

  // Coerce club_* ladder selections back to usab_* when no active club matches exist
  $effect(() => {
    if (meta !== null && !hasClubData && selectedChart.startsWith('club_')) {
      selectedChart = selectedChart === 'club_doubles' ? 'usab_doubles' : 'usab_singles';
      if (player) syncUrl();
    }
  });

  let reqSeq = 0;

  $effect(() => {
    void reloadNonce;
    const key = playerKey;
    const qs = untrack(() => router.queryParams());
    const urlLadder = parseLadderParam(qs.get('ladder'));
    const urlAll = qs.get('matches') === 'all';
    if (urlLadder) selectedChart = urlLadder;
    showAllMatches = urlAll;
    showAllRows = false;
    untrack(() => {
      if (player && player.player_key !== key && String(player.player_id) !== key) {
        player = null;
      }
    });

    const controller = new AbortController();
    const currentSeq = ++reqSeq;
    loading = true;
    error = null;

    getPlayerDetail(key, controller.signal)
      .then((res) => {
        if (currentSeq !== reqSeq) return;
        player = res;
        document.title = `${res.name} — ShuttleSkill`;
        // Preserve discipline if coercing a club_* URL param when no club matches exist;
        // otherwise auto-pick first populated ladder only when URL didn't specify one.
        if (urlLadder && meta !== null && !hasClubData && urlLadder.startsWith('club_')) {
          selectedChart = urlLadder === 'club_doubles' ? 'usab_doubles' : 'usab_singles';
        } else if (!urlLadder) {
          if (res.history.usab_singles.length > 0) selectedChart = 'usab_singles';
          else if (res.history.usab_doubles.length > 0) selectedChart = 'usab_doubles';
          else if (hasClubData && res.history.club_singles.length > 0) selectedChart = 'club_singles';
          else if (hasClubData && res.history.club_doubles.length > 0) selectedChart = 'club_doubles';
          else selectedChart = 'usab_singles';
        }
        syncUrl(res.player_url);
      })
      .catch((e) => {
        if (isAbortError(e)) return;
        if (currentSeq === reqSeq) {
          error = e instanceof Error ? e.message : String(e);
        }
      })
      .finally(() => {
        if (currentSeq === reqSeq) {
          loading = false;
        }
      });

    return () => controller.abort();
  });

  const ladderDefs: {
    key: LadderKey;
    label: string;
  }[] = [
    { key: 'usab_singles', label: 'USAB Singles' },
    { key: 'usab_doubles', label: 'USAB Doubles' },
    { key: 'club_singles', label: 'USAB + Club Singles' },
    { key: 'club_doubles', label: 'USAB + Club Doubles' },
  ];

  let visibleLadderDefs = $derived(
    hasClubData ? ladderDefs : ladderDefs.filter((l) => l.key.startsWith('usab_'))
  );

  function getCard(p: PlayerDetailResponse, key: LadderKey): RatingCard | null {
    return p.ratings[key];
  }

  function getHistory(p: PlayerDetailResponse, key: LadderKey): HistoryPoint[] {
    return p.history[key];
  }

  function topPercentLabel(rank: number, total: number): string | null {
    if (total <= 0 || rank <= 0) return null;
    const pct = (rank / total) * 100;
    if (pct > 50) return null;
    if (pct < 1) return 'Top 1%';
    return `Top ${Math.ceil(pct)}%`;
  }

  let ratingCards = $derived(
    player ? visibleLadderDefs.map((ld) => ({ ld, card: getCard(player!, ld.key) })) : []
  );

  let selectedLadderLabel = $derived(
    ladderDefs.find((l) => l.key === selectedChart)?.label ?? ''
  );

  let liveRating = $derived.by(() => {
    const card = player ? getCard(player, selectedChart) : null;
    if (!player || !card) return null;
    const asOfDate = isUsabLadder ? player.as_of_date : player.club_as_of_date;
    return { asOfDate, ordinal: card.ordinal, sigma: card.sigma };
  });

  let isUsabLadder = $derived(selectedChart.startsWith('usab_'));
  let showUsabDelta = $derived(showAllMatches || isUsabLadder);
  let showClubDelta = $derived(hasClubData && (showAllMatches || !isUsabLadder));
  let tableColSpan = $derived(6 + (showUsabDelta ? 1 : 0) + (showClubDelta ? 1 : 0));
  let selectedSet = $derived(isUsabLadder ? 'usab' : 'club');
  let selectedDisc = $derived(selectedChart.endsWith('_singles') ? 'singles' : 'doubles');

  function h2hUrlForPlayer(playerKeyStr: string): string {
    const qs = new URLSearchParams({
      set: selectedSet,
      discipline: selectedDisc,
      a: playerKeyStr,
    });
    return `/predict?${qs.toString()}`;
  }

  function h2hUrlForMatch(
    p: PlayerDetailResponse,
    m: PlayerDetailResponse['matches'][number]
  ): string | null {
    const set = hasClubData && m.source === 'club' ? 'club' : selectedSet;
    if (m.discipline === 'singles' && m.opponents.length === 1) {
      const qs = new URLSearchParams({
        set,
        discipline: 'singles',
        a: p.player_key,
        b: m.opponents[0].player_key,
      });
      return `/predict?${qs.toString()}`;
    }
    if (m.discipline === 'doubles' && m.partner && m.opponents.length === 2) {
      const qs = new URLSearchParams({
        set,
        discipline: 'doubles',
        a: `${p.player_key},${m.partner.player_key}`,
        b: `${m.opponents[0].player_key},${m.opponents[1].player_key}`,
      });
      return `/predict?${qs.toString()}`;
    }
    return null;
  }

  let ladderMatches = $derived.by(() => {
    if (!player) return [];
    const wantDisc = selectedChart.endsWith('_singles') ? 'singles' : 'doubles';
    const wantUsabOnly = selectedChart.startsWith('usab_');
    return player.matches.filter((m) => {
      if (m.discipline !== wantDisc) return false;
      if (wantUsabOnly && m.source !== 'usab') return false;
      return true;
    });
  });

  let ladderRatedCount = $derived(player ? getHistory(player, selectedChart).length : 0);

  let ladderCountSummary = $derived(
    ladderMatches.length === ladderRatedCount
      ? `${ladderMatches.length}`
      : `${ladderMatches.length} · ${ladderRatedCount} rated`
  );

  let displayedMatches = $derived(
    player ? (showAllMatches ? player.matches : ladderMatches) : []
  );

  let matchRows = $derived.by(() => {
    if (!player) return [];
    const slice = showAllRows ? displayedMatches : displayedMatches.slice(0, 50);
    return slice.map((m) => ({
      m,
      h2hHref: h2hUrlForMatch(player!, m),
    }));
  });

  function selectLadder(key: LadderKey) {
    selectedChart = key;
    showAllMatches = false;
    showAllRows = false;
    syncUrl();
  }
</script>

<div class="back-row">
  <a href="/" onclick={(e) => handleLinkClick(e, '/')}>
    ← Back to Leaderboard
  </a>
</div>

{#if loading}
  <div class="card">Loading player rating profile...</div>
{:else if error}
  <div class="alert-error error-row">
    <span>{error}</span>
    <button type="button" class="btn" onclick={() => (reloadNonce += 1)}>Retry</button>
  </div>
{:else if player}
  <div class="page-header">
    <div>
      <div class="title-badges">
        <h1 class="page-title">{player.name}</h1>
        {#if player.is_international}
          <span class="badge badge-intl">{player.country ?? 'INTL'}</span>
        {/if}
      </div>
      <p class="page-subtitle">
        {#if player.gender}{player.gender} · {/if}
        {player.age_group === 'open' ? 'Open / Adult' : player.age_group}
        {#if player.clubs.length > 0} · {player.clubs.join(', ')}{/if}
        {#if player.states.length > 0} ({player.states.join(', ')}){/if}
        {#if player.usab_id} · <span class="mono">USAB #{player.usab_id}</span>{/if}
      </p>
    </div>

    <div class="header-actions">
      <a
        href={h2hUrlForPlayer(player.player_key)}
        class="btn"
        onclick={(e) => handleLinkClick(e, h2hUrlForPlayer(player!.player_key))}
      >
        Compare Head-to-Head →
      </a>
      {#if player.feathers_url}
        <a
          href={player.feathers_url}
          target="_blank"
          rel="noopener noreferrer"
          class="btn btn-primary"
        >
          View full USAB profile on 16feathers.org ↗
        </a>
      {/if}
    </div>
  </div>

  <div class={hasClubData ? 'grid-4' : 'grid-2'} style="margin-bottom: 18px;">
    {#each ratingCards as { ld, card }}
      <div class={['card', 'rating-card', { selected: selectedChart === ld.key }]}>
        <button
          type="button"
          class="rc-select-btn"
          aria-pressed={selectedChart === ld.key}
          onclick={() => selectLadder(ld.key)}
        >
          <div class="rc-top">
            <span class="rc-label">{ld.label}</span>
            {#if card?.is_provisional}
              <span
                class="badge badge-prov"
                title="Provisional: fewer than {provMin} rated matches in this ladder; rating is still settling"
              >
                Prov
              </span>
            {/if}
          </div>
          {#if card}
            <div class="rc-ord-row">
              <span class="rc-ord num">{fmtOrdinal(card.ordinal)}</span>
              <span
                class="rc-scale-cue"
                title="Higher rating is stronger (starts at 1500; typical range ~800–3200)"
              >
                Higher ↑
              </span>
            </div>
          {:else}
            <div class="rc-unrated">Unrated</div>
          {/if}
        </button>

        {#if card}
          <div class="rc-sub mono">
            Skill μ {card.mu.toFixed(2)} ± σ {card.sigma.toFixed(2)}
            <InfoTip
              align="left"
              label="About Skill and Uncertainty"
              text="μ is estimated skill and σ is uncertainty (shrinks with matches played and grows after time away). Rating = 1500 + 20 × (μ − 3σ). Higher is stronger."
            />
          </div>
          <div class="rc-meta">
            <span>
              Rank #{card.rank_overall.toLocaleString()}{#if card.ladder_total > 0}
                <span class="rc-total"> / {card.ladder_total.toLocaleString()}</span>
              {/if}
              {#if topPercentLabel(card.rank_overall, card.ladder_total)}
                <span class="rc-pct">{topPercentLabel(card.rank_overall, card.ladder_total)}</span>
              {/if}
            </span>
            <span class="mono">{card.wins}W–{card.losses}L</span>
            <span
              class="mono {deltaClass(card.last_delta_ordinal)}"
              title="Rating change from most recent rated match"
            >
              {fmtDelta(card.last_delta_ordinal)}
            </span>
          </div>
        {/if}
      </div>
    {/each}
  </div>

  <div class="card" style="margin-bottom: 18px;">
    <div class="controls-row">
      <div class="segmented" role="group" aria-label="History ladder">
        {#each visibleLadderDefs as ld}
          <button
            type="button"
            aria-pressed={selectedChart === ld.key}
            class={{ active: selectedChart === ld.key }}
            onclick={() => selectLadder(ld.key)}
          >
            {ld.label} ({getHistory(player, ld.key).length})
          </button>
        {/each}
      </div>
    </div>

    <RatingChart
      points={getHistory(player, selectedChart)}
      label={selectedLadderLabel}
      live={liveRating}
    />
  </div>

  <div class="card">
    <div class="matches-header">
      <h2 class="section-title" style="margin: 0;">
        Match History &amp; Rating Deltas —
        {#if showAllMatches}
          All Matches ({player.matches.length})
        {:else}
          {selectedLadderLabel} ({ladderCountSummary})
        {/if}
      </h2>
      <div class="segmented" role="group" aria-label="Match history filter">
        <button
          type="button"
          aria-pressed={!showAllMatches}
          class={{ active: !showAllMatches }}
          onclick={() => {
            showAllMatches = false;
            showAllRows = false;
            syncUrl();
          }}
        >
          {selectedLadderLabel} ({ladderMatches.length})
        </button>
        <button
          type="button"
          aria-pressed={showAllMatches}
          class={{ active: showAllMatches }}
          onclick={() => {
            showAllMatches = true;
            showAllRows = false;
            syncUrl();
          }}
        >
          All Matches ({player.matches.length})
        </button>
      </div>
    </div>
    <div class="table-wrap">
      <table>
        <thead>
          <tr>
            <th scope="col">Date</th>
            <th scope="col">Event / Round</th>
            <th scope="col">Type</th>
            <th scope="col">Result</th>
            <th scope="col">Score</th>
            <th scope="col">Partner / Opponents</th>
            {#if showUsabDelta}
              <th scope="col" class="text-right">
                USAB Δ<InfoTip
                  align="right"
                  label="About USAB Rating Change"
                  text="Rating change on the USAB ladder from this match. Positive (+) means rating went up; '—' means unrated (such as a walkover)."
                />
              </th>
            {/if}
            {#if showClubDelta}
              <th scope="col" class="text-right">
                + Club Δ<InfoTip
                  align="right"
                  label="About Combined Club Rating Change"
                  text="Rating change on the USAB + Club combined ladder from this match. Positive (+) means rating went up; '—' means unrated (such as a walkover)."
                />
              </th>
            {/if}
          </tr>
        </thead>
        <tbody>
          {#if displayedMatches.length === 0}
            <tr>
              <td colspan={tableColSpan} style="text-align:center; padding: 28px; color: var(--text-subtle);">
                No matches recorded for this filter yet.
                {#if !showAllMatches && player.matches.length > 0}
                  <button
                    type="button"
                    class="inline-action"
                    onclick={() => {
                      showAllMatches = true;
                      syncUrl();
                    }}
                  >
                    Show all {player.matches.length} matches
                  </button>
                {/if}
              </td>
            </tr>
          {:else}
            {#each matchRows as { m, h2hHref } (m.match_id)}
              <tr>
                <td class="mono" style="white-space: nowrap;">{m.played_date}</td>
                <td>
                  <div style="font-weight: 500;">{m.event_name}</div>
                  <div class="sub-line">
                    {m.category ?? m.discipline}{m.age_group ? ` ${m.age_group}` : ''}
                    {m.round_name ? ` · ${m.round_name}` : ''}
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
                    <span class="badge {m.won ? 'badge-win' : 'badge-loss'}">
                      {m.won ? 'Win' : 'Loss'}
                    </span>
                    {#if m.status === 'retired'}
                      <span class="badge badge-prov" style="margin-left:4px;">Retired</span>
                    {/if}
                  {/if}
                </td>
                <td class="mono" style="white-space: nowrap;">{m.raw_score ?? '—'}</td>
                <td>
                  {#if m.partner}
                    <div class="sub-line">
                      w/
                      <a
                        href="{m.partner.player_url}?ladder={selectedChart}"
                        onclick={(e) => handleLinkClick(e, `${m.partner!.player_url}?ladder=${selectedChart}`)}
                      >
                        {m.partner.name}
                      </a>
                    </div>
                  {/if}
                  <div>
                    vs
                    {#each m.opponents as opp, idx}
                      {#if idx > 0}{' / '}{/if}
                      <a
                        href="{opp.player_url}?ladder={selectedChart}"
                        onclick={(e) => handleLinkClick(e, `${opp.player_url}?ladder=${selectedChart}`)}
                      >
                        {opp.name}
                      </a>
                      {#if opp.is_international && opp.country}
                        <span class="badge badge-intl" style="margin-left: 3px;">{opp.country}</span>
                      {/if}
                    {/each}
                    {#if h2hHref}
                      <a
                        href={h2hHref}
                        class="h2h-pill"
                        title="Open Head-to-Head comparison and common opponents"
                        onclick={(e) => handleLinkClick(e, h2hHref)}
                      >
                        H2H
                      </a>
                    {/if}
                  </div>
                </td>
                {#if showUsabDelta}
                  <td class="text-right num">
                    {#if m.delta_ordinal_usab !== null}
                      <span class={deltaClass(m.delta_ordinal_usab)}>
                        {fmtDelta(m.delta_ordinal_usab)}
                      </span>
                    {:else}
                      <span class="delta-zero">—</span>
                    {/if}
                  </td>
                {/if}
                {#if showClubDelta}
                  <td class="text-right num">
                    {#if m.delta_ordinal_club !== null}
                      <span class={deltaClass(m.delta_ordinal_club)}>
                        {fmtDelta(m.delta_ordinal_club)}
                      </span>
                    {:else}
                      <span class="delta-zero">—</span>
                    {/if}
                  </td>
                {/if}
              </tr>
            {/each}
          {/if}
        </tbody>
      </table>
    </div>

    {#if displayedMatches.length > 50}
      <div class="show-more-row">
        <button type="button" class="btn" onclick={() => (showAllRows = !showAllRows)}>
          {showAllRows ? 'Show first 50 matches' : `Show all ${displayedMatches.length} matches`}
        </button>
      </div>
    {/if}
  </div>
{/if}

<style>
  .back-row {
    margin-bottom: 12px;
    font-size: 0.9rem;
  }
  .error-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }
  .title-badges {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
  }
  .header-actions {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }
  .h2h-pill {
    display: inline-flex;
    align-items: center;
    margin-left: 6px;
    padding: 1px 6px;
    border-radius: 5px;
    font-size: 0.7rem;
    font-weight: 700;
    letter-spacing: 0.03em;
    background: var(--accent-soft);
    color: var(--accent-soft-text);
    border: 1px solid #99f6e4;
    vertical-align: middle;
  }
  .h2h-pill:hover {
    background: var(--accent);
    color: #fff;
    border-color: var(--accent);
    text-decoration: none;
  }
  .rating-card {
    position: relative;
    padding: 16px;
    text-align: left;
    width: 100%;
    cursor: pointer;
    transition: border-color 0.15s, box-shadow 0.15s;
  }
  .rating-card:hover {
    border-color: var(--border-strong);
  }
  .rating-card.selected {
    border-color: var(--accent);
    box-shadow: 0 0 0 1px var(--accent);
  }
  .rc-select-btn {
    display: block;
    width: 100%;
    border: none;
    background: transparent;
    padding: 0;
    text-align: left;
    font: inherit;
    color: inherit;
    cursor: pointer;
  }
  .rc-select-btn::after {
    content: '';
    position: absolute;
    inset: 0;
    border-radius: inherit;
  }
  .rc-sub :global(.tip-wrap) {
    position: relative;
    z-index: 2;
  }
  .matches-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    flex-wrap: wrap;
    margin-bottom: 14px;
  }
  .rc-top {
    display: flex;
    justify-content: space-between;
    align-items: center;
    margin-bottom: 8px;
  }
  .rc-label {
    font-size: 0.82rem;
    font-weight: 700;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--text-subtle);
  }
  .rc-ord-row {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 8px;
  }
  .rc-ord {
    font-size: 1.8rem;
    font-weight: 800;
    letter-spacing: -0.03em;
    line-height: 1.1;
  }
  .rc-scale-cue {
    font-size: 0.72rem;
    font-weight: 600;
    color: var(--accent-soft-text);
    background: var(--accent-soft);
    padding: 2px 6px;
    border-radius: 999px;
    white-space: nowrap;
  }
  .rc-sub {
    font-size: 0.82rem;
    color: var(--text-muted);
    margin-top: 4px;
    display: flex;
    align-items: center;
  }
  .rc-meta {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
    margin-top: 12px;
    padding-top: 10px;
    border-top: 1px solid var(--border);
    font-size: 0.8rem;
    color: var(--text-muted);
  }
  .rc-total {
    color: var(--text-subtle);
  }
  .rc-pct {
    margin-left: 4px;
    font-size: 0.72rem;
    font-weight: 600;
    color: var(--accent);
  }
  .rc-unrated {
    color: var(--text-subtle);
    padding: 20px 0;
    font-size: 0.95rem;
  }
  .section-title {
    margin: 0 0 14px;
    font-size: 1.1rem;
  }
  .sub-line {
    font-size: 0.79rem;
    color: var(--text-subtle);
  }
  .inline-action {
    background: none;
    border: none;
    margin-left: 8px;
    padding: 0;
    font: inherit;
    font-weight: 600;
    color: var(--accent);
    cursor: pointer;
  }
  .inline-action:hover {
    text-decoration: underline;
  }
  .show-more-row {
    margin-top: 14px;
    text-align: center;
  }
</style>
