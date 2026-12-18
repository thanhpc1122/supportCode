<script lang="ts">
  import { fade, scale } from 'svelte/transition';
  import { AlertTriangle, RotateCcw, X } from '@lucide/svelte';
  import type { RewindImpact } from '../../lib/ipc';
  import { t } from '../../lib/i18n.svelte';

  let {
    open,
    seq,
    beforeTarget,
    impact,
    onCancel,
    onConfirm,
  }: {
    open: boolean;
    seq: number;
    beforeTarget: boolean;
    impact: RewindImpact | null;
    onCancel: () => void;
    onConfirm: (createSafetyBackup: boolean) => void;
  } = $props();

  let createSafetyBackup = $state(true);
</script>

<svelte:window
  onkeydown={(e) => {
    if (e.key === 'Escape' && open) onCancel();
  }}
/>

{#if open && impact}
  <div
    transition:fade={{ duration: 120 }}
    class="studio-backdrop fixed inset-0 z-50 flex items-center justify-center p-4"
  >
    <div
      transition:scale={{ start: 0.98, duration: 140 }}
      class="studio-modal w-full max-w-xl p-5 flex flex-col gap-4"
    >
      <div class="flex items-start justify-between gap-3">
        <div class="flex items-center gap-3">
          <div
            class="w-9 h-9 rounded-lg flex items-center justify-center shrink-0"
            style="background: var(--danger-bg); color: var(--danger); border: 1px solid var(--danger-border);"
          >
            <RotateCcw size={17} />
          </div>
          <div>
            <h2 class="text-sm font-bold">{t('rewind.title')}</h2>
            <p class="text-xs mt-0.5" style="color: var(--text-muted);">
              {#if beforeTarget}
                {t('rewind.descBefore', { seq })}
              {:else}
                {t('rewind.descAfter', { seq })}
              {/if}
            </p>
          </div>
        </div>
        <button type="button" class="studio-btn-ghost p-1" onclick={onCancel} title={t('patch.close')}>
          <X size={15} />
        </button>
      </div>

      <div class="grid grid-cols-3 gap-2 text-center tabular-nums">
        <div
          class="rounded-lg border p-2"
          style="background: var(--warning-bg); border-color: var(--warning-border);"
        >
          <div class="text-base font-bold" style="color: var(--warning);">
            {impact.affected_milestones}
          </div>
          <div class="text-[10.5px]" style="color: var(--text-secondary);">
            {t('rewind.milestonesUndone')}
          </div>
        </div>
        <div
          class="rounded-lg border p-2"
          style="background: var(--accent-bg); border-color: var(--accent-border);"
        >
          <div class="text-base font-bold" style="color: var(--accent-fg);">
            {impact.files_to_restore.length}
          </div>
          <div class="text-[10.5px]" style="color: var(--text-secondary);">
            {t('rewind.filesRestored')}
          </div>
        </div>
        <div
          class="rounded-lg border p-2"
          style="background: var(--danger-bg); border-color: var(--danger-border);"
        >
          <div class="text-base font-bold" style="color: var(--danger);">
            {impact.files_to_delete.length}
          </div>
          <div class="text-[10.5px]" style="color: var(--text-secondary);">
            {t('rewind.filesDeleted')}
          </div>
        </div>
      </div>

      {#if impact.externally_modified.length > 0}
        <div
          class="rounded-lg border p-3 text-xs flex flex-col gap-1"
          style="background: var(--danger-bg); border-color: var(--danger-border);"
        >
          <div class="font-bold flex items-center gap-1.5" style="color: var(--danger);">
            <AlertTriangle size={14} />
            <span>{t('rewind.externalWarning', { count: impact.externally_modified.length })}</span>
          </div>
          {#each impact.externally_modified as rel}
            <div class="font-mono text-[11px]">{rel}</div>
          {/each}
        </div>
      {/if}

      <div
        class="max-h-44 overflow-y-auto rounded-lg border p-2.5 font-mono text-[11.5px] flex flex-col gap-1"
        style="background: var(--bg-canvas); border-color: var(--border-soft);"
      >
        {#each impact.files_to_restore as rel}
          <div style="color: var(--text-secondary);">{t('rewind.restorePrefix')} {rel}</div>
        {/each}
        {#each impact.files_to_delete as rel}
          <div style="color: var(--danger);">{t('rewind.deletePrefix')} {rel}</div>
        {/each}
      </div>

      <label class="flex items-center gap-2 text-xs cursor-pointer" style="color: var(--text-secondary);">
        <input type="checkbox" bind:checked={createSafetyBackup} />
        <span>{t('rewind.safetyCheckbox')}</span>
      </label>

      <div class="flex justify-end gap-2 pt-1">
        <button type="button" class="studio-btn-ghost" onclick={onCancel}>
          {t('rewind.cancel')}
        </button>
        <button
          type="button"
          class="studio-btn-danger"
          onclick={() => onConfirm(createSafetyBackup)}
        >
          {t('rewind.confirm')}
        </button>
      </div>
    </div>
  </div>
{/if}
