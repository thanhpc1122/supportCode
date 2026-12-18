<script lang="ts">
  import {
    ClipboardPaste,
    Plus,
    Code2,
    Trash2,
    CheckCheck,
    AlertTriangle,
    Copy,
    ChevronUp,
    ChevronDown,
    X,
    FileDiff,
    PanelLeftClose,
    PanelLeftOpen,
  } from '@lucide/svelte';
  import { ipc } from '../../lib/ipc';
  import { workspace, formatBytes } from '../../lib/stores/workspace.svelte';
  import { t } from '../../lib/i18n.svelte';
  import PatchQueue from './PatchQueue.svelte';
  import DiffViewer from './DiffViewer.svelte';
  import BlockToggleList from './BlockToggleList.svelte';

  let selectedIdx = $state<number | null>(null);
  let diffMode = $state<'unified' | 'sbs'>('unified');
  let hunkCursor = $state(0);
  let scrollToRow = $state<number | null>(null);
  let commitNote = $state('');
  let showRawEditor = $state(false);
  let rawEditorText = $state('');
  let isCommitting = $state(false);
  let isDragging = $state(false);
  let zenDiff = $state(false);

  $effect(() => {
    if (workspace.restoreItems.length === 0) {
      selectedIdx = null;
    } else if (selectedIdx === null || selectedIdx >= workspace.restoreItems.length) {
      selectedIdx = 0;
    }
  });

  const activeItem = $derived(
    selectedIdx !== null ? workspace.restoreItems[selectedIdx] ?? null : null
  );

  const applicableCount = $derived(
    workspace.restoreItems.filter(
      (it) =>
        it.selected &&
        (it.status === 'FullFileReady' ||
          it.status === 'PatchExactReady' ||
          it.status === 'ReviewRequired')
    ).length
  );

  const nextMilestone = $derived(workspace.latestSequence + 1);

  export async function pasteNew() {
    try {
      const res = await ipc.pastePayloadBlock(false);
      workspace.restoreItems = res.items;
      workspace.pastedBlocks = res.pasted_blocks;
      selectedIdx = res.items.length > 0 ? 0 : null;
      for (const w of res.warnings) workspace.pushLog('warning', w, true);
      if (res.auto_healed_fixes > 0) {
        workspace.pushLog('info', t('patch.autoHealedLog', { count: res.auto_healed_fixes }));
      }
      workspace.pushLog('success', t('patch.scannedLog', { count: res.items.length }), true);
    } catch (e) {
      workspace.pushLog('error', String(e), true);
    }
  }

  export async function appendBlock() {
    try {
      const res = await ipc.pastePayloadBlock(true);
      workspace.restoreItems = res.items;
      workspace.pastedBlocks = res.pasted_blocks;
      if (selectedIdx === null && res.items.length > 0) selectedIdx = 0;
      workspace.pushLog(
        'success',
        t('patch.appendedLog', { block: res.pasted_blocks.length, count: res.items.length }),
        true
      );
    } catch (e) {
      workspace.pushLog('error', String(e), true);
    }
  }

  async function removeBlock(index?: number) {
    try {
      const res = await ipc.removePayloadBlock(index);
      workspace.restoreItems = res.items;
      workspace.pastedBlocks = res.pasted_blocks;
      if (res.items.length === 0) {
        selectedIdx = null;
        showRawEditor = false;
      }
    } catch (e) {
      workspace.pushLog('error', String(e), true);
    }
  }

  async function applyRawEditor() {
    try {
      const res = await ipc.pastePayloadBlock(false, rawEditorText);
      workspace.restoreItems = res.items;
      workspace.pastedBlocks = res.pasted_blocks;
      selectedIdx = res.items.length > 0 ? 0 : null;
      showRawEditor = false;
      workspace.pushLog('success', t('patch.rescannedRawLog', { count: res.items.length }), true);
    } catch (e) {
      workspace.pushLog('error', String(e), true);
    }
  }

  async function handleDrop(e: DragEvent) {
    e.preventDefault();
    isDragging = false;
    const droppedFiles = e.dataTransfer?.files;
    if (!droppedFiles || droppedFiles.length === 0) return;

    let added = 0;
    for (const file of Array.from(droppedFiles)) {
      if (
        !file.name.endsWith('.txt') &&
        !file.name.endsWith('.md') &&
        !file.type.startsWith('text/')
      ) {
        continue;
      }
      const txt = await file.text();
      if (txt.trim()) {
        const res = await ipc.pastePayloadBlock(
          workspace.pastedBlocks.length > 0 || added > 0,
          txt
        );
        workspace.restoreItems = res.items;
        workspace.pastedBlocks = res.pasted_blocks;
        added += 1;
      }
    }
    if (added > 0) {
      selectedIdx = workspace.restoreItems.length > 0 ? 0 : null;
      workspace.pushLog('success', t('patch.droppedLog', { count: added }), true);
    }
  }

  async function commitSelected() {
    if (applicableCount === 0 || isCommitting) return;
    isCommitting = true;
    try {
      const [outcome, snap] = await ipc.commitPatchQueue(commitNote);
      workspace.applySnapshot(snap);
      for (const err of outcome.errors) workspace.pushLog('error', err, true);
      if (outcome.manifest) {
        commitNote = '';
        workspace.staleWarning = false;
        workspace.pushLog(
          'success',
          t('patch.savedMilestoneLog', {
            seq: outcome.manifest.sequence_number,
            summary: outcome.manifest.summary,
            count: outcome.committed_count,
          }),
          true
        );
        await workspace.rescan(true);
      }
    } catch (e) {
      workspace.pushLog('error', String(e), true);
    } finally {
      isCommitting = false;
    }
  }

  async function copyFixPrompt(surgical: boolean, itemIdx?: number) {
    try {
      const msg = await ipc.copyPatchFixPrompt(surgical, itemIdx);
      workspace.pushLog('success', msg, true);
    } catch (e) {
      workspace.pushLog('error', String(e), true);
    }
  }

  async function copyUnifiedDiff() {
    if (selectedIdx === null) return;
    try {
      const msg = await ipc.copyItemUnifiedDiff(selectedIdx);
      workspace.pushLog('success', msg, true);
    } catch (e) {
      workspace.pushLog('error', String(e), true);
    }
  }

  function jumpHunk(delta: number) {
    if (!activeItem) return;
    const targets =
      diffMode === 'unified'
        ? activeItem.hunk_indices
        : activeItem.cached_sbs
            .map((r, i) => (r.is_hunk ? i : -1))
            .filter((i) => i >= 0);
    if (targets.length === 0) return;
    hunkCursor = (hunkCursor + delta + targets.length) % targets.length;
    scrollToRow = targets[hunkCursor];
  }
</script>

<div
  class="h-full flex flex-col gap-2.5 min-h-0"
  role="region"
  aria-label="Patch workspace"
  ondragover={(e) => {
    e.preventDefault();
    isDragging = true;
  }}
  ondragleave={() => (isDragging = false)}
  ondrop={handleDrop}
>
  <div class="studio-card px-3.5 py-2.5 flex flex-col gap-2 shrink-0">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <div class="flex flex-wrap items-center gap-1.5">
        <button type="button" class="studio-btn-primary flex items-center gap-1.5" onclick={pasteNew}>
          <ClipboardPaste size={13} />
          <span>{t('patch.pasteNew')}</span>
          <span
            class="studio-kbd ml-0.5"
            style="background: rgba(128, 128, 128, 0.22); border-color: rgba(128, 128, 128, 0.38); color: var(--accent-contrast);"
          >
            Ctrl+V
          </span>
        </button>
        <button type="button" class="studio-btn flex items-center gap-1.5" onclick={appendBlock}>
          <Plus size={13} />
          <span>{t('patch.appendBlock')}</span>
        </button>
        <button
          type="button"
          class="studio-btn-ghost flex items-center gap-1.5"
          style={showRawEditor ? 'background: var(--bg-elevated); color: var(--text-primary);' : ''}
          onclick={() => {
            showRawEditor = !showRawEditor;
            if (showRawEditor) rawEditorText = workspace.pastedBlocks.join('\n\n');
          }}
        >
          <Code2 size={13} />
          <span>{t('patch.rawPayload')}</span>
        </button>
        <button
          type="button"
          class="studio-btn-ghost flex items-center gap-1.5"
          disabled={workspace.pastedBlocks.length === 0}
          onclick={() => removeBlock()}
        >
          <Trash2 size={13} />
          <span>{t('patch.clear')}</span>
        </button>
      </div>

      <div class="flex flex-wrap items-center gap-2">
        {#if workspace.restoreItems.length > 0}
          <input
            class="studio-input w-56 text-xs"
            placeholder={t('patch.notePlaceholder', { seq: nextMilestone })}
            bind:value={commitNote}
          />
        {/if}
        <button
          type="button"
          class="studio-btn-success flex items-center gap-1.5 tabular-nums"
          disabled={applicableCount === 0 || isCommitting}
          onclick={commitSelected}
        >
          <CheckCheck size={14} />
          <span>{t('patch.applyBtn', { count: applicableCount, seq: nextMilestone })}</span>
        </button>
      </div>
    </div>

    {#if workspace.pastedBlocks.length > 0 || workspace.restoreItems.length > 0}
      <div
        class="pt-2 border-t flex flex-wrap items-center justify-between gap-2 text-xs"
        style="border-color: var(--border-subtle);"
      >
        <div class="flex flex-wrap items-center gap-1.5">
          {#each workspace.pastedBlocks as blk, idx}
            <span
              class="inline-flex items-center gap-1.5 px-2 py-0.5 rounded-full text-[11px] font-medium tabular-nums"
              style="background: var(--teal-bg); color: var(--teal); border: 1px solid var(--teal-border);"
            >
              <span>{t('patch.blockLabel', { idx: idx + 1 })} · {formatBytes(blk.length)}</span>
              <button
                type="button"
                class="cursor-pointer hover:opacity-75"
                onclick={() => removeBlock(idx)}
                title={t('patch.removeBlock')}
              >
                <X size={11} />
              </button>
            </span>
          {/each}
        </div>

        <div class="flex items-center gap-1">
          <button
            type="button"
            class="studio-btn-ghost text-[11px] py-0.5 px-2"
            onclick={async () => {
              workspace.restoreItems = await ipc.selectPatchItemsMode('safe');
            }}
          >
            {t('patch.selectSafe')}
          </button>
          <button
            type="button"
            class="studio-btn-ghost text-[11px] py-0.5 px-2"
            onclick={async () => {
              workspace.restoreItems = await ipc.selectPatchItemsMode('all_valid');
            }}
          >
            {t('patch.safeAndReview')}
          </button>
          <button
            type="button"
            class="studio-btn-ghost text-[11px] py-0.5 px-2"
            onclick={async () => {
              workspace.restoreItems = await ipc.selectPatchItemsMode('none');
            }}
          >
            {t('patch.deselectAll')}
          </button>
        </div>
      </div>
    {/if}

    {#if showRawEditor}
      <div class="pt-2 border-t flex flex-col gap-2" style="border-color: var(--border-soft);">
        <textarea
          rows="7"
          class="studio-input font-mono text-xs w-full"
          placeholder={t('patch.rawPlaceholder')}
          bind:value={rawEditorText}
        ></textarea>
        <div class="flex justify-end gap-2">
          <button type="button" class="studio-btn-ghost text-xs" onclick={() => (showRawEditor = false)}>
            {t('patch.close')}
          </button>
          <button type="button" class="studio-btn-primary text-xs" onclick={applyRawEditor}>
            {t('patch.rescanPayload')}
          </button>
        </div>
      </div>
    {/if}
  </div>

  {#if workspace.failedPatchCount > 0}
    <div
      class="rounded-xl border px-3.5 py-2.5 flex flex-wrap items-center justify-between gap-2 text-xs shrink-0"
      style="background: var(--danger-bg); border-color: var(--danger-border);"
    >
      <div class="flex items-center gap-2">
        <AlertTriangle size={15} class="shrink-0" style="color: var(--danger);" />
        <span>{t('patch.failedBanner', { count: workspace.failedPatchCount })}</span>
      </div>
      <div class="flex items-center gap-1.5">
        <button type="button" class="studio-btn-danger text-xs" onclick={() => copyFixPrompt(true)}>
          {t('patch.copySurgicalFix')}
        </button>
        <button type="button" class="studio-btn text-xs" onclick={() => copyFixPrompt(false)}>
          {t('patch.fullFallback')}
        </button>
      </div>
    </div>
  {/if}

  {#if workspace.restoreItems.length === 0}
    <div
      role="button"
      tabindex="0"
      class="studio-card flex-1 flex flex-col items-center justify-center gap-3 p-8 text-center cursor-pointer transition-colors"
      style={isDragging ? 'border-color: var(--accent); background: var(--accent-bg);' : ''}
      onclick={pasteNew}
      onkeydown={(e) => e.key === 'Enter' && pasteNew()}
    >
      <div
        class="w-11 h-11 rounded-xl flex items-center justify-center"
        style="background: var(--bg-elevated); color: var(--text-primary); border: 1px solid var(--border-soft);"
      >
        <FileDiff size={20} />
      </div>
      <div class="text-[15px] font-bold tracking-tight">{t('patch.emptyTitle')}</div>
      <p class="text-xs max-w-md leading-relaxed" style="color: var(--text-muted);">
        {t('patch.emptyDescPrefix')} <span class="studio-kbd">Ctrl+V</span>{t('patch.emptyDescMid')} <span class="studio-kbd">Ctrl+Shift+A</span> {t('patch.emptyDescSuffix')}
      </p>
    </div>
  {:else}
    <div
      class="flex-1 min-h-0 grid gap-2.5 {zenDiff
        ? 'grid-cols-1'
        : 'grid-cols-1 lg:grid-cols-[330px_1fr]'}"
    >
      {#if !zenDiff}
        <PatchQueue
          items={workspace.restoreItems}
          selectedIndex={selectedIdx}
          onSelectIndex={(idx) => {
            selectedIdx = idx;
            hunkCursor = 0;
            scrollToRow = null;
          }}
          onToggleItem={async (idx, selected) => {
            workspace.restoreItems = await ipc.togglePatchItemOrBlock(idx, {
              itemSelected: selected,
            });
          }}
        />
      {/if}

      <div class="flex flex-col gap-2 min-w-0 min-h-0">
        {#if activeItem && selectedIdx !== null}
          <div class="studio-card px-3.5 py-2.5 shrink-0">
            <div class="flex flex-wrap items-center justify-between gap-2">
              <div class="flex items-center gap-2 min-w-0">
                <button
                  type="button"
                  class="studio-btn-ghost p-1 shrink-0"
                  title={zenDiff ? t('patch.zenCollapse') : t('patch.zenExpand')}
                  onclick={() => (zenDiff = !zenDiff)}
                >
                  {#if zenDiff}
                    <PanelLeftOpen size={14} />
                  {:else}
                    <PanelLeftClose size={14} />
                  {/if}
                </button>
                <span class="font-mono text-[13px] font-semibold truncate">
                  {activeItem.rel_path}
                </span>
                <span
                  class="px-2 py-0.5 rounded font-mono text-[11px] tabular-nums shrink-0"
                  style="background: var(--bg-elevated);"
                >
                  <span style="color: var(--success);">+{activeItem.diff_stats.added}</span>
                  <span style="color: var(--text-muted);"> / </span>
                  <span style="color: var(--danger);">-{activeItem.diff_stats.removed}</span>
                </span>
              </div>

              <div class="flex flex-wrap items-center gap-1.5">
                {#if activeItem.hunk_indices.length > 0}
                  <div
                    class="inline-flex items-center rounded-lg border overflow-hidden"
                    style="border-color: var(--border-soft); background: var(--bg-canvas);"
                  >
                    <button
                      type="button"
                      class="p-1 cursor-pointer studio-row-hover"
                      style="color: var(--text-secondary);"
                      title={t('patch.prevHunk')}
                      onclick={() => jumpHunk(-1)}
                    >
                      <ChevronUp size={13} />
                    </button>
                    <div class="w-px h-3.5" style="background: var(--border-soft);"></div>
                    <button
                      type="button"
                      class="p-1 cursor-pointer studio-row-hover"
                      style="color: var(--text-secondary);"
                      title={t('patch.nextHunk')}
                      onclick={() => jumpHunk(1)}
                    >
                      <ChevronDown size={13} />
                    </button>
                  </div>
                {/if}

                <div class="studio-segmented text-[11.5px]">
                  <button
                    type="button"
                    class="px-2 py-0.5 rounded cursor-pointer transition-colors"
                    style={diffMode === 'unified'
                      ? 'background: var(--accent); color: var(--accent-contrast); font-weight: 600;'
                      : 'color: var(--text-muted);'}
                    onclick={() => (diffMode = 'unified')}
                  >
                    {t('patch.unified')}
                  </button>
                  <button
                    type="button"
                    class="px-2 py-0.5 rounded cursor-pointer transition-colors"
                    style={diffMode === 'sbs'
                      ? 'background: var(--accent); color: var(--accent-contrast); font-weight: 600;'
                      : 'color: var(--text-muted);'}
                    onclick={() => (diffMode = 'sbs')}
                  >
                    {t('patch.sideBySide')}
                  </button>
                </div>

                <button
                  type="button"
                  class="studio-btn text-xs py-1 flex items-center gap-1"
                  onclick={copyUnifiedDiff}
                >
                  <Copy size={12} />
                  <span>{t('patch.copyDiff')}</span>
                </button>

                {#if activeItem.status === 'Failed' || activeItem.status === 'FailedNoFile'}
                  <button
                    type="button"
                    class="studio-btn-danger text-xs py-1"
                    onclick={() => copyFixPrompt(true, selectedIdx ?? undefined)}
                  >
                    {t('patch.surgicalFix')}
                  </button>
                {/if}
              </div>
            </div>

            <div class="text-xs mt-1" style="color: var(--text-muted);">{activeItem.note}</div>

            <BlockToggleList
              itemIdx={selectedIdx}
              blocks={activeItem.block_results}
              hasFailure={activeItem.status === 'Failed' || activeItem.status === 'FailedNoFile'}
              onToggleBlock={async (blockIdx, enabled) => {
                if (selectedIdx === null) return;
                workspace.restoreItems = await ipc.togglePatchItemOrBlock(selectedIdx, {
                  blockIdx,
                  blockEnabled: enabled,
                });
              }}
            />
          </div>

          <DiffViewer
            relPath={activeItem.rel_path}
            lines={activeItem.cached_diff}
            sbsRows={activeItem.cached_sbs}
            mode={diffMode}
            scrollToIndex={scrollToRow}
          />
        {/if}
      </div>
    </div>
  {/if}
</div>
