<script lang="ts">
  import {
    RotateCcw,
    ChevronUp,
    ChevronDown,
    History,
    PanelLeftClose,
    PanelLeftOpen,
  } from '@lucide/svelte';
  import { ipc, type RewindImpact, type TxDiffResponse } from '../../lib/ipc';
  import { workspace } from '../../lib/stores/workspace.svelte';
  import { t } from '../../lib/i18n.svelte';
  import TimelineList from './TimelineList.svelte';
  import RewindConfirmModal from './RewindConfirmModal.svelte';
  import DiffViewer from '../patch/DiffViewer.svelte';

  let selectedTxIdx = $state<number | null>(null);
  let selectedFile = $state<string | null>(null);
  let compareVsDisk = $state(false);
  let diffMode = $state<'unified' | 'sbs'>('unified');
  let hunkCursor = $state(0);
  let scrollToRow = $state<number | null>(null);
  let zenDiff = $state(false);

  let txDiff = $state<TxDiffResponse>({
    lines: [],
    sbs: [],
    stats: { added: 0, removed: 0 },
    hunk_indices: [],
  });

  let rewindReq = $state<{
    txId: string;
    seq: number;
    beforeTarget: boolean;
    impact: RewindImpact;
  } | null>(null);

  $effect(() => {
    if (workspace.transactions.length === 0) {
      selectedTxIdx = null;
      selectedFile = null;
      return;
    }
    if (selectedTxIdx === null || selectedTxIdx >= workspace.transactions.length) {
      selectedTxIdx = 0;
    }
    const tx = workspace.transactions[selectedTxIdx];
    if (tx && (!selectedFile || !tx.files.some((f) => f.rel_path === selectedFile))) {
      selectedFile = tx.files[0]?.rel_path ?? null;
    }
  });

  const activeTx = $derived(
    selectedTxIdx !== null ? workspace.transactions[selectedTxIdx] ?? null : null
  );

  $effect(() => {
    const tx = activeTx;
    const rel = selectedFile;
    const vsDisk = compareVsDisk;
    if (!tx || !rel) return;

    let cancelled = false;
    ipc
      .inspectTxDiff(tx.transaction_id, rel, vsDisk)
      .then((res) => {
        if (!cancelled) {
          txDiff = res;
          hunkCursor = 0;
          scrollToRow = null;
        }
      })
      .catch((e) => {
        if (!cancelled) workspace.pushLog('error', String(e), true);
      });

    return () => {
      cancelled = true;
    };
  });

  async function requestRewind(beforeTarget: boolean) {
    if (!activeTx) return;
    try {
      const impact = await ipc.getRewindImpact(activeTx.transaction_id, beforeTarget);
      rewindReq = {
        txId: activeTx.transaction_id,
        seq: activeTx.sequence_number,
        beforeTarget,
        impact,
      };
    } catch (e) {
      workspace.pushLog('error', String(e), true);
    }
  }

  async function confirmRewind(createSafetyBackup: boolean) {
    if (!rewindReq) return;
    const req = rewindReq;
    rewindReq = null;
    try {
      const [res, snap] = await ipc.executeRewind(req.txId, req.beforeTarget, createSafetyBackup);
      workspace.applySnapshot(snap);
      const snapMsg = res.safety_snapshot_path ? ` (Safety: ${res.safety_snapshot_path})` : '';
      workspace.pushLog(
        'success',
        t('history.rewoundLog', {
          seq: req.seq,
          undone: res.undone_milestones,
          restored: res.restored_files,
          deleted: res.deleted_files,
          safety: snapMsg,
        }),
        true
      );
      await workspace.rescan(true);
    } catch (e) {
      workspace.pushLog('error', String(e), true);
    }
  }

  async function restoreSingleFile(relPath: string, beforeChange: boolean) {
    if (!activeTx) return;
    try {
      const msg = await ipc.restoreTxSingleFile(activeTx.transaction_id, relPath, beforeChange);
      workspace.pushLog('success', msg, true);
      await workspace.rescan(true);
      txDiff = await ipc.inspectTxDiff(activeTx.transaction_id, relPath, compareVsDisk);
    } catch (e) {
      workspace.pushLog('error', String(e), true);
    }
  }

  function jumpHunk(delta: number) {
    const targets =
      diffMode === 'unified'
        ? txDiff.hunk_indices
        : txDiff.sbs.map((r, i) => (r.is_hunk ? i : -1)).filter((i) => i >= 0);
    if (targets.length === 0) return;
    hunkCursor = (hunkCursor + delta + targets.length) % targets.length;
    scrollToRow = targets[hunkCursor];
  }
</script>

{#if workspace.transactions.length === 0}
  <div class="studio-card h-full flex flex-col items-center justify-center gap-3 p-8 text-center">
    <div
      class="w-11 h-11 rounded-xl flex items-center justify-center"
      style="background: var(--teal-bg); color: var(--teal); border: 1px solid var(--teal-border);"
    >
      <History size={20} />
    </div>
    <div class="text-[15px] font-bold tracking-tight">{t('history.emptyTitle')}</div>
    <p class="text-xs max-w-md leading-relaxed" style="color: var(--text-muted);">
      {t('history.emptyDesc')}
    </p>
  </div>
{:else}
  <div
    class="h-full grid gap-2.5 min-h-0 {zenDiff
      ? 'grid-cols-1'
      : 'grid-cols-1 lg:grid-cols-[330px_1fr]'}"
  >
    {#if !zenDiff}
      <TimelineList
        transactions={workspace.transactions}
        selectedIndex={selectedTxIdx}
        onSelectIndex={(idx) => {
          selectedTxIdx = idx;
          selectedFile = workspace.transactions[idx]?.files[0]?.rel_path ?? null;
        }}
        onSaveNote={async (txId, note) => {
          workspace.transactions = await ipc.saveTxNote(txId, note);
          workspace.pushLog('success', t('history.noteUpdatedLog'), true);
        }}
      />
    {/if}

    {#if activeTx}
      <div class="flex flex-col gap-2 min-w-0 min-h-0">
        <div class="studio-card px-3.5 py-2.5 flex flex-wrap items-center justify-between gap-2 shrink-0">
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
            <span
              class="px-2 py-0.5 rounded-md text-xs font-bold tabular-nums shrink-0"
              style="background: var(--accent-bg); color: var(--accent-fg);"
            >
              {t('history.milestoneLabel', { seq: activeTx.sequence_number })}
            </span>
            <span class="text-xs font-medium truncate" style="color: var(--text-secondary);">
              {activeTx.summary} · {t('history.filesCount', { count: activeTx.files.length })}
            </span>
          </div>

          <div class="flex flex-wrap items-center gap-1.5">
            <button
              type="button"
              class="studio-btn-primary text-xs flex items-center gap-1.5"
              onclick={() => requestRewind(false)}
            >
              <RotateCcw size={12} />
              <span>{t('history.keepThrough', { seq: activeTx.sequence_number })}</span>
            </button>
            <button type="button" class="studio-btn text-xs" onclick={() => requestRewind(true)}>
              {t('history.undoIncluding', { seq: activeTx.sequence_number })}
            </button>
          </div>
        </div>

        <div class="studio-card p-2 max-h-36 overflow-y-auto flex flex-col gap-0.5 shrink-0">
          {#each activeTx.files as fe}
            {@const isSel = selectedFile === fe.rel_path}
            <div
              class="px-2 py-1 rounded-md flex items-center justify-between gap-2 text-xs studio-row-hover"
              style="background: {isSel ? 'var(--accent-bg)' : ''}; box-shadow: {isSel
                ? 'inset 2px 0 0 var(--accent)'
                : 'none'};"
            >
              <button
                type="button"
                class="flex items-center gap-2 min-w-0 flex-1 text-left cursor-pointer"
                onclick={() => (selectedFile = fe.rel_path)}
              >
                <span
                  class="px-1.5 py-0 rounded text-[10px] font-bold shrink-0"
                  style={fe.existed_before
                    ? 'background: var(--accent-bg); color: var(--accent-fg);'
                    : 'background: var(--success-bg); color: var(--success);'}
                >
                  {fe.existed_before ? t('history.modified') : t('history.created')}
                </span>
                <span
                  class="px-1.5 py-0 rounded text-[10px] shrink-0"
                  style="background: var(--bg-elevated); color: var(--text-muted);"
                >
                  {fe.operation}
                </span>
                <span class="font-mono font-medium truncate">{fe.rel_path}</span>
              </button>

              <div class="flex items-center gap-1 shrink-0">
                <button
                  type="button"
                  class="studio-btn-ghost text-[11px] py-0.5 px-2"
                  onclick={() => restoreSingleFile(fe.rel_path, true)}
                >
                  {t('history.beforeSeq', { seq: activeTx.sequence_number })}
                </button>
                <button
                  type="button"
                  class="studio-btn-ghost text-[11px] py-0.5 px-2"
                  onclick={() => restoreSingleFile(fe.rel_path, false)}
                >
                  {t('history.afterSeq', { seq: activeTx.sequence_number })}
                </button>
              </div>
            </div>
          {/each}
        </div>

        {#if selectedFile}
          <div class="studio-card px-3.5 py-2 flex flex-wrap items-center justify-between gap-2 text-xs shrink-0">
            <div class="flex items-center gap-2 min-w-0">
              <span class="font-mono font-semibold truncate">{selectedFile}</span>
              <span
                class="px-2 py-0.5 rounded font-mono text-[11px] tabular-nums shrink-0"
                style="background: var(--bg-elevated);"
              >
                <span style="color: var(--success);">+{txDiff.stats.added}</span>
                <span style="color: var(--text-muted);"> / </span>
                <span style="color: var(--danger);">-{txDiff.stats.removed}</span>
              </span>
            </div>

            <div class="flex flex-wrap items-center gap-1.5">
              {#if txDiff.hunk_indices.length > 0}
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
                  style={!compareVsDisk
                    ? 'background: var(--accent); color: var(--accent-contrast); font-weight: 600;'
                    : 'color: var(--text-muted);'}
                  onclick={() => (compareVsDisk = false)}
                >
                  {t('history.beforeAfter', { seq: activeTx.sequence_number })}
                </button>
                <button
                  type="button"
                  class="px-2 py-0.5 rounded cursor-pointer transition-colors"
                  style={compareVsDisk
                    ? 'background: var(--accent); color: var(--accent-contrast); font-weight: 600;'
                    : 'color: var(--text-muted);'}
                  onclick={() => (compareVsDisk = true)}
                >
                  {t('history.vsDisk', { seq: activeTx.sequence_number })}
                </button>
              </div>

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
            </div>
          </div>

          <DiffViewer
            relPath={selectedFile}
            lines={txDiff.lines}
            sbsRows={txDiff.sbs}
            mode={diffMode}
            scrollToIndex={scrollToRow}
          />
        {/if}
      </div>
    {/if}
  </div>

  <RewindConfirmModal
    open={rewindReq !== null}
    seq={rewindReq?.seq ?? 0}
    beforeTarget={rewindReq?.beforeTarget ?? false}
    impact={rewindReq?.impact ?? null}
    onCancel={() => (rewindReq = null)}
    onConfirm={confirmRewind}
  />
{/if}
