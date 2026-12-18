<script lang="ts">
  import { createVirtualizer } from '@tanstack/svelte-virtual';
  import { get } from 'svelte/store';
  import { Search, X } from '@lucide/svelte';
  import type { PatchStatus, RestoreItem } from '../../lib/ipc';
  import { formatBytes } from '../../lib/stores/workspace.svelte';
  import { t } from '../../lib/i18n.svelte';

  let {
    items,
    selectedIndex,
    onSelectIndex,
    onToggleItem,
  }: {
    items: RestoreItem[];
    selectedIndex: number | null;
    onSelectIndex: (idx: number) => void;
    onToggleItem: (idx: number, selected: boolean) => void;
  } = $props();

  type StatusFilter = 'all' | 'failed' | 'review' | 'ready';

  let search = $state('');
  let statusFilter = $state<StatusFilter>('all');
  let scrollEl = $state<HTMLDivElement | null>(null);

  const counts = $derived.by(() => {
    let failed = 0;
    let review = 0;
    let ready = 0;
    for (const it of items) {
      if (it.status === 'Failed' || it.status === 'FailedNoFile') failed += 1;
      else if (it.status === 'ReviewRequired' || it.status === 'StaleSource') review += 1;
      else if (it.status === 'FullFileReady' || it.status === 'PatchExactReady') ready += 1;
    }
    return { failed, review, ready };
  });

  const filtered = $derived.by(() => {
    const kw = search.trim().toLowerCase();
    const out: { idx: number; item: RestoreItem }[] = [];
    for (let i = 0; i < items.length; i++) {
      const it = items[i];
      if (kw && !it.rel_path.toLowerCase().includes(kw)) continue;
      if (
        statusFilter === 'failed' &&
        it.status !== 'Failed' &&
        it.status !== 'FailedNoFile'
      ) {
        continue;
      }
      if (
        statusFilter === 'review' &&
        it.status !== 'ReviewRequired' &&
        it.status !== 'StaleSource'
      ) {
        continue;
      }
      if (
        statusFilter === 'ready' &&
        it.status !== 'FullFileReady' &&
        it.status !== 'PatchExactReady'
      ) {
        continue;
      }
      out.push({ idx: i, item: it });
    }
    return out;
  });

  const virtualizer = createVirtualizer<HTMLDivElement, HTMLDivElement>({
    count: 0,
    getScrollElement: () => scrollEl,
    estimateSize: () => 78,
    overscan: 8,
  });

  $effect.pre(() => {
    const count = filtered.length;
    const el = scrollEl;
    const v = get(virtualizer);
    v.setOptions({
      count,
      getScrollElement: () => el,
      estimateSize: () => 78,
      overscan: 8,
    });
    v.measure();
  });

  function statusMeta(status: PatchStatus): { label: string; style: string; allowApply: boolean } {
    switch (status) {
      case 'FullFileReady':
        return {
          label: t('status.full'),
          style: 'background: var(--accent-bg); color: var(--accent-fg);',
          allowApply: true,
        };
      case 'PatchExactReady':
        return {
          label: t('status.patchOk'),
          style: 'background: var(--success-bg); color: var(--success);',
          allowApply: true,
        };
      case 'AlreadyApplied':
        return {
          label: t('status.synced'),
          style: 'background: var(--teal-bg); color: var(--teal);',
          allowApply: false,
        };
      case 'ReviewRequired':
        return {
          label: t('status.review'),
          style: 'background: var(--warning-bg); color: var(--warning);',
          allowApply: true,
        };
      case 'StaleSource':
        return {
          label: t('status.stale'),
          style: 'background: var(--warning-bg); color: var(--warning);',
          allowApply: false,
        };
      case 'FailedNoFile':
        return {
          label: t('status.missing'),
          style: 'background: var(--danger-bg); color: var(--danger);',
          allowApply: false,
        };
      default:
        return {
          label: t('status.failed'),
          style: 'background: var(--danger-bg); color: var(--danger);',
          allowApply: false,
        };
    }
  }
</script>

<div class="studio-card flex flex-col h-full min-w-0 overflow-hidden">
  <div
    class="px-3 py-2 border-b flex items-center justify-between gap-2 shrink-0"
    style="border-color: var(--border-soft);"
  >
    <span class="text-xs font-semibold tabular-nums" style="color: var(--text-secondary);">
      {t('patch.queueTitle', { shown: filtered.length, total: items.length })}
    </span>
    <div class="studio-input flex items-center gap-1.5 w-36 py-0.5 px-2">
      <Search size={12} class="shrink-0 pointer-events-none" style="color: var(--text-muted);" />
      <input
        class="flex-1 min-w-0 bg-transparent border-0 outline-none text-xs"
        style="color: var(--text-primary);"
        placeholder={t('patch.filterPlaceholder')}
        bind:value={search}
      />
      {#if search}
        <button
          type="button"
          class="shrink-0 cursor-pointer"
          style="color: var(--text-muted);"
          title={t('tree.clearFilter')}
          onclick={() => (search = '')}
        >
          <X size={11} />
        </button>
      {/if}
    </div>
  </div>

  {#if counts.failed > 0 || counts.review > 0}
    <div
      class="px-2.5 py-1.5 border-b flex items-center gap-1 text-[10.5px] shrink-0 overflow-x-auto"
      style="border-color: var(--border-subtle); background: var(--bg-panel);"
    >
      <button
        type="button"
        class="px-2 py-0.5 rounded-md font-semibold cursor-pointer tabular-nums"
        style={statusFilter === 'all'
          ? 'background: var(--accent); color: var(--accent-contrast);'
          : 'color: var(--text-muted);'}
        onclick={() => (statusFilter = 'all')}
      >
        {t('patch.filterAll')} ({items.length})
      </button>
      {#if counts.failed > 0}
        <button
          type="button"
          class="px-2 py-0.5 rounded-md font-semibold cursor-pointer tabular-nums"
          style={statusFilter === 'failed'
            ? 'background: var(--danger); color: #ffffff;'
            : 'background: var(--danger-bg); color: var(--danger);'}
          onclick={() => (statusFilter = 'failed')}
        >
          {t('patch.filterFailed')} ({counts.failed})
        </button>
      {/if}
      {#if counts.review > 0}
        <button
          type="button"
          class="px-2 py-0.5 rounded-md font-semibold cursor-pointer tabular-nums"
          style={statusFilter === 'review'
            ? 'background: var(--warning); color: #161208;'
            : 'background: var(--warning-bg); color: var(--warning);'}
          onclick={() => (statusFilter = 'review')}
        >
          {t('patch.filterReview')} ({counts.review})
        </button>
      {/if}
      {#if counts.ready > 0}
        <button
          type="button"
          class="px-2 py-0.5 rounded-md font-semibold cursor-pointer tabular-nums"
          style={statusFilter === 'ready'
            ? 'background: var(--success); color: var(--success-contrast);'
            : 'background: var(--success-bg); color: var(--success);'}
          onclick={() => (statusFilter = 'ready')}
        >
          {t('patch.filterReady')} ({counts.ready})
        </button>
      {/if}
    </div>
  {/if}

  <div bind:this={scrollEl} class="flex-1 overflow-y-auto p-2">
    <div style="height: {$virtualizer.getTotalSize()}px; width: 100%; position: relative;">
      {#each $virtualizer.getVirtualItems() as vRow (filtered[vRow.index]?.item.rel_path ?? vRow.index)}
        {@const entry = filtered[vRow.index]}
        {#if entry}
        {@const it = entry.item}
        {@const active = selectedIndex === entry.idx}
        {@const meta = statusMeta(it.status)}
        <div
          style="position: absolute; top: 0; left: 0; width: 100%; height: {vRow.size}px; transform: translateY({vRow.start}px);"
          class="pb-1.5"
        >
          <div
            role="button"
            tabindex="0"
            class="h-full rounded-lg border px-2.5 py-2 flex flex-col justify-between cursor-pointer transition-colors"
            style="background: {active ? 'var(--accent-bg)' : 'var(--bg-canvas)'}; border-color: {active
              ? 'var(--accent)'
              : 'var(--border-soft)'};"
            onclick={() => onSelectIndex(entry.idx)}
            onkeydown={(e) => e.key === 'Enter' && onSelectIndex(entry.idx)}
          >
            <div class="flex items-center justify-between gap-2">
              <div class="flex items-center gap-1.5">
                <input
                  type="checkbox"
                  disabled={!meta.allowApply}
                  checked={it.selected}
                  onclick={(e) => e.stopPropagation()}
                  onchange={(e) => onToggleItem(entry.idx, e.currentTarget.checked)}
                />
                <span class="px-1.5 py-0 rounded text-[10px] font-bold" style={meta.style}>
                  {meta.label}
                </span>
              </div>
              <div class="flex items-center gap-1.5 font-mono text-[10.5px] tabular-nums">
                {#if it.diff_stats.added > 0}
                  <span style="color: var(--success);">+{it.diff_stats.added}</span>
                {/if}
                {#if it.diff_stats.removed > 0}
                  <span style="color: var(--danger);">-{it.diff_stats.removed}</span>
                {/if}
                <span style="color: var(--text-muted);">{formatBytes(it.final_content.length)}</span>
              </div>
            </div>

            <div class="font-mono text-[12px] font-semibold truncate">{it.rel_path}</div>
            <div class="text-[11px] truncate" style="color: var(--text-muted);">{it.note}</div>
          </div>
        </div>
        {/if}
      {/each}
    </div>
  </div>
</div>
