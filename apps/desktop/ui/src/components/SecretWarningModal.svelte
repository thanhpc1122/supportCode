<script lang="ts">
  import { ShieldAlert, X } from '@lucide/svelte';
  import { workspace } from '../lib/stores/workspace.svelte';
  import { t } from '../lib/i18n.svelte';

  function close() {
    workspace.pendingSecretFindings = [];
    workspace.pendingBundleTarget = null;
  }

  async function proceed(action: 'redact' | 'deselect' | 'allow') {
    const target = workspace.pendingBundleTarget;
    if (!target) return;
    await workspace.requestBundle(target, action);
  }
</script>

<svelte:window
  onkeydown={(e) => {
    if (
      e.key === 'Escape' &&
      workspace.pendingSecretFindings.length > 0 &&
      workspace.pendingBundleTarget
    ) {
      close();
    }
  }}
/>

{#if workspace.pendingSecretFindings.length > 0 && workspace.pendingBundleTarget}
  <div class="studio-backdrop fixed inset-0 z-50 flex items-center justify-center p-4">
    <div class="studio-modal w-full max-w-2xl p-5 flex flex-col gap-4">
      <div class="flex items-start justify-between gap-3">
        <div class="flex items-center gap-3">
          <div
            class="w-9 h-9 rounded-lg flex items-center justify-center shrink-0"
            style="background: var(--danger-bg); color: var(--danger); border: 1px solid var(--danger-border);"
          >
            <ShieldAlert size={18} />
          </div>
          <div>
            <h2 class="text-sm font-bold">{t('secrets.title')}</h2>
            <p class="text-xs mt-0.5" style="color: var(--text-muted);">
              {t('secrets.subtitle', { count: workspace.pendingSecretFindings.length })}
            </p>
          </div>
        </div>
        <button type="button" class="studio-btn-ghost p-1" onclick={close} title={t('patch.close')}>
          <X size={15} />
        </button>
      </div>

      <div
        class="max-h-64 overflow-y-auto rounded-lg border divide-y"
        style="border-color: var(--border-soft); background: var(--bg-canvas);"
      >
        {#each workspace.pendingSecretFindings as f}
          <div
            class="px-3 py-2 flex items-center justify-between gap-3 text-xs"
            style="border-color: var(--border-subtle);"
          >
            <div class="min-w-0">
              <div class="font-mono font-semibold truncate">{f.rel_path}:{f.line}</div>
              <div class="text-[11px] mt-0.5" style="color: var(--text-muted);">
                {f.description} ({f.rule_id})
                {#if f.entropy}
                  {t('secrets.entropy', { value: f.entropy })}
                {/if}
              </div>
            </div>
            <span
              class="px-2 py-0.5 rounded font-mono text-[11px] shrink-0"
              style="background: var(--danger-bg); color: var(--danger);"
            >
              {f.masked_preview}
            </span>
          </div>
        {/each}
      </div>

      <div class="flex flex-wrap items-center justify-end gap-2 pt-1">
        <button type="button" class="studio-btn-ghost" onclick={close}>{t('secrets.cancel')}</button>
        <button type="button" class="studio-btn" onclick={() => proceed('allow')}>
          {t('secrets.allow')}
        </button>
        <button type="button" class="studio-btn" onclick={() => proceed('deselect')}>
          {t('secrets.deselect')}
        </button>
        <button type="button" class="studio-btn-primary" onclick={() => proceed('redact')}>
          {t('secrets.redact')}
        </button>
      </div>
    </div>
  </div>
{/if}
