<script module lang="ts">
  let nextId = 0;
</script>

<script lang="ts">
  interface Props {
    text: string;
    label?: string;
    align?: 'left' | 'center' | 'right';
  }

  let { text, label = 'More information', align = 'center' }: Props = $props();
  const tooltipId = `infotip-${++nextId}`;

  let triggerEl = $state<HTMLButtonElement | null>(null);
  let popoverEl = $state<HTMLElement | null>(null);
  let hovered = $state(false);
  let popoverHovered = $state(false);
  let focused = $state(false);
  let pinned = $state(false);
  let posStyle = $state('');

  let open = $derived(hovered || popoverHovered || focused || pinned);

  function computePosition() {
    if (!triggerEl) return;
    const rect = triggerEl.getBoundingClientRect();
    const popW = Math.min(260, window.innerWidth - 24);
    const margin = 12;

    let left: number;
    if (align === 'left') {
      left = rect.left;
    } else if (align === 'right') {
      left = rect.right - popW;
    } else {
      left = rect.left + rect.width / 2 - popW / 2;
    }
    left = Math.max(margin, Math.min(window.innerWidth - popW - margin, left));

    const popH = popoverEl?.offsetHeight || 160;
    const spaceBelow = window.innerHeight - rect.bottom - margin;
    const spaceAbove = rect.top - margin;
    const placeAbove = spaceBelow < popH + 8 && spaceAbove > spaceBelow;
    const rawTop = placeAbove ? rect.top - popH - 8 : rect.bottom + 8;
    const top = Math.max(margin, Math.min(window.innerHeight - popH - margin, rawTop));
    posStyle = `left:${Math.round(left)}px;top:${Math.round(top)}px;width:${Math.round(popW)}px;`;
  }

  $effect(() => {
    if (!open) return;
    computePosition();
    const raf = window.requestAnimationFrame(() => computePosition());
    const onOutside = (e: Event) => {
      if (triggerEl && e.target instanceof Node && triggerEl.contains(e.target)) return;
      if (popoverEl && e.target instanceof Node && popoverEl.contains(e.target)) return;
      pinned = false;
      hovered = false;
      popoverHovered = false;
      focused = false;
    };
    const onScrollOrResize = () => computePosition();
    window.addEventListener('pointerdown', onOutside);
    window.addEventListener('scroll', onScrollOrResize, true);
    window.addEventListener('resize', onScrollOrResize);
    return () => {
      window.cancelAnimationFrame(raf);
      window.removeEventListener('pointerdown', onOutside);
      window.removeEventListener('scroll', onScrollOrResize, true);
      window.removeEventListener('resize', onScrollOrResize);
    };
  });
</script>

<span class="info-tip">
  <button
    type="button"
    bind:this={triggerEl}
    class="info-trigger"
    aria-label={label}
    aria-expanded={open}
    aria-describedby={open ? tooltipId : undefined}
    onpointerenter={(e) => {
      if (e.pointerType === 'mouse') hovered = true;
    }}
    onpointerleave={(e) => {
      if (e.pointerType === 'mouse') hovered = false;
    }}
    onclick={(e) => {
      e.stopPropagation();
      pinned = !pinned;
      if (!pinned) {
        hovered = false;
        popoverHovered = false;
        focused = false;
      }
    }}
    onkeydown={(e) => {
      if (e.key === 'Escape') {
        pinned = false;
        hovered = false;
        popoverHovered = false;
        focused = false;
      }
    }}
    onfocus={(e) => {
      if ((e.currentTarget as HTMLElement).matches(':focus-visible')) {
        focused = true;
      }
    }}
    onblur={() => {
      focused = false;
      pinned = false;
    }}
  >
    <span class="info-dot" aria-hidden="true">?</span>
  </button>
  {#if open}
    <span
      bind:this={popoverEl}
      id={tooltipId}
      class="info-popover"
      style={posStyle}
      role="tooltip"
      onpointerenter={(e) => {
        if (e.pointerType === 'mouse') popoverHovered = true;
      }}
      onpointerleave={(e) => {
        if (e.pointerType === 'mouse') popoverHovered = false;
      }}
    >
      {text}
    </span>
  {/if}
</span>

<style>
  .info-tip {
    position: relative;
    display: inline-flex;
    align-items: center;
    vertical-align: middle;
    margin-left: 2px;
  }

  .info-trigger {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    margin: -4px -3px;
    padding: 0;
    border: none;
    background: transparent;
    border-radius: 999px;
    cursor: help;
    user-select: none;
  }

  .info-dot {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 16px;
    height: 16px;
    border-radius: 999px;
    border: 1px solid var(--border-strong);
    background: var(--surface-muted);
    color: var(--text-subtle);
    font-size: 0.68rem;
    font-weight: 700;
    line-height: 1;
    text-transform: none;
    letter-spacing: 0;
    font-family: inherit;
    transition: background 0.15s, color 0.15s, border-color 0.15s;
  }

  .info-trigger:hover .info-dot,
  .info-trigger:focus-visible .info-dot {
    background: var(--accent-soft);
    border-color: var(--accent);
    color: var(--accent-soft-text);
  }

  .info-popover {
    position: fixed;
    padding: 9px 11px;
    border-radius: var(--radius-sm);
    background: #0f172a;
    color: #f8fafc;
    font-size: 0.78rem;
    font-weight: 400;
    line-height: 1.45;
    text-align: left;
    text-transform: none;
    letter-spacing: normal;
    white-space: normal;
    box-shadow: 0 8px 20px rgba(15, 23, 42, 0.25);
    z-index: 90;
    pointer-events: auto;
  }
</style>
