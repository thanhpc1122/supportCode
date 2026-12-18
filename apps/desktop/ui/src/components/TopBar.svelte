<script lang="ts">
  import {
    FolderOpen,
    RefreshCw,
    Sun,
    Moon,
    Sparkles,
    ChevronDown,
    History,
    Layers,
    FileDiff,
    Settings,
    Check,
    Languages,
    Command,
  } from '@lucide/svelte';
  import { workspace } from '../lib/stores/workspace.svelte';
  import { i18n, t } from '../lib/i18n.svelte';
  import { ipc } from '../lib/ipc';

  let {
    onOpenCommandPalette,
  }: {
    onOpenCommandPalette?: () => void;
  } = $props();

  type OpenMenu = 'project' | 'prompt' | 'settings' | null;

  let openMenu = $state<OpenMenu>(null);
  let maxBundleKbDraft = $state(200);

  $effect(() => {
    maxBundleKbDraft = workspace.config.max_bundle_kb;
  });

  const projectName = $derived(
    workspace.projectRoot
      ? workspace.projectRoot.replace(/\\/g, '/').split('/').filter(Boolean).pop() ?? 'Project'
      : t('nav.openProject')
  );

  const stackBadges = $derived.by(() => {
    const list: string[] = [];
    for (const s of workspace.profile.stacks) {
      if (!list.includes(s.label)) list.push(s.label);
      for (const fw of s.frameworks) {
        if (list.length < 3 && !list.includes(fw)) list.push(fw);
      }
      if (list.length >= 3) break;
    }
    if (workspace.profile.is_monorepo && list.length < 3) {
      list.push('Monorepo');
    }
    return list.slice(0, 3);
  });

  const canTreePrompt = $derived(
    Boolean(workspace.projectRoot) &&
      (workspace.budgetStats.fullCount > 0 || workspace.budgetStats.outlineCount > 0)
  );

  function toggleMenu(menu: Exclude<OpenMenu, null>) {
    openMenu = openMenu === menu ? null : menu;
  }

  async function copyPrompt(learningMode: boolean) {
    openMenu = null;
    try {
      const msg = await ipc.copyPromptTemplate(learningMode);
      workspace.pushLog('success', msg, true);
    } catch (e) {
      workspace.pushLog('error', String(e), true);
    }
  }

  async function commitMaxBundleKb() {
    const clamped = Math.max(20, Math.min(5000, Math.round(Number(maxBundleKbDraft) || 200)));
    maxBundleKbDraft = clamped;
    if (clamped !== workspace.config.max_bundle_kb) {
      await workspace.updatePreferences({ maxBundleKb: clamped });
      workspace.pushLog('info', t('app.wwtxtLimitUpdated', { kb: clamped }));
    }
  }
</script>

<svelte:window
  onkeydown={(e) => {
    if (e.key === 'Escape' && openMenu) {
      openMenu = null;
    }
  }}
/>

{#if openMenu}
  <div
    class="fixed inset-0 z-30"
    role="presentation"
    onclick={() => (openMenu = null)}
  ></div>
{/if}

<header
  class="studio-panel border-b h-12 px-3.5 flex items-center justify-between gap-3 select-none shrink-0 relative z-40"
>
  <div class="flex items-center gap-2 min-w-0 flex-1">
    <div class="flex items-center gap-2 shrink-0">
      <svg
        viewBox="0 0 24 24"
        class="w-6 h-6 shrink-0 taiji-badge"
        aria-hidden="true"
      >
        <circle cx="12" cy="12" r="10.5" fill="#0b0b0e" stroke="var(--teal)" stroke-width="1.2" />
        <path
          d="M12 1.5 A10.5 10.5 0 0 1 12 22.5 A5.25 5.25 0 0 1 12 12 A5.25 5.25 0 0 0 12 1.5 Z"
          fill="#f7f7f9"
        />
        <circle cx="12" cy="6.75" r="1.7" fill="#0b0b0e" />
        <circle cx="12" cy="17.25" r="1.7" fill="#f7f7f9" />
      </svg>
      <span class="font-bold text-[13px] tracking-tight hidden sm:inline">SmartPatch</span>
    </div>

    <div class="h-4 w-px mx-0.5 hidden sm:block" style="background: var(--border-soft);"></div>

    <div class="relative min-w-0">
      <button
        type="button"
        class="studio-btn-ghost flex items-center gap-1.5 max-w-52 px-2 py-1"
        style="color: var(--text-primary); border-color: {openMenu === 'project'
          ? 'var(--border-strong)'
          : 'transparent'}; background: {openMenu === 'project' ? 'var(--bg-elevated)' : 'transparent'};"
        onclick={() => toggleMenu('project')}
      >
        <FolderOpen size={13} class="shrink-0" style="color: var(--text-secondary);" />
        <span class="truncate font-semibold text-xs">{projectName}</span>
        <ChevronDown size={12} class="shrink-0" style="color: var(--text-muted);" />
      </button>

      {#if openMenu === 'project'}
        <div class="studio-popover absolute left-0 mt-1.5 w-80 p-1.5 z-50">
          <button
            type="button"
            class="studio-menu-item text-xs font-semibold flex items-center gap-2"
            style="color: var(--text-primary);"
            onclick={async () => {
              openMenu = null;
              await workspace.openProjectDialog();
            }}
          >
            <FolderOpen size={13} />
            <span>{t('nav.openProjectFolder')}</span>
          </button>

          {#if workspace.projectRoot && stackBadges.length > 0}
            <div class="px-2.5 py-1.5 flex flex-wrap items-center gap-1">
              {#each stackBadges as badge}
                <span
                  class="px-1.5 py-0.5 rounded text-[10.5px] font-medium"
                  style="background: var(--bg-elevated); color: var(--text-secondary);"
                >
                  {badge}
                </span>
              {/each}
            </div>
          {/if}

          {#if workspace.config.recent_projects.length > 0}
            <div class="my-1 border-t" style="border-color: var(--border-soft);"></div>
            <div class="px-2.5 py-1 text-[10.5px] font-semibold uppercase tracking-wider" style="color: var(--text-muted);">
              {t('nav.recentProjects')}
            </div>
            <div class="max-h-60 overflow-y-auto flex flex-col gap-0.5">
              {#each workspace.config.recent_projects as recent}
                {@const isCurrent = workspace.projectRoot === recent}
                <button
                  type="button"
                  class="studio-menu-item text-xs"
                  title={recent}
                  onclick={async () => {
                    openMenu = null;
                    await workspace.openProject(recent);
                  }}
                >
                  <div class="flex items-center justify-between gap-2">
                    <span class="font-medium truncate">
                      {recent.replace(/\\/g, '/').split('/').filter(Boolean).pop()}
                    </span>
                    {#if isCurrent}
                      <Check size={12} class="shrink-0" style="color: var(--success);" />
                    {/if}
                  </div>
                  <div class="text-[10.5px] font-mono truncate mt-0.5" style="color: var(--text-muted);">
                    {recent}
                  </div>
                </button>
              {/each}
            </div>
          {/if}
        </div>
      {/if}
    </div>

    {#if workspace.projectRoot}
      <button
        type="button"
        class="hidden md:inline-flex items-center gap-1.5 px-2 py-0.5 rounded-full text-[11px] font-medium cursor-pointer transition-colors"
        style={workspace.staleWarning
          ? 'background: var(--warning-bg); color: var(--warning); border: 1px solid var(--warning-border);'
          : 'background: var(--success-bg); color: var(--success); border: 1px solid var(--success-border);'}
        title={workspace.watcherStatus.message ?? t('nav.watcherTooltip')}
        onclick={() => workspace.rescan(true)}
      >
        <span
          class="w-1.5 h-1.5 rounded-full"
          style="background: {workspace.staleWarning ? 'var(--warning)' : 'var(--success)'};"
        ></span>
        <span>{workspace.staleWarning ? t('nav.diskChanged') : t('nav.synced')}</span>
      </button>

      <span
        class="hidden xl:inline-flex items-center px-2 py-0.5 rounded-full text-[11px] font-medium tabular-nums"
        style="background: var(--bg-elevated); color: var(--text-secondary);"
      >
        M#{workspace.latestSequence}
      </span>
    {/if}
  </div>

  <nav class="studio-segmented shrink-0" aria-label="Workspace workflow">
    <button
      type="button"
      class="flex items-center gap-1.5 px-3 py-1 rounded-md text-xs font-semibold cursor-pointer transition-colors"
      style={workspace.activeTab === 'bundle'
        ? 'background: var(--accent); color: var(--accent-contrast);'
        : 'color: var(--text-muted);'}
      onclick={() => (workspace.activeTab = 'bundle')}
    >
      <Layers size={13} />
      <span>{t('nav.tabBundle')}</span>
      {#if workspace.projectRoot}
        <span
          class="px-1.5 py-0 rounded-full text-[10.5px] tabular-nums"
          style={workspace.activeTab === 'bundle'
            ? 'background: rgba(128,128,128,0.25); color: var(--accent-contrast);'
            : 'background: var(--bg-subtle); color: var(--text-muted);'}
        >
          {workspace.budgetStats.fullCount + workspace.budgetStats.outlineCount}
        </span>
      {/if}
    </button>

    <button
      type="button"
      class="flex items-center gap-1.5 px-3 py-1 rounded-md text-xs font-semibold cursor-pointer transition-colors"
      style={workspace.activeTab === 'patch'
        ? 'background: var(--accent); color: var(--accent-contrast);'
        : 'color: var(--text-muted);'}
      onclick={() => (workspace.activeTab = 'patch')}
    >
      <FileDiff size={13} />
      <span>{t('nav.tabPatch')}</span>
      {#if workspace.restoreItems.length > 0}
        <span
          class="px-1.5 py-0 rounded-full text-[10.5px] tabular-nums"
          style={workspace.failedPatchCount > 0
            ? 'background: var(--danger); color: #ffffff;'
            : workspace.activeTab === 'patch'
              ? 'background: rgba(128,128,128,0.25); color: var(--accent-contrast);'
              : 'background: var(--bg-subtle); color: var(--text-muted);'}
        >
          {workspace.restoreItems.length}
        </span>
      {/if}
    </button>

    <button
      type="button"
      class="flex items-center gap-1.5 px-3 py-1 rounded-md text-xs font-semibold cursor-pointer transition-colors"
      style={workspace.activeTab === 'history'
        ? 'background: var(--accent); color: var(--accent-contrast);'
        : 'color: var(--text-muted);'}
      onclick={() => (workspace.activeTab = 'history')}
    >
      <History size={13} />
      <span>{t('nav.tabHistory')}</span>
      {#if workspace.transactions.length > 0}
        <span
          class="px-1.5 py-0 rounded-full text-[10.5px] tabular-nums"
          style={workspace.activeTab === 'history'
            ? 'background: rgba(128,128,128,0.25); color: var(--accent-contrast);'
            : 'background: var(--bg-subtle); color: var(--text-muted);'}
        >
          {workspace.transactions.length}
        </span>
      {/if}
    </button>
  </nav>

  <div class="flex items-center justify-end gap-1 flex-1">
    {#if onOpenCommandPalette}
      <button
        type="button"
        class="studio-btn-ghost px-2 py-1 text-[11px] hidden lg:flex items-center gap-1.5 border"
        style="border-color: var(--border-soft); background: var(--bg-canvas); color: var(--text-muted);"
        title={t('cmd.openTooltip')}
        onclick={onOpenCommandPalette}
      >
        <Command size={11} />
        <span class="font-mono">Ctrl+K</span>
      </button>
    {/if}

    <div class="relative">
      <button
        type="button"
        class="studio-btn-ghost flex items-center gap-1.5 px-2.5 py-1 text-xs"
        style="color: var(--text-primary); background: {openMenu === 'prompt' ? 'var(--bg-elevated)' : 'transparent'};"
        onclick={() => toggleMenu('prompt')}
      >
        <Sparkles size={13} style="color: var(--teal);" />
        <span class="hidden sm:inline font-medium">{t('nav.promptV4')}</span>
        <ChevronDown size={11} style="color: var(--text-muted);" />
      </button>

      {#if openMenu === 'prompt'}
        <div class="studio-popover absolute right-0 mt-1.5 w-72 p-1.5 z-50">
          <div class="px-2.5 py-1 text-[10.5px] font-semibold uppercase tracking-wider" style="color: var(--text-muted);">
            {t('nav.promptProtocol')}
          </div>
          <button
            type="button"
            class="studio-menu-item text-xs"
            style="background: var(--teal-bg);"
            disabled={!canTreePrompt}
            onclick={() => {
              openMenu = null;
              workspace.requestBundle('tree_prompt', 'allow');
            }}
          >
            <div class="font-semibold" style="color: var(--teal);">{t('nav.promptTree')}</div>
            <div class="text-[11px] mt-0.5" style="color: var(--text-muted);">
              {t('nav.promptTreeDesc')}
            </div>
          </button>
          <button
            type="button"
            class="studio-menu-item text-xs"
            onclick={() => copyPrompt(false)}
          >
            <div class="font-semibold">{t('nav.promptStandard')}</div>
            <div class="text-[11px] mt-0.5" style="color: var(--text-muted);">
              {t('nav.promptStandardDesc')}
            </div>
          </button>
          <button
            type="button"
            class="studio-menu-item text-xs"
            onclick={() => copyPrompt(true)}
          >
            <div class="font-semibold">{t('nav.promptLearning')}</div>
            <div class="text-[11px] mt-0.5" style="color: var(--text-muted);">
              {t('nav.promptLearningDesc')}
            </div>
          </button>
        </div>
      {/if}
    </div>

    <button
      type="button"
      class="studio-btn-ghost px-2 py-1 text-[11px] font-mono font-semibold flex items-center gap-1"
      title={t('nav.switchLanguage')}
      onclick={() => workspace.toggleLocale()}
    >
      <Languages size={13} />
      <span>{i18n.locale.toUpperCase()}</span>
    </button>

    <button
      type="button"
      class="studio-btn-ghost p-1.5"
      title={workspace.config.theme_mode === 'Dark' ? t('nav.themeLight') : t('nav.themeDark')}
      onclick={() => workspace.toggleTheme()}
    >
      {#if workspace.config.theme_mode === 'Dark'}
        <Sun size={14} />
      {:else}
        <Moon size={14} />
      {/if}
    </button>

    <button
      type="button"
      class="studio-btn-ghost p-1.5"
      title={t('nav.rescanTooltip')}
      disabled={!workspace.projectRoot}
      onclick={() => workspace.rescan(true)}
    >
      <RefreshCw size={14} />
    </button>

    <div class="relative">
      <button
        type="button"
        class="studio-btn-ghost p-1.5"
        style={openMenu === 'settings' ? 'background: var(--bg-elevated); color: var(--text-primary);' : ''}
        title={t('nav.settingsTitle')}
        onclick={() => toggleMenu('settings')}
      >
        <Settings size={14} />
      </button>

      {#if openMenu === 'settings'}
        <div class="studio-popover absolute right-0 mt-1.5 w-76 p-3.5 z-50 flex flex-col gap-3 text-xs">
          <div class="flex items-center justify-between">
            <span class="font-semibold">{t('nav.settingsTitle')}</span>
            <span class="font-mono text-[10.5px]" style="color: var(--text-muted);">v2.0</span>
          </div>

          <div class="flex items-center justify-between gap-2">
            <span style="color: var(--text-secondary);">{t('nav.appearance')}</span>
            <div class="studio-segmented text-[11px]">
              <button
                type="button"
                class="px-2 py-0.5 rounded flex items-center gap-1 cursor-pointer"
                style={workspace.config.theme_mode === 'Dark'
                  ? 'background: var(--accent); color: var(--accent-contrast); font-weight: 600;'
                  : 'color: var(--text-muted);'}
                onclick={() => {
                  if (workspace.config.theme_mode !== 'Dark') workspace.toggleTheme();
                }}
              >
                <Moon size={11} />
                <span>{t('nav.themeDark')}</span>
              </button>
              <button
                type="button"
                class="px-2 py-0.5 rounded flex items-center gap-1 cursor-pointer"
                style={workspace.config.theme_mode === 'Light'
                  ? 'background: var(--accent); color: var(--accent-contrast); font-weight: 600;'
                  : 'color: var(--text-muted);'}
                onclick={() => {
                  if (workspace.config.theme_mode !== 'Light') workspace.toggleTheme();
                }}
              >
                <Sun size={11} />
                <span>{t('nav.themeLight')}</span>
              </button>
            </div>
          </div>

          <div class="flex items-center justify-between gap-2">
            <span style="color: var(--text-secondary);">{t('nav.language')}</span>
            <div class="studio-segmented text-[11px]">
              <button
                type="button"
                class="px-2 py-0.5 rounded cursor-pointer"
                style={i18n.locale === 'vi'
                  ? 'background: var(--accent); color: var(--accent-contrast); font-weight: 600;'
                  : 'color: var(--text-muted);'}
                onclick={() => workspace.setLocale('vi')}
              >
                Tiếng Việt
              </button>
              <button
                type="button"
                class="px-2 py-0.5 rounded cursor-pointer"
                style={i18n.locale === 'en'
                  ? 'background: var(--accent); color: var(--accent-contrast); font-weight: 600;'
                  : 'color: var(--text-muted);'}
                onclick={() => workspace.setLocale('en')}
              >
                English
              </button>
            </div>
          </div>

          <div class="border-t" style="border-color: var(--border-soft);"></div>

          <label class="flex items-center justify-between gap-2 cursor-pointer">
            <span style="color: var(--text-secondary);">{t('nav.includeHandoff')}</span>
            <input
              type="checkbox"
              checked={workspace.config.include_handoff}
              onchange={(e) =>
                workspace.updatePreferences({ includeHandoff: e.currentTarget.checked })}
            />
          </label>

          <label class="flex items-center justify-between gap-2 cursor-pointer">
            <span style="color: var(--text-secondary);">{t('nav.autoSkeletonOver85')}</span>
            <input
              type="checkbox"
              checked={workspace.config.auto_skeleton_enabled}
              onchange={(e) => workspace.toggleAutoSkeleton(e.currentTarget.checked)}
            />
          </label>

          <div class="flex items-center justify-between gap-2">
            <span style="color: var(--text-secondary);">{t('nav.wwtxtSplitLimit')}</span>
            <input
              type="number"
              min="20"
              max="5000"
              class="studio-input w-20 py-0.5 text-right font-mono text-xs"
              bind:value={maxBundleKbDraft}
              onblur={commitMaxBundleKb}
              onkeydown={(e) => e.key === 'Enter' && commitMaxBundleKb()}
            />
          </div>
        </div>
      {/if}
    </div>
  </div>
</header>
