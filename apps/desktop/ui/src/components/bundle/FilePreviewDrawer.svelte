<script lang="ts">
  import { fly } from 'svelte/transition';
  import { X, FileCode2, ListTree } from '@lucide/svelte';
  import type { ThemedToken } from 'shiki/core';
  import { ipc, type FilePreviewResult } from '../../lib/ipc';
  import { tokenizeLines } from '../../lib/highlighter';
  import { workspace, formatTokens } from '../../lib/stores/workspace.svelte';
  import { t } from '../../lib/i18n.svelte';

  let {
    relPath,
    outlineSupported,
    onClose,
  }: {
    relPath: string;
    outlineSupported: boolean;
    onClose: () => void;
  } = $props();

  let outlineMode = $state(false);
  let preview = $state<FilePreviewResult | null>(null);
  let tokenized = $state<ThemedToken[][]>([]);
  let loading = $state(false);
  let errorMsg = $state<string | null>(null);

  const isDark = $derived(workspace.config.theme_mode === 'Dark');

  const fileEntry = $derived(workspace.files.find((f) => f.rel_path === relPath) ?? null);
  const currentSelectionMode = $derived(
    fileEntry?.selected ? 'full' : fileEntry?.outline_selected ? 'outline' : 'off'
  );

  const splitPath = $derived.by(() => {
    const idx = relPath.lastIndexOf('/');
    if (idx < 0) return { dir: '', name: relPath };
    return { dir: relPath.slice(0, idx + 1), name: relPath.slice(idx + 1) };
  });

  $effect(() => {
    if (!outlineSupported && outlineMode) {
      outlineMode = false;
    }
  });

  $effect(() => {
    const path = relPath;
    const wantOutline = outlineMode && outlineSupported;
    const dark = isDark;
    let cancelled = false;

    loading = true;
    errorMsg = null;

    ipc
      .previewFile(path, wantOutline)
      .then(async (res) => {
        if (cancelled) return;
        preview = res;
        const lines = res.content.split('\n');
        const capped = lines.slice(0, 1500);
        const toks = await tokenizeLines(capped, path, dark);
        if (!cancelled) {
          tokenized = toks;
        }
      })
      .catch((e) => {
        if (!cancelled) {
          errorMsg = String(e);
          preview = null;
          tokenized = [];
        }
      })
      .finally(() => {
        if (!cancelled) loading = false;
      });

    return () => {
      cancelled = true;
    };
  });

  async function setMode(mode: 'full' | 'outline' | 'off') {
    const snap = await ipc.updateFileModes([[relPath, mode === 'full', mode === 'outline']]);
    workspace.applySnapshot(snap);
  }
</script>

<aside
  in:fly={{ x: 16, duration: 150 }}
  class="studio-card flex flex-col h-full min-w-0 overflow-hidden"
>
  <div
    class="px-3.5 py-2.5 border-b flex items-center justify-between gap-2 shrink-0"
    style="border-color: var(--border-soft);"
  >
    <div class="min-w-0 flex flex-col gap-0.5">
      <div class="flex items-center gap-1.5 min-w-0">
        <span
          class="px-1.5 py-0 rounded text-[10px] font-bold uppercase shrink-0"
          style={outlineMode && outlineSupported
            ? 'background: var(--teal-bg); color: var(--teal);'
            : 'background: var(--accent-bg); color: var(--accent-fg);'}
        >
          {outlineMode && outlineSupported ? t('preview.outline') : t('preview.full')}
        </span>
        <span class="font-mono text-xs truncate" title={relPath}>
          {#if splitPath.dir}
            <span style="color: var(--text-muted);">{splitPath.dir}</span>
          {/if}
          <span class="font-semibold" style="color: var(--text-primary);">{splitPath.name}</span>
        </span>
      </div>

      {#if preview}
        <div class="flex items-center gap-2 text-[11px] font-mono tabular-nums" style="color: var(--text-muted);">
          <span>{t('preview.lines', { count: preview.lines })}</span>
          <span>·</span>
          <span style="color: {outlineMode && outlineSupported ? 'var(--teal)' : 'var(--text-secondary)'};">
            {formatTokens(preview.tokens)}
          </span>
          {#if fileEntry}
            <span>·</span>
            <button
              type="button"
              class="underline decoration-dotted cursor-pointer font-sans"
              style="color: {currentSelectionMode === 'full'
                ? 'var(--text-primary)'
                : currentSelectionMode === 'outline'
                  ? 'var(--teal)'
                  : 'var(--text-muted)'};"
              onclick={() => {
                if (currentSelectionMode === 'off') setMode('full');
                else if (currentSelectionMode === 'full' && outlineSupported) setMode('outline');
                else setMode('off');
              }}
              title={t('preview.cycleModeTip')}
            >
              {t('preview.inBundle')}
              {currentSelectionMode === 'full'
                ? t('tree.modeFull')
                : currentSelectionMode === 'outline'
                  ? t('tree.modeOutline')
                  : t('tree.modeOff')}
            </button>
          {/if}
        </div>
      {/if}
    </div>

    <div class="flex items-center gap-1.5 shrink-0">
      {#if outlineSupported}
        <div class="studio-segmented text-[11px]">
          <button
            type="button"
            class="px-2 py-0.5 rounded flex items-center gap-1 cursor-pointer transition-colors"
            style={!outlineMode
              ? 'background: var(--accent); color: var(--accent-contrast); font-weight: 600;'
              : 'color: var(--text-muted);'}
            onclick={() => (outlineMode = false)}
          >
            <FileCode2 size={11} />
            <span>{t('preview.full')}</span>
          </button>
          <button
            type="button"
            class="px-2 py-0.5 rounded flex items-center gap-1 cursor-pointer transition-colors"
            style={outlineMode
              ? 'background: var(--teal); color: var(--teal-contrast); font-weight: 600;'
              : 'color: var(--text-muted);'}
            onclick={() => (outlineMode = true)}
          >
            <ListTree size={11} />
            <span>{t('preview.outline')}</span>
          </button>
        </div>
      {/if}

      <button type="button" class="studio-btn-ghost p-1" onclick={onClose} title={t('preview.close')}>
        <X size={14} />
      </button>
    </div>
  </div>

  <div
    class="flex-1 overflow-auto py-2 px-1 font-mono text-[12px] leading-[21px]"
    style="background: var(--diff-gutter-bg);"
  >
    {#if loading}
      <div class="p-4 text-xs font-sans" style="color: var(--text-muted);">
        {t('preview.loading')}
      </div>
    {:else if errorMsg}
      <div class="p-4 text-xs font-sans" style="color: var(--danger);">{errorMsg}</div>
    {:else}
      {#each tokenized as lineTokens, idx}
        <div class="flex whitespace-pre px-1.5 rounded-sm studio-row-hover">
          <span
            class="w-10 pr-3 text-right select-none shrink-0 text-[11px] tabular-nums"
            style="color: var(--text-muted); opacity: 0.7;"
          >
            {idx + 1}
          </span>
          <span class="min-w-0">
            {#each lineTokens as tok}
              <span style={tok.color ? `color: ${tok.color}` : undefined}>{tok.content}</span>
            {/each}
          </span>
        </div>
      {/each}
      {#if preview && preview.lines > 1500}
        <div
          class="mt-2 mx-3 px-3 py-1.5 rounded-md text-[11px] font-sans"
          style="background: var(--bg-elevated); color: var(--text-muted);"
        >
          {t('preview.truncated', { total: preview.lines.toLocaleString() })}
        </div>
      {/if}
    {/if}
  </div>
</aside>
