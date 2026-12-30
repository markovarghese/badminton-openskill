<script lang="ts">
  import type { HistoryPoint } from '../lib/api';
  import { fmtDelta, fmtOrdinal } from '../lib/api';

  interface Props {
    points: HistoryPoint[];
    label: string;
  }

  let { points, label }: Props = $props();
  let hoveredIdx = $state<number | null>(null);

  const width = 760;
  const height = 250;
  const pad = { top: 20, right: 24, bottom: 34, left: 56 };
  const innerW = width - pad.left - pad.right;
  const innerH = height - pad.top - pad.bottom;

  let stats = $derived.by(() => {
    if (points.length === 0) {
      return { minY: 1400, maxY: 1600, coords: [] as { x: number; y: number; pt: HistoryPoint }[] };
    }
    const vals = points.map((p) => p.ordinal_after);
    let minV = Math.min(...vals);
    let maxV = Math.max(...vals);
    const span = Math.max(maxV - minV, 40);
    const minY = Math.floor((minV - span * 0.15) / 10) * 10;
    const maxY = Math.ceil((maxV + span * 0.15) / 10) * 10;
    const denomX = Math.max(points.length - 1, 1);

    const coords = points.map((pt, i) => {
      const x = pad.left + (points.length === 1 ? innerW / 2 : (i / denomX) * innerW);
      const y = pad.top + innerH - ((pt.ordinal_after - minY) / (maxY - minY)) * innerH;
      return { x, y, pt };
    });
    return { minY, maxY, coords };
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

  let yTicks = $derived.by(() => {
    const ticks: { val: number; y: number }[] = [];
    const steps = 4;
    for (let i = 0; i <= steps; i++) {
      const val = stats.minY + ((stats.maxY - stats.minY) * i) / steps;
      const y = pad.top + innerH - ((val - stats.minY) / (stats.maxY - stats.minY)) * innerH;
      ticks.push({ val, y });
    }
    return ticks;
  });

  let activeCoord = $derived(
    hoveredIdx !== null && hoveredIdx < stats.coords.length
      ? stats.coords[hoveredIdx]
      : stats.coords.length > 0
        ? stats.coords[stats.coords.length - 1]
        : null
  );
</script>

<div class="chart-box">
  <div class="chart-header">
    <div class="chart-title-wrap">
      <strong>{label} Rating Progression</strong>
      <span class="chart-dir-cue">Higher = stronger ↑</span>
    </div>
    {#if activeCoord}
      <span class="chart-readout mono">
        {activeCoord.pt.played_date} · Rating <strong>{fmtOrdinal(activeCoord.pt.ordinal_after)}</strong>
        (μ {activeCoord.pt.mu_after.toFixed(2)} ± σ {activeCoord.pt.sigma_after.toFixed(2)},
        <span class={activeCoord.pt.delta_ordinal >= 0 ? 'delta-pos' : 'delta-neg'}>
          {fmtDelta(activeCoord.pt.delta_ordinal)}
        </span>)
      </span>
    {/if}
  </div>

  {#if points.length === 0}
    <p class="empty-chart">No rated matches recorded for this ladder yet.</p>
  {:else}
    <svg viewBox="0 0 {width} {height}" class="chart-svg" role="img" aria-label="{label} rating history chart">
      <defs>
        <linearGradient id="areaGrad" x1="0" x2="0" y1="0" y2="1">
          <stop offset="0%" stop-color="#0f766e" stop-opacity="0.22" />
          <stop offset="100%" stop-color="#0f766e" stop-opacity="0.01" />
        </linearGradient>
      </defs>

      {#each yTicks as tick}
        <line x1={pad.left} x2={width - pad.right} y1={tick.y} y2={tick.y} stroke="#e2e8f0" stroke-dasharray="3 3" />
        <text x={pad.left - 8} y={tick.y + 4} text-anchor="end" class="axis-label">{Math.round(tick.val)}</text>
      {/each}

      {#if areaPath}
        <path d={areaPath} fill="url(#areaGrad)" />
      {/if}

      {#if stats.coords.length >= 2}
        <polyline fill="none" stroke="#0f766e" stroke-width="2.5" stroke-linejoin="round" points={polyline} />
      {/if}

      {#each stats.coords as c, idx}
        <circle
          cx={c.x}
          cy={c.y}
          r={hoveredIdx === idx ? 5.5 : 3.5}
          fill={hoveredIdx === idx ? '#0d5e58' : '#0f766e'}
          stroke="#ffffff"
          stroke-width="1.5"
          class="chart-dot"
          role="button"
          tabindex="0"
          aria-label="Match on {c.pt.played_date}: ordinal {fmtOrdinal(c.pt.ordinal_after)}"
          onmouseenter={() => (hoveredIdx = idx)}
          onfocus={() => (hoveredIdx = idx)}
          onmouseleave={() => (hoveredIdx = null)}
        />
      {/each}

      {#if stats.coords.length > 0}
        <text x={pad.left} y={height - 8} class="axis-label">{stats.coords[0].pt.played_date}</text>
        {#if stats.coords.length > 1}
          <text x={width - pad.right} y={height - 8} text-anchor="end" class="axis-label">
            {stats.coords[stats.coords.length - 1].pt.played_date}
          </text>
        {/if}
      {/if}
    </svg>
  {/if}
</div>

<style>
  .chart-box {
    width: 100%;
  }
  .chart-header {
    display: flex;
    justify-content: space-between;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
    margin-bottom: 10px;
    font-size: 0.9rem;
  }
  .chart-title-wrap {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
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
    font-size: 0.84rem;
    color: var(--text-muted);
  }
  .chart-svg {
    width: 100%;
    height: auto;
    display: block;
  }
  .axis-label {
    fill: #64748b;
    font-size: 11px;
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  }
  .chart-dot {
    cursor: pointer;
    transition: r 0.1s;
  }
  .empty-chart {
    color: var(--text-subtle);
    padding: 28px 0;
    text-align: center;
    margin: 0;
  }
</style>
