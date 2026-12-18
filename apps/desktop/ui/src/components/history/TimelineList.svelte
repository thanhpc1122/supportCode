<script lang="ts">
  import { Pencil, Check, X } from '@lucide/svelte';
  import type { TransactionManifest } from '../../lib/ipc';
  import { t } from '../../lib/i18n.svelte';

  let {
    transactions,
    selectedIndex,
    onSelectIndex,
    onSaveNote,
  }: {
    transactions: TransactionManifest[];
    selectedIndex: number | null;
    onSelectIndex: (idx: number) => void;
    onSaveNote: (txId: string, note: string) => Promise<void>;
  } = $props();

  let editingTxId = $state<string | null>(null);
  let editBuf = $state('');

  function startEdit(tx: TransactionManifest) {
    editingTxId = tx.transaction_id;
    editBuf = tx.note;
  }

  async function saveEdit(txId: string) {
    await onSaveNote(txId, editBuf);
    editingTxId = null;
  }
</script>

<div class="studio-card flex flex-col h-full min-w-0 overflow-hidden">
  <div
    class="px-3 py-2 border-b flex items-center justify-between shrink-0"
    style="border-color: var(--border-soft);"
  >
    <span class="text-xs font-semibold tabular-nums" style="color: var(--text-secondary);">
      {t('history.timelineTitle', { count: transactions.length })}
    </span>
  </div>

  <div class="flex-1 overflow-y-auto p-2 flex flex-col gap-1.5">
    {#each transactions as tx, idx (tx.transaction_id)}
      {@const active = selectedIndex === idx}
      {@const isEditing = editingTxId === tx.transaction_id}
      <div
        role="button"
        tabindex="0"
        class="rounded-lg border p-2.5 flex flex-col gap-1.5 cursor-pointer transition-colors"
        style="background: {active ? 'var(--accent-bg)' : 'var(--bg-canvas)'}; border-color: {active
          ? 'var(--accent)'
          : 'var(--border-soft)'};"
        onclick={() => onSelectIndex(idx)}
        onkeydown={(e) => e.key === 'Enter' && onSelectIndex(idx)}
      >
        <div class="flex items-center justify-between gap-1.5">
          <div class="flex items-center gap-1.5">
            <span
              class="px-1.5 py-0 rounded-md text-[10.5px] font-bold tabular-nums"
              style="background: var(--accent-bg); color: var(--accent-fg);"
            >
              #{tx.sequence_number}
            </span>
            <span
              class="px-1.5 py-0 rounded-full text-[10px] font-semibold"
              style={idx === 0
                ? 'background: var(--success-bg); color: var(--success);'
                : 'background: var(--bg-elevated); color: var(--text-muted);'}
            >
              {idx === 0 ? t('history.latest') : t('history.ago', { count: idx })}
            </span>
          </div>
          <span class="font-mono text-[10.5px] tabular-nums" style="color: var(--text-muted);">
            {tx.timestamp}
          </span>
        </div>

        <div class="text-xs font-semibold">
          {tx.summary} ({t('history.filesCount', { count: tx.files.length })})
        </div>

        {#if isEditing}
          <div
            class="flex items-center gap-1"
            role="presentation"
            onclick={(e) => e.stopPropagation()}
          >
            <input
              class="studio-input flex-1 text-xs py-1"
              placeholder={t('history.notePlaceholder')}
              bind:value={editBuf}
              onkeydown={(e) => {
                if (e.key === 'Enter') saveEdit(tx.transaction_id);
                if (e.key === 'Escape') editingTxId = null;
              }}
            />
            <button
              type="button"
              class="studio-btn-success p-1"
              title={t('history.saveNote')}
              onclick={() => saveEdit(tx.transaction_id)}
            >
              <Check size={12} />
            </button>
            <button
              type="button"
              class="studio-btn-ghost p-1"
              title={t('rewind.cancel')}
              onclick={() => (editingTxId = null)}
            >
              <X size={12} />
            </button>
          </div>
        {:else}
          <div class="flex items-center justify-between gap-2 text-[11.5px]">
            <span
              class="truncate"
              style="color: {tx.note ? 'var(--text-secondary)' : 'var(--text-muted)'};"
            >
              {tx.note || t('history.addNote')}
            </span>
            <button
              type="button"
              class="p-1 rounded studio-row-hover cursor-pointer shrink-0"
              style="color: var(--text-muted);"
              title={t('history.editNote')}
              onclick={(e) => {
                e.stopPropagation();
                startEdit(tx);
              }}
            >
              <Pencil size={11} />
            </button>
          </div>
        {/if}
      </div>
    {/each}
  </div>
</div>
