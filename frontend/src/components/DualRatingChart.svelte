<script lang="ts">
  import type { HistoryPoint } from '../lib/api';
  import { fmtDelta, fmtOrdinal } from '../lib/api';
  import {
    driftPoint,
    driftStart,
    parseDateMs,
    pointsInTimeframe,
    type DriftPoint,
    type DriftStart,
    type LiveRating,
  } from '../lib/drift';

  export interface H2hChartMarker {
    date: string;
    winner: 'A' | 'B';
    score: string | null;
    event: string;
  }

  interface Props {
    nameA: string;
    nameB: string;
    pointsA: HistoryPoint[];
    pointsB: HistoryPoint[];
    liveA?: LiveRating | null;
    liveB?: LiveRating | null;
    h2hMarkers: H2hChartMarker[];
    label: string;
  }

  /** A plotted rating: after a match day, or the live rating when `drift` is set. */
  interface Coord {
    x: number;
    y: number;
    ms: number;
    ordinal: number;
    drift: DriftPoint | null;
    /** Left edge of a dashed segment whose last match is before the timeframe; not a match. */
    clipped?: boolean;
  }

  let {
    nameA,
    nameB,
    pointsA,
    pointsB,
    liveA = null,
    liveB = null,
    h2hMarkers,
    label,
  }: Props = $props();

  type Timeframe = 'all' | '2y' | '1y' | '6m';
  let timeframe = $state<Timeframe>('all');
  let hoverDateMs = $state<number | null>(null);

  $effect(() => {
    void timeframe;
    void pointsA;
    void pointsB;
    hoverDateMs = null;
  });

  const width = 760;
  const height = 270;
  const pad = { top: 28, right: 24, bottom: 36, left: 56 };
  const innerW = width - pad.left - pad.right;
  const innerH = height - pad.top - pad.bottom;

  function formatShortDate(ms: number, includeDay = false): string {
    const d = new Date(ms);
    const months = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
    if (includeDay) {
      return `${months[d.getUTCMonth()]} ${d.getUTCDate()}`;
    }
    return `${months[d.getUTCMonth()]} '${String(d.getUTCFullYear()).slice(2)}`;
  }

  function formatIsoDate(ms: number): string {
    return new Date(ms).toISOString().slice(0, 10);
  }

  let driftA = $derived(driftPoint(pointsA, liveA));
  let driftB = $derived(driftPoint(pointsB, liveB));

  let latestDateMs = $derived.by(() => {
    let maxMs = Math.max(driftA?.ms ?? 0, driftB?.ms ?? 0);
    for (const p of pointsA) maxMs = Math.max(maxMs, parseDateMs(p.played_date));
    for (const p of pointsB) maxMs = Math.max(maxMs, parseDateMs(p.played_date));
    return maxMs || Date.now();
  });

  let cutoffMs = $derived.by(() => {
    if (timeframe === 'all') return 0;
    const d = new Date(latestDateMs);
    if (timeframe === '2y') d.setUTCFullYear(d.getUTCFullYear() - 2);
    else if (timeframe === '1y') d.setUTCFullYear(d.getUTCFullYear() - 1);
    else if (timeframe === '6m') d.setUTCMonth(d.getUTCMonth() - 6);
    return d.getTime();
  });

  let visA = $derived(pointsInTimeframe(pointsA, cutoffMs));
  let visB = $derived(pointsInTimeframe(pointsB, cutoffMs));
  let tailStartA = $derived(driftStart(pointsA, cutoffMs, driftA));
  let tailStartB = $derived(driftStart(pointsB, cutoffMs, driftB));

  function collapseByDay(pts: HistoryPoint[]): { ms: number; pt: HistoryPoint }[] {
    const out: { ms: number; pt: HistoryPoint }[] = [];
    for (const pt of pts) {
      const ms = parseDateMs(pt.played_date);
      if (out.length > 0 && out[out.length - 1].ms === ms) {
        out[out.length - 1] = { ms, pt };
      } else {
        out.push({ ms, pt });
      }
    }
    return out;
  }

  let dailyA = $derived(collapseByDay(visA));
  let dailyB = $derived(collapseByDay(visB));

  let chart = $derived.by(() => {
    const allPts = [...dailyA, ...dailyB];
    if (allPts.length === 0 && !tailStartA && !tailStartB) {
      return {
        minMs: 0,
        maxMs: 1,
        minY: 1400,
        maxY: 1600,
        coordsA: [] as Coord[],
        coordsB: [] as Coord[],
        markers: [] as { x: number; y: number; ms: number; marker: H2hChartMarker }[],
        xTicks: [] as { x: number; label: string }[],
        yTicks: [] as { y: number; val: number }[],
      };
    }

    let minMs = Infinity;
    let maxMs = -Infinity;
    let minV = Infinity;
    let maxV = -Infinity;
    for (const item of allPts) {
      minMs = Math.min(minMs, item.ms);
      maxMs = Math.max(maxMs, item.ms);
      minV = Math.min(minV, item.pt.ordinal_after);
      maxV = Math.max(maxV, item.pt.ordinal_after);
    }
    for (const [drift, start] of [
      [driftA, tailStartA],
      [driftB, tailStartB],
    ] as const) {
      if (!drift || !start) continue;
      minMs = Math.min(minMs, start.ms);
      minV = Math.min(minV, start.ordinal);
      maxV = Math.max(maxV, start.ordinal);
      maxMs = Math.max(maxMs, drift.ms);
      minV = Math.min(minV, drift.ordinal);
      maxV = Math.max(maxV, drift.ordinal);
    }

    if (minMs === maxMs) {
      minMs -= 86400000 * 15;
      maxMs += 86400000 * 15;
    }

    const spanV = Math.max(maxV - minV, 50);
    const minY = Math.floor((minV - spanV * 0.14) / 10) * 10;
    const maxY = Math.ceil((maxV + spanV * 0.14) / 10) * 10;

    const toX = (ms: number) => pad.left + ((ms - minMs) / (maxMs - minMs)) * innerW;
    const toY = (val: number) => pad.top + innerH - ((val - minY) / (maxY - minY)) * innerH;

    const toCoord = (ms: number, ordinal: number, drift: DriftPoint | null): Coord => ({
      x: toX(ms),
      y: toY(ordinal),
      ms,
      ordinal,
      drift,
    });
    const toCoords = (
      daily: typeof dailyA,
      drift: DriftPoint | null,
      start: DriftStart | null
    ): Coord[] => {
      const coords = daily.map((d) => toCoord(d.ms, d.pt.ordinal_after, null));
      if (start?.clipped) coords.push({ ...toCoord(start.ms, start.ordinal, null), clipped: true });
      if (drift) coords.push(toCoord(drift.ms, drift.ordinal, drift));
      return coords;
    };
    const coordsA = toCoords(dailyA, driftA, tailStartA);
    const coordsB = toCoords(dailyB, driftB, tailStartB);

    // Stagger same-day H2H marker dots slightly vertically so multiple meetings on one day stay distinct
    const sameDayCount = new Map<string, number>();
    const markers = h2hMarkers
      .map((marker) => ({ ms: parseDateMs(marker.date), marker }))
      .filter((m) => m.ms >= minMs && m.ms <= maxMs)
      .map((m) => {
        const idx = sameDayCount.get(m.marker.date) ?? 0;
        sameDayCount.set(m.marker.date, idx + 1);
        return { x: toX(m.ms), y: pad.top - 8 - Math.min(idx, 2) * 7, ms: m.ms, marker: m.marker };
      });

    const xTickCount = 5;
    const includeDay = maxMs - minMs < 120 * 86400000;
    const xTicks = Array.from({ length: xTickCount }, (_, i) => {
      const ms = minMs + ((maxMs - minMs) * i) / (xTickCount - 1);
      return { x: toX(ms), label: formatShortDate(ms, includeDay) };
    });

    const yTickCount = 5;
    const yTicks = Array.from({ length: yTickCount }, (_, i) => {
      const val = minY + ((maxY - minY) * i) / (yTickCount - 1);
      return { y: toY(val), val };
    });

    return { minMs, maxMs, minY, maxY, coordsA, coordsB, markers, xTicks, yTicks };
  });

  let series = $derived(
    [
      { coords: chart.coordsA, color: '#0f766e', name: nameA },
      { coords: chart.coordsB, color: '#1d4ed8', name: nameB },
    ].map((s) => {
      const matches = s.coords.filter((c) => !c.drift && !c.clipped);
      return {
        ...s,
        matches,
        tailFrom: s.coords.filter((c) => !c.drift).at(-1) ?? null,
        end: s.coords.find((c) => c.drift) ?? null,
        poly: matches.map((c) => `${c.x.toFixed(1)},${c.y.toFixed(1)}`).join(' '),
      };
    })
  );

  /** Returns the latest point at or before targetMs, or null if targetMs precedes the player's first match. */
  function latestAtOrBefore(coords: Coord[], targetMs: number | null): Coord | null {
    if (coords.length === 0) return null;
    if (targetMs === null) return coords[coords.length - 1];
    let best: Coord | null = null;
    for (const c of coords) {
      if (c.ms <= targetMs) best = c;
      else break;
    }
    return best;
  }

  let activeA = $derived(latestAtOrBefore(chart.coordsA, hoverDateMs));
  let activeB = $derived(latestAtOrBefore(chart.coordsB, hoverDateMs));

  let hoverX = $derived.by(() => {
    if (hoverDateMs === null || chart.maxMs <= chart.minMs) return null;
    const clamped = Math.max(chart.minMs, Math.min(chart.maxMs, hoverDateMs));
    return pad.left + ((clamped - chart.minMs) / (chart.maxMs - chart.minMs)) * innerW;
  });

  function updateHoverFromClientX(svg: SVGSVGElement, clientX: number) {
    const rect = svg.getBoundingClientRect();
    if (rect.width <= 0) return;
    const svgX = ((clientX - rect.left) / rect.width) * width;
    const frac = Math.max(0, Math.min(1, (svgX - pad.left) / innerW));
    const ms = chart.minMs + frac * (chart.maxMs - chart.minMs);
    // The "As of" marker sits on the right edge, so give it a few pixels of reach.
    const endMs = driftA?.ms ?? driftB?.ms;
    const reachMs = ((chart.maxMs - chart.minMs) * 8) / innerW;
    hoverDateMs = endMs !== undefined && endMs - ms <= reachMs ? endMs : ms;
  }

  function onSvgPointer(e: PointerEvent) {
    updateHoverFromClientX(e.currentTarget as SVGSVGElement, e.clientX);
  }

  let allVisibleDates = $derived.by(() => {
    const set = new Set<number>();
    for (const c of chart.coordsA) set.add(c.ms);
    for (const c of chart.coordsB) set.add(c.ms);
    return Array.from(set).sort((a, b) => a - b);
  });

  function onSvgKeydown(e: KeyboardEvent) {
    const dates = allVisibleDates;
    if (dates.length === 0) return;
    if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') {
      e.preventDefault();
      if (hoverDateMs === null) {
        hoverDateMs = e.key === 'ArrowLeft' ? dates[Math.max(0, dates.length - 2)] : dates[dates.length - 1];
        return;
      }
      let idx = dates.findIndex((d) => d >= hoverDateMs!);
      if (idx === -1) idx = dates.length - 1;
      const next = e.key === 'ArrowLeft' ? Math.max(0, idx - 1) : Math.min(dates.length - 1, idx + 1);
      hoverDateMs = dates[next];
    } else if (e.key === 'Escape') {
      hoverDateMs = null;
    }
  }
</script>

{#snippet driftNote(drift: DriftPoint)}
  <span class="drift-note">
    ({fmtDelta(drift.change)} from inactivity since {drift.lastMatchDate})
  </span>
{/snippet}

<div class="dual-chart">
  <div class="chart-top">
    <div class="chart-title-wrap">
      <strong>{label} Rating History Comparison</strong>
      <span class="chart-dir-cue">Higher = stronger ↑</span>
    </div>
    <div class="segmented" role="group" aria-label="Chart timeframe">
      <button type="button" aria-pressed={timeframe === 'all'} class={{ active: timeframe === 'all' }} onclick={() => (timeframe = 'all')}>All time</button>
      <button type="button" aria-pressed={timeframe === '2y'} class={{ active: timeframe === '2y' }} onclick={() => (timeframe = '2y')}>2 yrs</button>
      <button type="button" aria-pressed={timeframe === '1y'} class={{ active: timeframe === '1y' }} onclick={() => (timeframe = '1y')}>1 yr</button>
      <button type="button" aria-pressed={timeframe === '6m'} class={{ active: timeframe === '6m' }} onclick={() => (timeframe = '6m')}>6 mos</button>
    </div>
  </div>

  <div class="legend-bar" aria-live="polite">
    <span class="legend-item">
      <span class="swatch swatch-a"></span>
      <span>{nameA}</span>
      <strong class="mono">{activeA ? fmtOrdinal(activeA.ordinal) : '—'}</strong>
      {#if activeA?.drift}{@render driftNote(activeA.drift)}{/if}
    </span>
    <span class="legend-item">
      <span class="swatch swatch-b"></span>
      <span>{nameB}</span>
      <strong class="mono">{activeB ? fmtOrdinal(activeB.ordinal) : '—'}</strong>
      {#if activeB?.drift}{@render driftNote(activeB.drift)}{/if}
    </span>
    {#if chart.markers.length > 0}
      <span class="legend-item muted">
        <span class="swatch-h2h"></span>
        <span>H2H ({chart.markers.length})</span>
      </span>
    {/if}
    <span class="legend-date mono">
      {#if hoverDateMs !== null}
        as of {formatIsoDate(hoverDateMs)}
      {:else if driftA || driftB}
        As of {(driftA ?? driftB)?.asOfDate}
      {:else}
        Latest
      {/if}
    </span>
  </div>

  {#if chart.coordsA.length === 0 && chart.coordsB.length === 0}
    <p class="empty-chart">No rated match history in this timeframe.</p>
  {:else}
    <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
    <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
    <svg
      viewBox="0 0 {width} {height}"
      class="chart-svg"
      role="img"
      tabindex="0"
      aria-label="{nameA} vs {nameB} rating history comparison chart. Use left and right arrow keys to inspect dates."
      onpointermove={onSvgPointer}
      onpointerdown={onSvgPointer}
      onpointerleave={() => (hoverDateMs = null)}
      onkeydown={onSvgKeydown}
      onblur={() => (hoverDateMs = null)}
    >
      {#each chart.yTicks as tick}
        <line
          x1={pad.left}
          x2={width - pad.right}
          y1={tick.y}
          y2={tick.y}
          stroke="#e2e8f0"
          stroke-dasharray="3 3"
        />
        <text x={pad.left - 8} y={tick.y + 4} text-anchor="end" class="axis-label">
          {Math.round(tick.val)}
        </text>
      {/each}

      {#each chart.markers as m}
        <line
          x1={m.x}
          x2={m.x}
          y1={pad.top}
          y2={pad.top + innerH}
          stroke={m.marker.winner === 'A' ? '#0f766e' : '#1d4ed8'}
          stroke-opacity="0.35"
          stroke-dasharray="4 3"
          stroke-width="1.5"
        />
        <circle
          cx={m.x}
          cy={m.y}
          r="4"
          fill={m.marker.winner === 'A' ? '#0f766e' : '#1d4ed8'}
        >
          <title>
            H2H on {m.marker.date}: {m.marker.winner === 'A' ? nameA : nameB} won{m.marker.score
              ? ` (${m.marker.score})`
              : ''} — {m.marker.event}
          </title>
        </circle>
      {/each}

      {#if hoverX !== null}
        <line
          x1={hoverX}
          x2={hoverX}
          y1={pad.top}
          y2={pad.top + innerH}
          stroke="#94a3b8"
          stroke-width="1"
        />
      {/if}

      {#each series as s}
        {#if s.matches.length >= 2}
          <polyline fill="none" stroke={s.color} stroke-width="2.5" stroke-linejoin="round" points={s.poly} />
        {/if}
        {#if s.end && s.tailFrom}
          <line
            x1={s.tailFrom.x}
            y1={s.tailFrom.y}
            x2={s.end.x}
            y2={s.end.y}
            stroke={s.color}
            stroke-opacity="0.65"
            stroke-width="2"
            stroke-dasharray="6 5"
            class="drift-line"
          />
        {/if}
        {#each s.matches as c}
          <circle
            cx={c.x}
            cy={c.y}
            r={(activeA === c || activeB === c) && hoverDateMs !== null ? 5 : 2.8}
            fill={s.color}
            stroke="#ffffff"
            stroke-width="1.2"
            class="match-dot"
          />
        {/each}
        {#if s.end?.drift}
          <circle
            cx={s.end.x}
            cy={s.end.y}
            r={(activeA === s.end || activeB === s.end) && hoverDateMs !== null ? 6 : 4.5}
            fill="#ffffff"
            stroke={s.color}
            stroke-width="2"
            class="drift-end"
          >
            <title>
              {s.name} as of {s.end.drift.asOfDate}: rating {fmtOrdinal(
                s.end.ordinal
              )}, {fmtDelta(s.end.drift.change)} from inactivity since {s.end.drift
                .lastMatchDate}
            </title>
          </circle>
        {/if}
      {/each}

      {#each chart.xTicks as xt, idx}
        <text
          x={xt.x}
          y={height - 10}
          text-anchor={idx === 0 ? 'start' : idx === chart.xTicks.length - 1 ? 'end' : 'middle'}
          class="axis-label"
        >
          {xt.label}
        </text>
      {/each}
    </svg>
  {/if}
</div>

<style>
  .dual-chart {
    width: 100%;
  }
  .chart-top {
    display: flex;
    justify-content: space-between;
    align-items: center;
    flex-wrap: wrap;
    gap: 10px;
    margin-bottom: 10px;
  }
  .chart-title-wrap {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    font-size: 0.98rem;
  }
  .chart-dir-cue {
    font-size: 0.74rem;
    font-weight: 600;
    color: var(--text-subtle);
    background: var(--surface-muted);
    border: 1px solid var(--border);
    border-radius: 999px;
    padding: 1px 8px;
  }
  .legend-bar {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 14px;
    margin-bottom: 8px;
    font-size: 0.85rem;
    color: var(--text-muted);
  }
  .legend-item {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }
  .legend-item.muted {
    color: var(--text-subtle);
    font-size: 0.8rem;
  }
  .drift-note {
    color: var(--text-subtle);
    font-size: 0.78rem;
  }
  .legend-date {
    margin-left: auto;
    font-size: 0.8rem;
    color: var(--text-subtle);
  }
  .swatch {
    width: 12px;
    height: 3px;
    border-radius: 2px;
    display: inline-block;
  }
  .swatch-a {
    background: #0f766e;
  }
  .swatch-b {
    background: #1d4ed8;
  }
  .swatch-h2h {
    width: 8px;
    height: 8px;
    border-radius: 999px;
    border: 1.5px dashed #475569;
    display: inline-block;
  }
  .chart-svg {
    width: 100%;
    height: auto;
    display: block;
    cursor: crosshair;
    touch-action: pan-y;
  }
  .axis-label {
    fill: #475569;
    font-size: 11px;
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  }
  .empty-chart {
    color: var(--text-subtle);
    text-align: center;
    padding: 28px 0;
    margin: 0;
  }
</style>
