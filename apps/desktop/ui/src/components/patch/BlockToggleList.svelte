<script lang="ts">
  import { ChevronDown, ChevronRight, ScanSearch } from '@lucide/svelte';
  import { ipc, type FuzzyCandidate, type PatchBlockResult, type PatchStatus } from '../../lib/ipc';
  import { t } from '../../lib/i18n.svelte';

  let {
    itemIdx = -1,
    blocks,
    hasFailure,
    onToggleBlock,
  }: {
    itemIdx?: number;
    blocks: PatchBlockResult[];
    hasFailure: boolean;
    onToggleBlock: (blockArrayIdx: number, enabled: boolean) => void;
  } = $props();

  let expanded = $state(true);
  let inspectedBlock = $state<number | null>(null);
  let loadingInspect = $state(false);
  let candidatesMap = $state<Record<number, FuzzyCandidate[]>>({});

  $effect(() => {
    expanded = hasFailure || blocks.length <= 3;
  });

  $effect(() => {
    itemIdx;
    blocks;
    inspectedBlock = null;
    candidatesMap = {};
  });

  function badgeStyle(status: PatchStatus): string {
    switch (status) {
      case 'PatchExactReady':
        return 'background: var(--success-bg); color: var(--success);';
      case 'AlreadyApplied':
        return 'background: var(--teal-bg); color: var(--teal);';
      case 'ReviewRequired':
      case 'StaleSource':
        return 'background: var(--warning-bg); color: var(--warning);';
      case 'Failed':
      case 'FailedNoFile':
        return 'background: var(--danger-bg); color: var(--danger);';
      default:
        return 'background: var(--accent-bg); color: var(--accent-fg);';
    }
  }

  function badgeLabel(status: PatchStatus): string {
    switch (status) {
      case 'PatchExactReady':
        return t('status.patchOk');
      case 'AlreadyApplied':
        return t('status.synced');
      case 'ReviewRequired':
        return t('status.review');
      case 'StaleSource':
        return t('status.stale');
      case 'FailedNoFile':
        return t('status.missing');
      case 'Failed':
        return t('status.failed');
      default:
        return t('status.full');
    }
  }

  async function toggleInspect(idx: number) {
    if (inspectedBlock === idx) {
      inspectedBlock = null;
      return;
    }
    inspectedBlock = idx;
    if (itemIdx < 0 || candidatesMap[idx]) return;
    loadingInspect = true;
    try {
      const res = await ipc.inspectPatchFailure(itemIdx, idx);
      candidatesMap = { ...candidatesMap, [idx]: res };
    } catch {
      candidatesMap = { ...candidatesMap, [idx]: [] };
    } finally {
      loadingInspect = false;
    }
  }
</script>

{#if blocks.length > 0}
  <div class="mt-2 pt-2 border-t" style="border-color: var(--border-subtle);">
    <button
      type="button"
      class="flex items-center gap-1.5 text-xs font-semibold cursor-pointer"
      style="color: var(--text-primary);"
      onclick={() => (expanded = !expanded)}
    >
      {#if expanded}
        <ChevronDown size={13} />
      {:else}
        <ChevronRight size={13} />
      {/if}
      <span>{t('patch.blocksToggle', { count: blocks.length })}</span>
    </button>

    {#if expanded}
      <div class="mt-2 flex flex-col gap-1 max-h-56 overflow-y-auto pr-1">
        {#each blocks as blk, idx}
          {@const failed = blk.status === 'Failed' || blk.status === 'FailedNoFile'}
          {@const needsInspect = failed || (blk.status === 'ReviewRequired' && !blk.enabled)}
          {@const isInspecting = inspectedBlock === idx}
          <div class="flex flex-col gap-1">
            <div class="flex items-center justify-between gap-2 text-xs py-0.5 px-1.5 rounded studio-row-hover">
              <div class="flex items-center gap-2 min-w-0 flex-1">
                <input
                  type="checkbox"
                  disabled={failed}
                  checked={blk.enabled}
                  onchange={(e) => onToggleBlock(idx, e.currentTarget.checked)}
                />
                <span
                  class="px-1.5 py-0 rounded font-semibold text-[10px] shrink-0"
                  style={badgeStyle(blk.status)}
                >
                  #{blk.block_index} {badgeLabel(blk.status)}
                </span>
                {#if blk.matched_line_start > 0}
                  <span
                    class="font-mono text-[10.5px] shrink-0 tabular-nums"
                    style="color: var(--text-muted);"
                  >
                    L{blk.matched_line_start}-{blk.matched_line_end} · A{blk.algo_used}
                  </span>
                {/if}
                <span
                  class="truncate text-[11.5px]"
                  style="color: var(--text-secondary);"
                  title={blk.detail}
                >
                  {blk.detail}
                </span>
              </div>

              {#if needsInspect && itemIdx >= 0}
                <button
                  type="button"
                  class="studio-btn-ghost text-[10.5px] py-0.5 px-1.5 flex items-center gap-1 shrink-0"
                  style={isInspecting
                    ? 'background: var(--teal-bg); color: var(--teal);'
                    : 'color: var(--text-muted);'}
                  onclick={() => toggleInspect(idx)}
                >
                  <ScanSearch size={11} />
                  <span>{isInspecting ? t('patch.hideMatch') : t('patch.inspectMatch')}</span>
                </button>
              {/if}
            </div>

            {#if isInspecting}
              {@const cands = candidatesMap[idx] ?? []}
              <div
                class="ml-5 rounded-lg border p-2.5 flex flex-col gap-2 text-[11px]"
                style="background: var(--diff-gutter-bg); border-color: var(--teal-border);"
              >
                {#if loadingInspect && !candidatesMap[idx]}
                  <div style="color: var(--text-muted);">{t('patch.loadingMatch')}</div>
                {:else if cands.length === 0}
                  <div style="color: var(--text-muted);">{t('patch.noNearMatch')}</div>
                {:else}
                  {#each cands as cand}
                    <div class="flex flex-col gap-1">
                      <div class="font-semibold flex items-center justify-between" style="color: var(--teal);">
                        <span>
                          {t('patch.nearestTitle', {
                            start: cand.start_line,
                            end: cand.end_line,
                            pct: Math.round(cand.similarity * 100),
                          })}
                        </span>
                      </div>
                      <pre
                        class="font-mono text-[11px] leading-snug overflow-x-auto p-2 rounded border m-0"
                        style="background: var(--bg-canvas); border-color: var(--border-soft); color: var(--text-secondary);"
                      >{cand.context}</pre>
                    </div>
                  {/each}
                {/if}
              </div>
            {/if}
          </div>
        {/each}
      </div>
    {/if}
  </div>
{/if}
