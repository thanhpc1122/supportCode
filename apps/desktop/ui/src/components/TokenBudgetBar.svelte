<script lang="ts">
  import {
    Wand2,
    Copy,
    FolderOutput,
    FileOutput,
    GitFork,
    Sparkles,
    FileInput,
    ChevronDown,
    Image,
    FileCode2,
  } from '@lucide/svelte';
  import { workspace, formatBytes, formatTokens } from '../lib/stores/workspace.svelte';
  import { i18n, t } from '../lib/i18n.svelte';

  let {
    onOpenPathPaste,
  }: {
    onOpenPathPaste: () => void;
  } = $props();

  let showTreeMenu = $state(false);

  const budgets = [
    { label: '32K', value: 32_000 },
    { label: '128K', value: 128_000 },
    { label: '200K', value: 200_000 },
    { label: '1M', value: 1_000_000 },
  ];

  const stats = $derived(workspace.budgetStats);
  const visualCount = $derived(workspace.selectedVisualImages.length);
  const isImageMode = $derived(workspace.bundleViewMode === 'images');
  const canExport = $derived(stats.fullCount > 0 || stats.outlineCount > 0);
  const canExportWwtxt = $derived(canExport || visualCount > 0);
  const totalBytes = $derived(stats.fullBytes + stats.outlineEstimatedBytes);
  const pctUsed = $derived(Math.round(stats.ratio * 100));
  const isCritical = $derived(stats.ratio >= 0.95);
</script>

<svelte:window
  onkeydown={(e) => {
    if (e.key === 'Escape' && showTreeMenu) showTreeMenu = false;
  }}
/>

{#if showTreeMenu}
  <div
    class="fixed inset-0 z-30"
    role="presentation"
    onclick={() => (showTreeMenu = false)}
  ></div>
{/if}

<div class="studio-card px-3.5 py-2.5 flex flex-wrap items-center justify-between gap-3 shrink-0">
  <div class="flex flex-wrap items-center gap-4 min-w-0">
    <div class="studio-segmented text-xs">
      <button
        type="button"
        class="px-2.5 py-1 rounded cursor-pointer transition-colors flex items-center gap-1.5"
        style={!isImageMode
          ? 'background: var(--accent); color: var(--accent-contrast); font-weight: 600;'
          : 'color: var(--text-muted);'}
        onclick={() => (workspace.bundleViewMode = 'code')}
      >
        <FileCode2 size={13} />
        <span>{i18n.locale === 'vi' ? 'Mã nguồn' : 'Code'}</span>
      </button>
      <button
        type="button"
        class="px-2.5 py-1 rounded cursor-pointer transition-colors flex items-center gap-1.5"
        style={isImageMode
          ? 'background: var(--teal); color: var(--teal-contrast); font-weight: 600;'
          : 'color: var(--text-muted);'}
        onclick={() => {
          workspace.bundleViewMode = 'images';
          workspace.loadImageFolders();
        }}
      >
        <Image size={13} />
        <span class="tabular-nums">
          {i18n.locale === 'vi' ? 'Gom ảnh PDF' : 'Visual PDF'}
          {#if visualCount > 0}
            · {visualCount}
          {/if}
        </span>
      </button>
    </div>

    <div class="flex flex-col gap-1 min-w-52">
      <div class="flex items-center justify-between gap-3 text-[11.5px]">
        <div class="flex items-center gap-2.5 tabular-nums">
          <span class="flex items-center gap-1.5 font-medium" style="color: var(--text-primary);">
            <span class="w-2 h-2 rounded-full" style="background: var(--accent);"></span>
            <span>{t('budget.full')}</span>
            <span class="font-mono text-[11px]" style="color: var(--text-secondary);">
              {stats.fullCount} · {formatTokens(stats.fullTokens)}
            </span>
          </span>

          {#if stats.outlineCount > 0}
            <span class="flex items-center gap-1.5 font-medium" style="color: var(--teal);">
              <span class="w-2 h-2 rounded-full" style="background: var(--teal);"></span>
              <span>{t('budget.outline')}</span>
              <span class="font-mono text-[11px]">
                {stats.outlineCount} · {formatTokens(stats.outlineTokens)}
              </span>
            </span>
          {/if}
        </div>

        <div class="flex items-center gap-2 font-mono text-[11px] tabular-nums">
          <span style="color: var(--text-muted);">{formatBytes(totalBytes)}</span>
          <span
            class="font-semibold"
            style="color: {isCritical
              ? 'var(--danger)'
              : stats.exceedsWarn
                ? 'var(--warning)'
                : 'var(--text-secondary)'};"
          >
            {pctUsed}%
          </span>
        </div>
      </div>

      <div
        class="w-full h-1.5 rounded-full overflow-hidden flex"
        style="background: var(--bg-elevated);"
        title={t('budget.barTooltip')}
      >
        <div
          class="h-full transition-all duration-200"
          style="width: {(stats.fullRatio * 100).toFixed(1)}%; background: {isCritical
            ? 'var(--danger)'
            : stats.exceedsWarn
              ? 'var(--warning)'
              : 'var(--accent)'};"
        ></div>
        <div
          class="h-full transition-all duration-200"
          style="width: {(stats.outlineRatio * 100).toFixed(1)}%; background: var(--teal);"
        ></div>
      </div>
    </div>

    {#if !isImageMode}
      <div class="flex items-center gap-2">
        <select
          class="studio-input py-1 px-2 text-xs font-medium tabular-nums"
          aria-label="Context token budget"
          value={workspace.config.context_budget_tokens}
          onchange={(e) => workspace.setContextBudget(Number(e.currentTarget.value))}
        >
          {#each budgets as b}
            <option value={b.value}>{b.label} {t('budget.ctxSuffix')}</option>
          {/each}
        </select>

        <label
          class="flex items-center gap-1.5 text-xs cursor-pointer select-none px-2 py-1 rounded-md studio-row-hover"
          style="color: var(--text-secondary);"
          title={t('budget.autoSkeletonTooltip')}
        >
          <input
            type="checkbox"
            checked={workspace.config.auto_skeleton_enabled}
            onchange={(e) => workspace.toggleAutoSkeleton(e.currentTarget.checked)}
          />
          <span>{t('budget.autoSkeleton')}</span>
        </label>

        {#if stats.exceedsWarn}
          <button
            type="button"
            class="studio-btn flex items-center gap-1 text-xs py-1"
            style="background: var(--warning-bg); color: var(--warning); border-color: var(--warning-border);"
            onclick={() => workspace.triggerAutoSkeleton()}
          >
            <Wand2 size={12} />
            <span>{t('budget.fitUnder85')}</span>
          </button>
        {/if}
      </div>
    {/if}
  </div>

  <div class="flex flex-wrap items-center gap-2">
    {#if !isImageMode}
      <div class="relative z-40">
        <button
          type="button"
          class="studio-btn flex items-center gap-1.5"
          disabled={!canExport}
          onclick={() => (showTreeMenu = !showTreeMenu)}
        >
          <GitFork size={13} />
          <span>{t('budget.tree')}</span>
          <ChevronDown size={11} style="color: var(--text-muted);" />
        </button>

        {#if showTreeMenu}
          <div class="studio-popover absolute right-0 mt-1.5 w-60 p-1.5 z-50">
            <button
              type="button"
              class="studio-menu-item text-xs flex items-start gap-2"
              style="background: var(--teal-bg);"
              disabled={!canExport}
              onclick={() => {
                showTreeMenu = false;
                workspace.requestBundle('tree_prompt', 'allow');
              }}
            >
              <Sparkles size={13} class="mt-0.5 shrink-0" style="color: var(--teal);" />
              <div>
                <div class="font-semibold" style="color: var(--teal);">{t('budget.copyTreePrompt')}</div>
                <div class="text-[11px]" style="color: var(--text-muted);">
                  {t('budget.copyTreePromptDesc')}
                </div>
              </div>
            </button>
            <button
              type="button"
              class="studio-menu-item text-xs flex items-start gap-2"
              disabled={stats.fullCount === 0}
              onclick={() => {
                showTreeMenu = false;
                workspace.requestBundle('tree', 'allow');
              }}
            >
              <GitFork size={13} class="mt-0.5 shrink-0" style="color: var(--text-muted);" />
              <div>
                <div class="font-semibold">{t('budget.copyTree')}</div>
                <div class="text-[11px]" style="color: var(--text-muted);">
                  {t('budget.copyTreeDesc')}
                </div>
              </div>
            </button>
          </div>
        {/if}
      </div>
    {/if}

    <button
      type="button"
      class="studio-btn-accent-soft flex items-center gap-1.5"
      title={isImageMode
        ? i18n.locale === 'vi'
          ? 'Dán đường dẫn ảnh, thư mục hoặc glob (vd: runs/classify/animals_yolov8n/*.png)'
          : 'Paste image paths, folders, or globs'
        : t('budget.pastePathsTooltip')}
      onclick={onOpenPathPaste}
    >
      <FileInput size={13} />
      <span>
        {isImageMode
          ? i18n.locale === 'vi'
            ? 'Dán Path (Ảnh)'
            : 'Paste Paths (Images)'
          : t('budget.pastePaths')}
      </span>
    </button>

    {#if isImageMode}
      <button
        type="button"
        class="studio-btn-primary flex items-center gap-1.5"
        disabled={visualCount === 0}
        onclick={() => workspace.requestBundle('visual_pdf', 'allow')}
      >
        <FileOutput size={13} />
        <span>{i18n.locale === 'vi' ? 'Xuất PDF' : 'Export PDF'}</span>
      </button>
    {:else}
      <button
        type="button"
        class="studio-btn-success flex items-center gap-1.5"
        disabled={!canExport}
        onclick={() => workspace.requestBundle('clipboard', 'block')}
      >
        <Copy size={13} />
        <span>{t('budget.copyBundle')}</span>
      </button>

      <button
        type="button"
        class="studio-btn-primary flex items-center gap-1.5"
        disabled={!canExportWwtxt}
        onclick={() => workspace.requestBundle('wwtxt', 'block')}
      >
        <FolderOutput size={13} />
        <span>{t('budget.exportWwtxt')}</span>
      </button>
    {/if}
  </div>
</div>
