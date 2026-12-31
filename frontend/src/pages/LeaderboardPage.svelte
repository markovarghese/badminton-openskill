<script lang="ts">
  import InfoTip from '../components/InfoTip.svelte';
  import {
    deltaClass,
    fmtDelta,
    fmtOrdinal,
    getRankings,
    isAbortError,
    type Discipline,
    type MetaResponse,
    type RankingsResponse,
    type RatingSet,
  } from '../lib/api';
  import { handleLinkClick, router } from '../lib/router.svelte';

  interface Props {
    meta: MetaResponse | null;
  }

  let { meta }: Props = $props();

  let provMin = $derived(meta?.openskill.provisional_min_matches ?? 5);
  let hasClubData = $derived((meta?.club_matches_count ?? 0) > 0);

  function readStateFromUrl() {
    const qs = router.queryParams();
    const p = Number(qs.get('page'));
    return {
      ratingSet: (qs.get('set') === 'club' ? 'club' : 'usab') as RatingSet,
      discipline: (qs.get('discipline') === 'doubles' ? 'doubles' : 'singles') as Discipline,
      gender: qs.get('gender') === 'M' || qs.get('gender') === 'F' ? qs.get('gender')! : 'all',
      ageGroup: qs.get('age_group') || 'all',
      club: qs.get('club') || 'all',
      stateFilter: qs.get('state') || 'all',
      includeProvisional: qs.get('provisional') !== 'false',
      includeInternational: qs.get('international') !== 'false',
      searchText: qs.get('q') || '',
      page: Number.isInteger(p) && p >= 1 ? p : 1,
    };
  }

  const init = readStateFromUrl();
  let ratingSet = $state<RatingSet>(init.ratingSet);
  let discipline = $state<Discipline>(init.discipline);
  let gender = $state<string>(init.gender);
  let ageGroup = $state<string>(init.ageGroup);
  let club = $state<string>(init.club);
  let stateFilter = $state<string>(init.stateFilter);
  let includeProvisional = $state<boolean>(init.includeProvisional);
  let includeInternational = $state<boolean>(init.includeInternational);
  let searchText = $state<string>(init.searchText);
  let debouncedSearch = $state<string>(init.searchText);
  let page = $state<number>(init.page);
  const pageSize = 50;

  let loading = $state(false);
  let error = $state<string | null>(null);
  let data = $state<RankingsResponse | null>(null);
  let showGuide = $state(false);
  let reloadNonce = $state(0);

  let lastNavVersion = router.navVersion;
  $effect(() => {
    const nv = router.navVersion;
    if (nv !== lastNavVersion) {
      lastNavVersion = nv;
      const next = readStateFromUrl();
      ratingSet = next.ratingSet;
      discipline = next.discipline;
      gender = next.gender;
      ageGroup = next.ageGroup;
      club = next.club;
      stateFilter = next.stateFilter;
      includeProvisional = next.includeProvisional;
      includeInternational = next.includeInternational;
      searchText = next.searchText;
      debouncedSearch = next.searchText;
      page = next.page;
    }
  });

  // If no active club matches exist, coerce any `?set=club` URL back to `usab`
  $effect(() => {
    if (meta !== null && !hasClubData && ratingSet === 'club') {
      ratingSet = 'usab';
      page = 1;
    }
  });

  // Debounce free-text search by 250ms so typing doesn't fire an API request on every keystroke
  $effect(() => {
    const val = searchText;
    if (val === debouncedSearch) return;
    const handle = window.setTimeout(() => {
      debouncedSearch = val;
      page = 1;
    }, 250);
    return () => window.clearTimeout(handle);
  });

  let reqSeq = 0;

  $effect(() => {
    void reloadNonce;
    const qVal = debouncedSearch.trim();
    router.replaceQuery({
      set: hasClubData && ratingSet !== 'usab' ? ratingSet : null,
      discipline: discipline !== 'singles' ? discipline : null,
      gender: gender !== 'all' ? gender : null,
      age_group: ageGroup !== 'all' ? ageGroup : null,
      club: club !== 'all' ? club : null,
      state: stateFilter !== 'all' ? stateFilter : null,
      provisional: !includeProvisional ? 'false' : null,
      international: !includeInternational ? 'false' : null,
      q: qVal ? qVal : null,
      page: page > 1 ? String(page) : null,
    });

    const params = {
      set: ratingSet,
      discipline,
      gender,
      age_group: ageGroup,
      club,
      state: stateFilter,
      include_provisional: includeProvisional,
      include_international: includeInternational,
      q: qVal,
      page,
      page_size: pageSize,
    };

    const controller = new AbortController();
    const currentSeq = ++reqSeq;
    loading = true;
    error = null;

    getRankings(params, controller.signal)
      .then((res) => {
        if (currentSeq === reqSeq) {
          const maxPage = Math.max(1, Math.ceil(res.total / res.page_size));
          if (res.total > 0 && page > maxPage) {
            page = maxPage;
            return;
          }
          data = res;
        }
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

  function resetPage() {
    page = 1;
  }

  function resetFilters() {
    gender = 'all';
    ageGroup = 'all';
    club = 'all';
    stateFilter = 'all';
    includeProvisional = true;
    includeInternational = true;
    searchText = '';
    debouncedSearch = '';
    page = 1;
  }

  let hasActiveFilters = $derived(
    gender !== 'all' ||
      ageGroup !== 'all' ||
      club !== 'all' ||
      stateFilter !== 'all' ||
      !includeProvisional ||
      !includeInternational ||
      searchText.trim().length > 0
  );

  let totalPages = $derived(data ? Math.max(1, Math.ceil(data.total / data.page_size)) : 1);
</script>

<div class="page-header">
  <div>
    <h1 class="page-title">OpenSkill Leaderboard</h1>
    <p class="page-subtitle">
      Cross-age, cross-gender skill ratings — <strong>higher is stronger</strong> (new players start
      at 1500; typical range ~800–3200).
      <button
        type="button"
        class="guide-toggle"
        aria-expanded={showGuide}
        onclick={() => (showGuide = !showGuide)}
      >
        {showGuide ? 'Hide guide ▴' : 'How to read these ratings ▾'}
      </button>
    </p>
  </div>

  <div class="toggles-group">
    {#if hasClubData}
      <div class="toggle-with-tip">
        <div class="segmented" role="group" aria-label="Rating set">
          <button
            type="button"
            aria-pressed={ratingSet === 'usab'}
            class={{ active: ratingSet === 'usab' }}
            onclick={() => {
              ratingSet = 'usab';
              resetPage();
            }}
          >
            USAB Only
          </button>
          <button
            type="button"
            aria-pressed={ratingSet === 'club'}
            class={{ active: ratingSet === 'club' }}
            onclick={() => {
              ratingSet = 'club';
              resetPage();
            }}
          >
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
      <button
        type="button"
        aria-pressed={discipline === 'singles'}
        class={{ active: discipline === 'singles' }}
        onclick={() => {
          discipline = 'singles';
          resetPage();
        }}
      >
        Singles
      </button>
      <button
        type="button"
        aria-pressed={discipline === 'doubles'}
        class={{ active: discipline === 'doubles' }}
        onclick={() => {
          discipline = 'doubles';
          resetPage();
        }}
      >
        Doubles
      </button>
    </div>
  </div>
</div>

{#if showGuide}
  <div class="card guide-box">
    <div class="guide-grid">
      <div>
        <div class="guide-heading">Higher is stronger ↑</div>
        <p class="guide-text">
          Just like Elo or UTR, a higher rating means a stronger player (the opposite of USTA WTN,
          where lower numbers are stronger).
        </p>
      </div>
      <div>
        <div class="guide-heading">Rating (Conservative Score)</div>
        <p class="guide-text">
          New players start at <strong>1500</strong>. Across USAB juniors today, most players range
          from <strong>~800 to ~3200</strong>.
        </p>
      </div>
      <div>
        <div class="guide-heading">Skill (μ ± σ)</div>
        <p class="guide-text">
          <strong>μ</strong> is estimated skill and <strong>± σ</strong> is uncertainty. Uncertainty
          shrinks as you play more matches, so early ratings move faster.
        </p>
      </div>
      <div>
        <div class="guide-heading">Provisional (Prov)</div>
        <p class="guide-text">
          Fewer than {provMin} rated matches in this ladder. Ratings settle as more results are recorded.
          <a href="/about" onclick={(e) => handleLinkClick(e, '/about')}>
            Why ShuttleSkill &amp; methodology →
          </a>
        </p>
      </div>
    </div>
  </div>
{/if}

<div class="card">
  <div class="controls-row">
    <input
      class="input search-input"
      type="search"
      placeholder="Search player name or USAB ID..."
      aria-label="Search player name or USAB ID"
      bind:value={searchText}
    />

    <select class="select" aria-label="Gender" bind:value={gender} onchange={resetPage}>
      <option value="all">All Genders</option>
      <option value="M">Male (M)</option>
      <option value="F">Female (F)</option>
    </select>

    <select class="select" aria-label="Age group" bind:value={ageGroup} onchange={resetPage}>
      <option value="all">All Ages</option>
      {#if ageGroup !== 'all' && !(meta?.facets.age_groups ?? ['U11', 'U13', 'U15', 'U17', 'U19', 'open']).includes(ageGroup)}
        <option value={ageGroup}>{ageGroup}</option>
      {/if}
      {#each meta?.facets.age_groups ?? ['U11', 'U13', 'U15', 'U17', 'U19', 'open'] as ag}
        <option value={ag}>{ag === 'open' ? 'Open / Adult' : ag}</option>
      {/each}
    </select>

    <select class="select" aria-label="Club" bind:value={club} onchange={resetPage}>
      <option value="all">All Clubs</option>
      {#if club !== 'all' && !(meta?.facets.clubs ?? []).includes(club)}
        <option value={club}>{club}</option>
      {/if}
      {#each meta?.facets.clubs ?? [] as c}
        <option value={c}>{c}</option>
      {/each}
    </select>

    <select class="select" aria-label="State" bind:value={stateFilter} onchange={resetPage}>
      <option value="all">All States</option>
      {#if stateFilter !== 'all' && !(meta?.facets.states ?? []).includes(stateFilter)}
        <option value={stateFilter}>{stateFilter}</option>
      {/if}
      {#each meta?.facets.states ?? [] as st}
        <option value={st}>{st}</option>
      {/each}
    </select>
  </div>

  <div class="controls-row secondary-controls">
    <label class="checkbox-label">
      <input type="checkbox" bind:checked={includeProvisional} onchange={resetPage} />
      Include Provisional (&lt;{provMin} matches)
    </label>
    <label class="checkbox-label">
      <input type="checkbox" bind:checked={includeInternational} onchange={resetPage} />
      Include International (PanAm)
    </label>
    {#if hasActiveFilters}
      <button type="button" class="reset-link" onclick={resetFilters}>Reset filters</button>
    {/if}
    <span class="result-count" aria-live="polite">
      {#if loading && data}
        Updating…
      {:else if data}
        Showing <strong>{data.items.length}</strong> of <strong>{data.total.toLocaleString()}</strong> rated players
      {:else if loading}
        Loading ratings...
      {/if}
    </span>
  </div>

  {#if error}
    <div class="alert-error error-row">
      <span>{error}</span>
      <button type="button" class="btn" onclick={() => (reloadNonce += 1)}>Retry</button>
    </div>
  {/if}

  <div class={['table-wrap', { refreshing: loading && !!data }]}>
    <table>
      <thead>
        <tr>
          <th scope="col" style="width: 64px;">Rank</th>
          <th scope="col">Player</th>
          <th scope="col">Club / State</th>
          <th scope="col" class="text-right">
            Rating ↑<InfoTip
              align="right"
              label="About Rating"
              text="Conservative skill rating (OpenSkill Ordinal). Higher is stronger — unlike USTA WTN. New players start at 1500; typical range is ~800–3200."
            />
          </th>
          <th scope="col" class="text-right">
            Skill (μ ± σ)<InfoTip
              align="right"
              label="About Skill and Uncertainty"
              text="Estimated true skill (μ) and uncertainty (± σ). Uncertainty shrinks as a player logs more matches. Rating = 1500 + 20 × (μ − 3σ)."
            />
          </th>
          <th scope="col" class="text-right">W–L</th>
          <th scope="col" class="text-right">
            Last Δ<InfoTip
              align="right"
              label="About Last Change"
              text="Rating change from the player's most recent rated match in this ladder. Positive (+) means rating went up."
            />
          </th>
        </tr>
      </thead>
      <tbody>
        {#if !data || data.items.length === 0}
          <tr>
            <td colspan="7" class="empty-cell">
              {#if loading}
                Loading leaderboard...
              {:else}
                No players match the selected filters.
                {#if hasActiveFilters}
                  <button type="button" class="reset-link" style="margin-left: 8px;" onclick={resetFilters}>
                    Reset filters
                  </button>
                {/if}
              {/if}
            </td>
          </tr>
        {:else}
          {#each data.items as row (row.player_id)}
            <tr>
              <td class="num rank-cell">
                #{row.filtered_rank}
                {#if row.filtered_rank !== row.rank_overall}
                  <span class="overall-sub" title="Overall ladder rank">(#{row.rank_overall})</span>
                {/if}
              </td>
              <td>
                <div class="player-cell">
                  <a
                    href="{row.player_url}?ladder={ratingSet}_{discipline}"
                    class="player-name"
                    onclick={(e) => handleLinkClick(e, `${row.player_url}?ladder=${ratingSet}_${discipline}`)}
                  >
                    {row.name}
                  </a>
                  {#if row.feathers_url}
                    <a
                      href={row.feathers_url}
                      target="_blank"
                      rel="noopener noreferrer"
                      class="ext-pill"
                      title="View full USAB profile on 16feathers.org"
                    >
                      16feathers ↗
                    </a>
                  {/if}
                  {#if row.is_provisional}
                    <span
                      class="badge badge-prov"
                      title="Provisional: fewer than {provMin} rated matches in this ladder; rating is still settling"
                    >
                      Prov
                    </span>
                  {/if}
                  {#if row.is_international}
                    <span class="badge badge-intl">{row.country ?? 'INTL'}</span>
                  {/if}
                </div>
                <div class="player-meta">
                  {#if row.gender}<span>{row.gender}</span> · {/if}
                  <span>{row.age_group === 'open' ? 'Open' : row.age_group}</span>
                  {#if row.usab_id} · <span class="mono">USAB {row.usab_id}</span>{/if}
                </div>
              </td>
              <td class="club-cell">
                <div>{row.clubs.slice(0, 2).join(', ') || '—'}</div>
                {#if row.states.length > 0}
                  <div class="player-meta">{row.states.join(', ')}</div>
                {/if}
              </td>
              <td class="text-right num ordinal-cell">{fmtOrdinal(row.ordinal)}</td>
              <td class="text-right num muted-num">
                {row.mu.toFixed(2)} ± {row.sigma.toFixed(2)}
              </td>
              <td class="text-right num">
                {row.wins}–{row.losses}
              </td>
              <td class="text-right num">
                <span class={deltaClass(row.last_delta_ordinal)}>
                  {fmtDelta(row.last_delta_ordinal)}
                </span>
              </td>
            </tr>
          {/each}
        {/if}
      </tbody>
    </table>
  </div>

  {#if data && totalPages > 1}
    <div class="pagination">
      <button type="button" class="btn" disabled={page <= 1} onclick={() => (page -= 1)}>← Previous</button>
      <span class="mono">Page {page} of {totalPages}</span>
      <button type="button" class="btn" disabled={page >= totalPages} onclick={() => (page += 1)}>Next →</button>
    </div>
  {/if}
</div>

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
  .guide-toggle {
    background: none;
    border: none;
    padding: 0;
    margin-left: 6px;
    font: inherit;
    font-weight: 600;
    color: var(--accent);
    cursor: pointer;
  }
  .guide-toggle:hover {
    text-decoration: underline;
  }
  .guide-box {
    margin-bottom: 16px;
    padding: 16px 20px;
    background: #f8fafc;
  }
  .guide-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(220px, 1fr));
    gap: 14px 20px;
  }
  .guide-heading {
    font-size: 0.85rem;
    font-weight: 700;
    color: var(--text);
    margin-bottom: 4px;
  }
  .guide-text {
    margin: 0;
    font-size: 0.84rem;
    color: var(--text-muted);
    line-height: 1.45;
  }
  .search-input {
    flex: 1 1 240px;
    min-width: 200px;
  }
  .secondary-controls {
    justify-content: space-between;
    padding-bottom: 12px;
    border-bottom: 1px solid var(--border);
  }
  .reset-link {
    background: none;
    border: none;
    padding: 0;
    font: inherit;
    font-size: 0.85rem;
    font-weight: 600;
    color: var(--accent);
    cursor: pointer;
  }
  .reset-link:hover {
    text-decoration: underline;
  }
  .error-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }
  .refreshing {
    opacity: 0.6;
    transition: opacity 0.12s;
  }
  .result-count {
    font-size: 0.86rem;
    color: var(--text-subtle);
    margin-left: auto;
  }
  .rank-cell {
    font-weight: 700;
    color: var(--text-muted);
    white-space: nowrap;
  }
  .overall-sub {
    font-size: 0.75rem;
    font-weight: 400;
    color: var(--text-subtle);
    margin-left: 2px;
  }
  .player-cell {
    display: flex;
    align-items: center;
    gap: 7px;
    flex-wrap: wrap;
  }
  .player-name {
    font-weight: 600;
    color: var(--text);
  }
  .player-name:hover {
    color: var(--accent);
  }
  .ext-pill {
    font-size: 0.74rem;
    padding: 1px 6px;
    border-radius: 5px;
    background: var(--surface-muted);
    color: var(--text-muted);
    border: 1px solid var(--border);
  }
  .ext-pill:hover {
    background: var(--accent-soft);
    color: var(--accent-soft-text);
    text-decoration: none;
  }
  .player-meta {
    font-size: 0.78rem;
    color: var(--text-subtle);
    margin-top: 2px;
  }
  .club-cell {
    max-width: 220px;
    font-size: 0.86rem;
  }
  .ordinal-cell {
    font-weight: 700;
    font-size: 1rem;
    color: var(--text);
  }
  .muted-num {
    color: var(--text-muted);
    font-size: 0.86rem;
  }
  .empty-cell {
    text-align: center;
    padding: 36px 12px;
    color: var(--text-subtle);
  }
  .pagination {
    display: flex;
    justify-content: space-between;
    align-items: center;
    margin-top: 16px;
  }
</style>
