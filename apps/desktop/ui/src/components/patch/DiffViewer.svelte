<script lang="ts">
  import { createVirtualizer } from '@tanstack/svelte-virtual';
  import { get } from 'svelte/store';
  import type { ThemedToken } from 'shiki/core';
  import type { DiffLine, InlineSpan, SideBySideRow } from '../../lib/ipc';
  import { tokenizeLines } from '../../lib/highlighter';
  import { workspace } from '../../lib/stores/workspace.svelte';
  import { t } from '../../lib/i18n.svelte';

  let {
    relPath,
    lines,
    sbsRows,
    mode = 'unified',
    scrollToIndex = null,
  }: {
    relPath: string;
    lines: DiffLine[];
    sbsRows: SideBySideRow[];
    mode: 'unified' | 'sbs';
    scrollToIndex: number | null;
  } = $props();

  let scrollEl = $state<HTMLDivElement | null>(null);
  let unifiedTokens = $state<ThemedToken[][]>([]);
  let leftTokens = $state<ThemedToken[][]>([]);
  let rightTokens = $state<ThemedToken[][]>([]);

  const isDark = $derived(workspace.config.theme_mode === 'Dark');
  const rowCount = $derived(mode === 'unified' ? lines.length : sbsRows.length);

  $effect(() => {
    const path = relPath;
    const dark = isDark;
    const curMode = mode;
    const curLines = lines;
    const curSbs = sbsRows;
    let cancelled = false;

    if (curMode === 'unified') {
      const texts = curLines.map((l) => (l.kind === 'Hunk' ? '' : l.text));
      tokenizeLines(texts, path, dark).then((toks) => {
        if (!cancelled) unifiedTokens = toks;
      });
    } else {
      const lTexts = curSbs.map((r) => (r.is_hunk ? '' : r.left_text));
      const rTexts = curSbs.map((r) => (r.is_hunk ? '' : r.right_text));
      Promise.all([tokenizeLines(lTexts, path, dark), tokenizeLines(rTexts, path, dark)]).then(
        ([lt, rt]) => {
          if (!cancelled) {
            leftTokens = lt;
            rightTokens = rt;
          }
        }
      );
    }

    return () => {
      cancelled = true;
    };
  });

  const virtualizer = createVirtualizer<HTMLDivElement, HTMLDivElement>({
    count: 0,
    getScrollElement: () => scrollEl,
    estimateSize: () => 22,
    overscan: 18,
  });

  $effect.pre(() => {
    const count = rowCount;
    const el = scrollEl;
    const v = get(virtualizer);
    v.setOptions({
      count,
      getScrollElement: () => el,
      estimateSize: () => 22,
      overscan: 18,
    });
    v.measure();
  });

  $effect(() => {
    if (scrollToIndex !== null && scrollToIndex >= 0 && scrollToIndex < rowCount) {
      get(virtualizer).scrollToIndex(scrollToIndex, { align: 'start' });
    }
  });

  function mergeShikiWithInlineSpans(
    tokens: ThemedToken[] | undefined,
    fallbackText: string,
    spans?: InlineSpan[]
  ): { text: string; color?: string; emphasized: boolean }[] {
    const baseTokens: ThemedToken[] =
      tokens && tokens.length > 0 ? tokens : [{ content: fallbackText, offset: 0 }];
    if (!spans || spans.length === 0 || !spans.some((s) => s.emphasized)) {
      return baseTokens.map((t) => ({ text: t.content, color: t.color, emphasized: false }));
    }

    const emphMask: boolean[] = [];
    for (const sp of spans) {
      for (let i = 0; i < sp.text.length; i++) {
        emphMask.push(sp.emphasized);
      }
    }

    const out: { text: string; color?: string; emphasized: boolean }[] = [];
    let cursor = 0;
    for (const tok of baseTokens) {
      const content = tok.content;
      if (!content) continue;
      let segStart = 0;
      let curEmph = emphMask[cursor] ?? false;
      for (let i = 1; i <= content.length; i++) {
        const nextEmph = i < content.length ? (emphMask[cursor + i] ?? false) : !curEmph;
        if (i === content.length || nextEmph !== curEmph) {
          out.push({
            text: content.slice(segStart, i),
            color: tok.color,
            emphasized: curEmph,
          });
          segStart = i;
          curEmph = nextEmph;
        }
      }
      cursor += content.length;
    }
    return out;
  }
</script>

{#if lines.length === 0}
  <div class="studio-card p-5 flex items-center gap-3 text-xs">
    <span
      class="px-2 py-0.5 rounded-full font-bold"
      style="background: var(--teal-bg); color: var(--teal);"
    >
      {t('patch.syncedBadge')}
    </span>
    <span style="color: var(--text-secondary);">
      {t('patch.syncedDesc')}
    </span>
  </div>
{:else}
  <div
    bind:this={scrollEl}
    class="flex-1 min-h-0 overflow-auto rounded-[10px] border font-mono text-[12px] leading-[22px]"
    style="background: var(--diff-gutter-bg); border-color: var(--border-soft);"
  >
    <div style="height: {$virtualizer.getTotalSize()}px; width: 100%; position: relative;">
      {#if mode === 'unified'}
        {#each $virtualizer.getVirtualItems() as vRow (vRow.index)}
          {@const line = lines[vRow.index]}
          {#if line}
          {@const rowBg =
            line.kind === 'Hunk'
              ? 'var(--diff-hunk-bg)'
              : line.kind === 'Added'
                ? 'var(--diff-add-bg)'
                : line.kind === 'Removed'
                  ? 'var(--diff-del-bg)'
                  : 'transparent'}
          {@const emphBg =
            line.kind === 'Added' ? 'var(--diff-add-emph)' : 'var(--diff-del-emph)'}
          <div
            style="position: absolute; top: 0; left: 0; min-width: 100%; height: {vRow.size}px; transform: translateY({vRow.start}px); background: {rowBg};"
            class="flex items-center whitespace-pre px-2"
          >
            {#if line.kind === 'Hunk'}
              <span class="font-semibold text-[11.5px]" style="color: var(--diff-hunk-fg);">
                {line.text}
              </span>
            {:else}
              {@const segs = mergeShikiWithInlineSpans(
                unifiedTokens[vRow.index],
                line.text,
                line.inline_spans
              )}
              <span
                class="w-10 text-right pr-2 select-none shrink-0 text-[11px] tabular-nums"
                style="color: var(--text-muted); opacity: 0.72;"
              >
                {line.old_line ?? ''}
              </span>
              <span
                class="w-10 text-right pr-2 select-none shrink-0 text-[11px] tabular-nums border-r mr-2"
                style="color: var(--text-muted); opacity: 0.72; border-color: var(--border-soft);"
              >
                {line.new_line ?? ''}
              </span>
              <span
                class="w-4 select-none shrink-0 font-bold"
                style="color: {line.kind === 'Added'
                  ? 'var(--success)'
                  : line.kind === 'Removed'
                    ? 'var(--danger)'
                    : 'var(--text-muted)'};"
              >
                {line.kind === 'Added' ? '+' : line.kind === 'Removed' ? '-' : ' '}
              </span>
              <span>
                {#each segs as seg}
                  <span
                    style="{seg.color ? `color: ${seg.color};` : ''}{seg.emphasized
                      ? `background: ${emphBg}; border-radius: 2px;`
                      : ''}"
                  >{seg.text}</span>
                {/each}
              </span>
            {/if}
          </div>
          {/if}
        {/each}
      {:else}
        {#each $virtualizer.getVirtualItems() as vRow (vRow.index)}
          {@const row = sbsRows[vRow.index]}
          {#if row}
          <div
            style="position: absolute; top: 0; left: 0; min-width: 100%; height: {vRow.size}px; transform: translateY({vRow.start}px);"
            class="grid grid-cols-2"
          >
            {#if row.is_hunk}
              <div
                class="col-span-2 px-3 font-semibold text-[11.5px] flex items-center"
                style="background: var(--diff-hunk-bg); color: var(--diff-hunk-fg);"
              >
                {row.hunk_text}
              </div>
            {:else}
              {@const lSegs = mergeShikiWithInlineSpans(
                leftTokens[vRow.index],
                row.left_text,
                row.left_spans
              )}
              {@const rSegs = mergeShikiWithInlineSpans(
                rightTokens[vRow.index],
                row.right_text,
                row.right_spans
              )}
              <div
                class="flex items-center whitespace-pre overflow-hidden border-r px-1.5"
                style="border-color: var(--border-soft); background: {row.left_kind === 'Removed'
                  ? 'var(--diff-del-bg)'
                  : 'transparent'};"
              >
                <span
                  class="w-9 text-right pr-2 select-none shrink-0 text-[11px] tabular-nums"
                  style="color: var(--text-muted); opacity: 0.72;"
                >
                  {row.left_line ?? ''}
                </span>
                <span class="truncate">
                  {#each lSegs as seg}
                    <span
                      style="{seg.color ? `color: ${seg.color};` : ''}{seg.emphasized
                        ? 'background: var(--diff-del-emph); border-radius: 2px;'
                        : ''}"
                    >{seg.text}</span>
                  {/each}
                </span>
              </div>

              <div
                class="flex items-center whitespace-pre overflow-hidden px-1.5"
                style="background: {row.right_kind === 'Added'
                  ? 'var(--diff-add-bg)'
                  : 'transparent'};"
              >
                <span
                  class="w-9 text-right pr-2 select-none shrink-0 text-[11px] tabular-nums"
                  style="color: var(--text-muted); opacity: 0.72;"
                >
                  {row.right_line ?? ''}
                </span>
                <span class="truncate">
                  {#each rSegs as seg}
                    <span
                      style="{seg.color ? `color: ${seg.color};` : ''}{seg.emphasized
                        ? 'background: var(--diff-add-emph); border-radius: 2px;'
                        : ''}"
                    >{seg.text}</span>
                  {/each}
                </span>
              </div>
            {/if}
          </div>
          {/if}
        {/each}
      {/if}
    </div>
  </div>
{/if}
