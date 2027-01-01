<script module lang="ts">
  let chartSeq = 0;
</script>

<script lang="ts">
  import type { HistoryPoint } from '../lib/api';
  import { deltaClass, fmtDelta, fmtOrdinal } from '../lib/api';
  import {
    driftPoint,
    driftStart,
    parseDateMs,
    pointsInTimeframe,
    type DriftPoint,
    type LiveRating,
  } from '../lib/drift';

  interface Props {
    points: HistoryPoint[];
    label: string;
    live?: LiveRating | null;
  }

  interface DailyPoint {
    ms: number;
    pt: HistoryPoint;
    matchCount: number;
    dayDelta: number;
  }

  interface ChartCoord {
    x: number;
    y: number;
    day: DailyPoint;
  }

  interface DriftCoord {
    x: number;
    y: number;
    drift: DriftPoint;
  }

  let { points, label, live = null }: Props = $props();
  const gradId = `areaGrad-${++chartSeq}`;

  type Timeframe = 'all' | '2y' | '1y' | '6m';
  let timeframe = $state<Timeframe>('all');
  let hoveredIdx = $state<number | null>(null);

  $effect(() => {
    void points;
    void timeframe;
    hoveredIdx = null;
  });

  const width = 760;
  const height = 260;
  const pad = { top: 20, right: 24, bottom: 36, left: 56 };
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

  let drift = $derived(driftPoint(points, live));

  let latestDateMs = $derived.by(() => {
    let maxMs = drift?.ms ?? 0;
    for (const p of points) maxMs = Math.max(maxMs, parseDateMs(p.played_date));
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

  let visiblePoints = $derived(pointsInTimeframe(points, cutoffMs));
  let tailStart = $derived(driftStart(points, cutoffMs, drift));

  /** Collapse multiple matches played on the same date into end-of-day state + net day delta. */
  let dailyPoints = $derived.by(() => {
    const out: DailyPoint[] = [];
    for (const pt of visiblePoints) {
      const ms = parseDateMs(pt.played_date);
      const prev = out.length > 0 ? out[out.length - 1] : null;
      if (prev && prev.ms === ms) {
        prev.pt = pt;
        prev.matchCount += 1;
        prev.dayDelta += pt.delta_ordinal;
      } else {
        out.push({ ms, pt, matchCount: 1, dayDelta: pt.delta_ordinal });
      }
    }
    return out;
  });

  let stats = $derived.by(() => {
    if (dailyPoints.length === 0 && !tailStart) {
      return {
        minY: 1400,
        maxY: 1600,
        coords: [] as ChartCoord[],
        driftCoord: null as DriftCoord | null,
        tailFrom: null as { x: number; y: number } | null,
        xTicks: [] as { x: number; label: string; anchor: 'start' | 'middle' | 'end' }[],
        yTicks: [] as { val: number; y: number }[],
      };
    }

    let minMs = Infinity;
    let maxMs = -Infinity;
    let minV = Infinity;
    let maxV = -Infinity;
    for (const d of dailyPoints) {
      minMs = Math.min(minMs, d.ms);
      maxMs = Math.max(maxMs, d.ms);
      minV = Math.min(minV, d.pt.ordinal_after);
      maxV = Math.max(maxV, d.pt.ordinal_after);
    }
    if (drift && tailStart) {
      minMs = Math.min(minMs, tailStart.ms);
      minV = Math.min(minV, tailStart.ordinal);
      maxV = Math.max(maxV, tailStart.ordinal);
      maxMs = Math.max(maxMs, drift.ms);
      minV = Math.min(minV, drift.ordinal);
      maxV = Math.max(maxV, drift.ordinal);
    }

    const singleDate = minMs === maxMs;
    const axisMinMs = singleDate ? minMs - 86400000 * 15 : minMs;
    const axisMaxMs = singleDate ? maxMs + 86400000 * 15 : maxMs;

    const spanV = Math.max(maxV - minV, 40);
    const minY = Math.floor((minV - spanV * 0.15) / 10) * 10;
    const maxY = Math.ceil((maxV + spanV * 0.15) / 10) * 10;

    const toX = (ms: number) =>
      singleDate
        ? pad.left + innerW / 2
        : pad.left + ((ms - axisMinMs) / (axisMaxMs - axisMinMs)) * innerW;
    const toY = (val: number) => pad.top + innerH - ((val - minY) / (maxY - minY)) * innerH;

    const coords: ChartCoord[] = dailyPoints.map((day) => ({
      x: toX(day.ms),
      y: toY(day.pt.ordinal_after),
      day,
    }));
    const driftCoord: DriftCoord | null = drift
      ? { x: toX(drift.ms), y: toY(drift.ordinal), drift }
      : null;
    const tailFrom = tailStart ? { x: toX(tailStart.ms), y: toY(tailStart.ordinal) } : null;

    const spanMs = axisMaxMs - axisMinMs;
    const includeDay = spanMs < 120 * 86400000;
    let xTicks: { x: number; label: string; anchor: 'start' | 'middle' | 'end' }[];
    if (singleDate) {
      xTicks = [{ x: pad.left + innerW / 2, label: dailyPoints[0].pt.played_date, anchor: 'middle' }];
    } else if (spanMs < 4 * 86400000) {
      xTicks = [
        { x: toX(axisMinMs), label: formatShortDate(axisMinMs, true), anchor: 'start' },
        { x: toX(axisMaxMs), label: formatShortDate(axisMaxMs, true), anchor: 'end' },
      ];
    } else {
      const xTickCount = 5;
      const rawTicks = Array.from({ length: xTickCount }, (_, i) => {
        const ms = axisMinMs + (spanMs * i) / (xTickCount - 1);
        const anchor: 'start' | 'middle' | 'end' =
          i === 0 ? 'start' : i === xTickCount - 1 ? 'end' : 'middle';
        return { x: toX(ms), label: formatShortDate(ms, includeDay), anchor };
      });
      // Drop duplicate middle labels if very short multi-week range rounds two ticks to the same label
      xTicks = rawTicks.filter(
        (t, i, arr) => i === 0 || i === arr.length - 1 || t.label !== arr[i - 1].label
      );
    }

    const yTickCount = 5;
    const yTicks = Array.from({ length: yTickCount }, (_, i) => {
      const val = minY + ((maxY - minY) * i) / (yTickCount - 1);
      return { val, y: toY(val) };
    });

    return { minY, maxY, coords, driftCoord, tailFrom, xTicks, yTicks };
  });

  let polyline = $derived(stats.coords.map((c) => `${c.x.toFixed(1)},${c.y.toFixed(1)}`).join(' '));

  let areaPath = $derived.by(() => {
    if (stats.coords.length < 2) return '';
    const first = stats.coords[0];
    const last = stats.coords[stats.coords.length - 1];
    const base = pad.top + innerH;
    const segs = stats.coords.map((c) => `L ${c.x.toFixed(1)} ${c.y.toFixed(1)}`).join(' ');
    return `M ${first.x.toFixed(1)} ${base} ${segs} L ${last.x.toFixed(1)} ${base} Z`;
  });

  let driftCoord = $derived(stats.driftCoord);

  /** Everything the pointer and arrow keys can land on: match days, then the "As of" marker. */
  let targets = $derived<(ChartCoord | DriftCoord)[]>(
    driftCoord ? [...stats.coords, driftCoord] : stats.coords
  );
  let hovered = $derived(hoveredIdx === null ? null : (targets[hoveredIdx] ?? null));
  let active = $derived(hovered ?? targets.at(-1) ?? null);
  let driftActive = $derived(hovered !== null && hovered === driftCoord);

  function scrubPointer(e: PointerEvent) {
    const coords = targets;
    if (coords.length === 0) return;
    const svg = e.currentTarget as SVGSVGElement;
    const rect = svg.getBoundingClientRect();
    if (rect.width <= 0) return;
    const svgX = ((e.clientX - rect.left) / rect.width) * width;
    if (coords.length === 1) {
      hoveredIdx = 0;
      return;
    }
    // Snap to the nearest plotted date on the time-scaled X axis
    let bestIdx = 0;
    let bestDist = Math.abs(coords[0].x - svgX);
    for (let i = 1; i < coords.length; i++) {
      const d = Math.abs(coords[i].x - svgX);
      if (d < bestDist) {
        bestDist = d;
        bestIdx = i;
      }
    }
    hoveredIdx = bestIdx;
  }

  function onKeyScrub(e: KeyboardEvent) {
    const len = targets.length;
    if (len === 0) return;
    if (e.key === 'ArrowLeft') {
      e.preventDefault();
      hoveredIdx = hoveredIdx === null ? Math.max(0, len - 2) : Math.max(0, hoveredIdx - 1);
    } else if (e.key === 'ArrowRight') {
      e.preventDefault();
      hoveredIdx = hoveredIdx === null ? len - 1 : Math.min(len - 1, hoveredIdx + 1);
    } else if (e.key === 'Escape') {
      hoveredIdx = null;
    }
  }
</script>

<div class="chart-box">
  <div class="chart-top">
    <div class="chart-title-wrap">
      <strong>{label} Rating History</strong>
      <span class="chart-dir-cue">Higher = stronger ↑</span>
    </div>
    {#if points.length > 0}
      <div class="segmented" role="group" aria-label="Chart timeframe">
        <button type="button" aria-pressed={timeframe === 'all'} class={{ active: timeframe === 'all' }} onclick={() => (timeframe = 'all')}>All time</button>
        <button type="button" aria-pressed={timeframe === '2y'} class={{ active: timeframe === '2y' }} onclick={() => (timeframe = '2y')}>2 yrs</button>
        <button type="button" aria-pressed={timeframe === '1y'} class={{ active: timeframe === '1y' }} onclick={() => (timeframe = '1y')}>1 yr</button>
        <button type="button" aria-pressed={timeframe === '6m'} class={{ active: timeframe === '6m' }} onclick={() => (timeframe = '6m')}>6 mos</button>
      </div>
    {/if}
  </div>

  {#if active}
    <div class="chart-readout mono" aria-live="polite">
      {#if 'drift' in active}
        <span>As of {active.drift.asOfDate}</span>
        <span>· Rating <strong>{fmtOrdinal(active.drift.ordinal)}</strong></span>
        <span class="readout-detail">
          (σ {active.drift.sigma.toFixed(2)}, {fmtDelta(active.drift.change)} from inactivity since
          {active.drift.lastMatchDate})
        </span>
      {:else}
        <span>{active.day.pt.played_date}</span>
        {#if active.day.matchCount > 1}
          <span class="match-count">({active.day.matchCount} matches)</span>
        {/if}
        <span>· Rating <strong>{fmtOrdinal(active.day.pt.ordinal_after)}</strong></span>
        <span class="readout-detail">
          (μ {active.day.pt.mu_after.toFixed(2)} ± σ {active.day.pt.sigma_after.toFixed(2)},
          <span class={deltaClass(active.day.dayDelta)}>
            {fmtDelta(active.day.dayDelta)}
          </span>)
        </span>
      {/if}
    </div>
  {/if}

  {#if points.length === 0}
    <p class="empty-chart">No rated matches recorded for this ladder yet.</p>
  {:else if targets.length === 0}
    <p class="empty-chart">No rated match history in this timeframe.</p>
  {:else}
    <!-- Single focusable chart container (use Left/Right arrow keys or pointer/touch to inspect dates) -->
    <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
    <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
    <svg
      viewBox="0 0 {width} {height}"
      class="chart-svg"
      role="img"
      tabindex="0"
      aria-label="{label} rating history chart. Use left and right arrow keys to inspect dates."
      onpointermove={scrubPointer}
      onpointerdown={scrubPointer}
      onpointerleave={() => (hoveredIdx = null)}
      onkeydown={onKeyScrub}
      onblur={() => (hoveredIdx = null)}
    >
      <defs>
        <linearGradient id={gradId} x1="0" x2="0" y1="0" y2="1">
          <stop offset="0%" stop-color="#0f766e" stop-opacity="0.22" />
          <stop offset="100%" stop-color="#0f766e" stop-opacity="0.01" />
        </linearGradient>
      </defs>

      {#each stats.yTicks as tick}
        <line x1={pad.left} x2={width - pad.right} y1={tick.y} y2={tick.y} stroke="#e2e8f0" stroke-dasharray="3 3" />
        <text x={pad.left - 8} y={tick.y + 4} text-anchor="end" class="axis-label">{Math.round(tick.val)}</text>
      {/each}

      {#if areaPath}
        <path d={areaPath} fill="url(#{gradId})" />
      {/if}

      {#if stats.coords.length >= 2}
        <polyline fill="none" stroke="#0f766e" stroke-width="2.5" stroke-linejoin="round" points={polyline} />
      {/if}

      {#if driftCoord && stats.tailFrom}
        <line
          x1={stats.tailFrom.x}
          y1={stats.tailFrom.y}
          x2={driftCoord.x}
          y2={driftCoord.y}
          stroke="#64748b"
          stroke-width="2"
          stroke-dasharray="6 5"
          class="drift-line"
        />
      {/if}

      {#if hovered}
        <line
          x1={hovered.x}
          x2={hovered.x}
          y1={pad.top}
          y2={pad.top + innerH}
          stroke="#94a3b8"
          stroke-dasharray="3 3"
          stroke-width="1"
        />
      {/if}

      {#each stats.coords as c, idx}
        <circle
          cx={c.x}
          cy={c.y}
          r={hoveredIdx === idx ? 5.5 : stats.coords.length > 40 ? 2.5 : 3.2}
          fill={hoveredIdx === idx ? '#0d5e58' : '#0f766e'}
          stroke="#ffffff"
          stroke-width="1.3"
          class="chart-dot"
        />
      {/each}

      {#if driftCoord}
        <circle
          cx={driftCoord.x}
          cy={driftCoord.y}
          r={driftActive ? 6 : 4.5}
          fill="#ffffff"
          stroke="#64748b"
          stroke-width="2"
          class="drift-end"
        >
          <title>
            As of {driftCoord.drift.asOfDate}: rating {fmtOrdinal(
              driftCoord.drift.ordinal
            )}, {fmtDelta(driftCoord.drift.change)} from inactivity since {driftCoord.drift
              .lastMatchDate}
          </title>
        </circle>
        <text x={driftCoord.x} y={driftCoord.y - 11} text-anchor="end" class="axis-label">
          As of {driftCoord.drift.asOfDate}
        </text>
      {/if}

      {#each stats.xTicks as xt}
        <text x={xt.x} y={height - 10} text-anchor={xt.anchor} class="axis-label">
          {xt.label}
        </text>
      {/each}
    </svg>
  {/if}
</div>

<style>
  .chart-box {
    width: 100%;
  }
  .chart-top {
    display: flex;
    justify-content: space-between;
    align-items: center;
    flex-wrap: wrap;
    gap: 10px;
    margin-bottom: 8px;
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
  .chart-readout {
    display: flex;
    align-items: baseline;
    flex-wrap: wrap;
    gap: 6px;
    margin-bottom: 8px;
    font-size: 0.84rem;
    color: var(--text-muted);
  }
  .match-count {
    color: var(--text-subtle);
    font-size: 0.8rem;
  }
  .readout-detail {
    color: var(--text-subtle);
  }
  .chart-svg {
    width: 100%;
    height: auto;
    display: block;
    cursor: crosshair;
    touch-action: pan-y;
    border-radius: 6px;
  }
  .axis-label {
    fill: #475569;
    font-size: 11px;
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  }
  .chart-dot {
    transition: r 0.1s;
  }
  .empty-chart {
    color: var(--text-subtle);
    padding: 28px 0;
    text-align: center;
    margin: 0;
  }
</style>
