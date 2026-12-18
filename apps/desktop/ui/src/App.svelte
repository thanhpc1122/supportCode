<script lang="ts">
  import { onMount } from 'svelte';
  import { X, Terminal, ChevronUp, ChevronDown, Trash2 } from '@lucide/svelte';
  import { ipc } from './lib/ipc';
  import { t } from './lib/i18n.svelte';
  import { workspace, type LogLevel } from './lib/stores/workspace.svelte';
  import TopBar from './components/TopBar.svelte';
  import WelcomeDashboard from './components/WelcomeDashboard.svelte';
  import SecretWarningModal from './components/SecretWarningModal.svelte';
  import BundleTab from './components/bundle/BundleTab.svelte';
  import PatchTab from './components/patch/PatchTab.svelte';
  import HistoryTab from './components/history/HistoryTab.svelte';
  import CommandPalette from './components/CommandPalette.svelte';

  let patchTabRef = $state<ReturnType<typeof PatchTab> | null>(null);
  let showCommandPalette = $state(false);

  const latestLog = $derived(
    workspace.logs.length > 0 ? workspace.logs[workspace.logs.length - 1] : null
  );

  function levelColor(level: LogLevel): string {
    switch (level) {
      case 'success':
        return 'var(--success)';
      case 'warning':
        return 'var(--warning)';
      case 'error':
        return 'var(--danger)';
      default:
        return 'var(--accent-fg)';
    }
  }

  function levelBg(level: LogLevel): string {
    switch (level) {
      case 'success':
        return 'var(--success-bg)';
      case 'warning':
        return 'var(--warning-bg)';
      case 'error':
        return 'var(--danger-bg)';
      default:
        return 'var(--accent-bg)';
    }
  }

  function levelLabel(level: LogLevel): string {
    switch (level) {
      case 'success':
        return t('log.success');
      case 'warning':
        return t('log.warning');
      case 'error':
        return t('log.error');
      default:
        return t('log.info');
    }
  }

  onMount(() => {
    workspace.init();

    const unlisteners: (() => void)[] = [];

    ipc
      .onStaleDetected(async ({ stale_paths }) => {
        workspace.staleWarning = true;
        const snap = await ipc.getWorkspaceSnapshot();
        workspace.applySnapshot(snap);
        workspace.pushLog(
          'warning',
          t('app.staleDetected', { paths: stale_paths.join(', ') }),
          true
        );
      })
      .then((u) => unlisteners.push(u));

    ipc
      .onTreeUpdated(({ rescan_required }) => {
        if (rescan_required) {
          workspace.rescan(true);
        }
      })
      .then((u) => unlisteners.push(u));

    ipc
      .onOpenProjectRequest((path) => {
        workspace.openProject(path);
      })
      .then((u) => unlisteners.push(u));

    const handleFocus = () => {
      if (workspace.projectRoot && workspace.watcherStatus.degraded) {
        workspace.rescan(true);
      }
    };

    const handleKeydown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        showCommandPalette = !showCommandPalette;
        return;
      }
      if (!workspace.projectRoot) return;
      const target = e.target as HTMLElement | null;
      const inEditable =
        target?.tagName === 'INPUT' ||
        target?.tagName === 'TEXTAREA' ||
        target?.isContentEditable;

      if (e.key === 'F5') {
        e.preventDefault();
        workspace.rescan(true);
        return;
      }
      if (e.ctrlKey && e.shiftKey && e.key.toLowerCase() === 'v') {
        e.preventDefault();
        workspace.activeTab = 'patch';
        setTimeout(() => patchTabRef?.pasteNew(), 0);
        return;
      }
      if (e.ctrlKey && e.shiftKey && e.key.toLowerCase() === 'a') {
        e.preventDefault();
        workspace.activeTab = 'patch';
        setTimeout(() => patchTabRef?.appendBlock(), 0);
        return;
      }
      if (
        !inEditable &&
        e.ctrlKey &&
        !e.shiftKey &&
        e.key.toLowerCase() === 'v' &&
        workspace.activeTab === 'patch'
      ) {
        e.preventDefault();
        if (workspace.pastedBlocks.length === 0) {
          patchTabRef?.pasteNew();
        } else {
          patchTabRef?.appendBlock();
        }
      }
    };

    window.addEventListener('focus', handleFocus);
    window.addEventListener('keydown', handleKeydown);

    return () => {
      window.removeEventListener('focus', handleFocus);
      window.removeEventListener('keydown', handleKeydown);
      for (const u of unlisteners) u();
    };
  });
</script>

<div class="h-full flex flex-col overflow-hidden">
  <TopBar onOpenCommandPalette={() => (showCommandPalette = true)} />

  <main class="flex-1 min-h-0 p-3 overflow-hidden">
    {#if !workspace.projectRoot}
      <WelcomeDashboard />
    {:else if workspace.activeTab === 'bundle'}
      <BundleTab />
    {:else if workspace.activeTab === 'patch'}
      <PatchTab bind:this={patchTabRef} />
    {:else}
      <HistoryTab />
    {/if}
  </main>

  <footer class="studio-panel border-t shrink-0 flex flex-col">
    {#if workspace.showActivityDrawer}
      <div
        class="h-44 px-3.5 py-2 border-b flex flex-col gap-1.5"
        style="border-color: var(--border-soft); background: var(--diff-gutter-bg);"
      >
        <div class="flex items-center justify-between text-[11.5px]">
          <div class="flex items-center gap-2">
            <Terminal size={12} style="color: var(--text-primary);" />
            <span class="font-semibold" style="color: var(--text-secondary);">
              {t('app.activityLog')}
            </span>
            <span
              class="px-1.5 py-0 rounded-full text-[10.5px] tabular-nums"
              style="background: var(--bg-elevated); color: var(--text-muted);"
            >
              {workspace.logs.length}
            </span>
          </div>
          <div class="flex items-center gap-1.5">
            <button
              type="button"
              class="studio-btn-ghost text-[11px] py-0.5 px-2 flex items-center gap-1"
              disabled={workspace.logs.length === 0}
              onclick={() => (workspace.logs = [])}
            >
              <Trash2 size={11} />
              <span>{t('app.clear')}</span>
            </button>
            <button
              type="button"
              class="studio-btn-ghost text-[11px] py-0.5 px-2 flex items-center gap-1"
              onclick={() => (workspace.showActivityDrawer = false)}
            >
              <ChevronDown size={12} />
              <span>{t('app.collapse')}</span>
            </button>
          </div>
        </div>

        <div class="flex-1 overflow-y-auto font-mono text-[11.5px] flex flex-col gap-1 pr-1">
          {#if workspace.logs.length === 0}
            <div class="my-auto text-center font-sans text-xs" style="color: var(--text-muted);">
              {t('app.noActivity')}
            </div>
          {:else}
            {#each workspace.logs as entry (entry.id)}
              <div class="flex items-baseline gap-2 leading-snug">
                <span class="shrink-0 tabular-nums text-[10.5px]" style="color: var(--text-muted);">
                  {entry.timestamp}
                </span>
                <span
                  class="px-1.5 py-0 rounded text-[9.5px] font-bold uppercase shrink-0"
                  style="background: {levelBg(entry.level)}; color: {levelColor(entry.level)};"
                >
                  {levelLabel(entry.level)}
                </span>
                <span class="break-words" style="color: var(--text-secondary);">
                  {entry.message}
                </span>
              </div>
            {/each}
          {/if}
        </div>
      </div>
    {/if}

    <div class="h-7 px-3.5 flex items-center justify-between gap-3 text-[11.5px] select-none">
      <button
        type="button"
        class="flex items-center gap-2 min-w-0 flex-1 text-left cursor-pointer"
        onclick={() => (workspace.showActivityDrawer = !workspace.showActivityDrawer)}
        title={t('app.toggleActivity')}
      >
        <span
          class="w-1.5 h-1.5 rounded-full shrink-0"
          style="background: {workspace.busyLabel
            ? 'var(--warning)'
            : latestLog
              ? levelColor(latestLog.level)
              : 'var(--text-muted)'};"
        ></span>

        {#if workspace.busyLabel}
          <span class="truncate font-medium" style="color: var(--warning);">
            {workspace.busyLabel}
          </span>
        {:else if latestLog}
          <span class="font-mono text-[10.5px] shrink-0 tabular-nums" style="color: var(--text-muted);">
            {latestLog.timestamp}
          </span>
          <span class="truncate" style="color: var(--text-secondary);">
            {latestLog.message}
          </span>
        {:else}
          <span class="truncate" style="color: var(--text-muted);">
            {t('app.ready')}
          </span>
        {/if}
      </button>

      <div class="flex items-center gap-3 shrink-0">
        {#if workspace.projectRoot}
          <span class="hidden sm:inline font-mono text-[10.5px]" style="color: var(--text-muted);">
            {workspace.watcherStatus.active
              ? t('app.watcherDirs', { count: workspace.watcherStatus.watched_dirs })
              : workspace.watcherStatus.degraded
                ? t('app.watcherFocus')
                : t('app.watcherIdle')}
          </span>
        {/if}

        <button
          type="button"
          class="flex items-center gap-1.5 px-2 py-0.5 rounded-md cursor-pointer studio-row-hover"
          style="color: {workspace.showActivityDrawer ? 'var(--text-primary)' : 'var(--text-muted)'};"
          onclick={() => (workspace.showActivityDrawer = !workspace.showActivityDrawer)}
        >
          <Terminal size={11} />
          <span class="font-medium">{t('app.activity')}</span>
          <span class="font-mono text-[10.5px] tabular-nums">({workspace.logs.length})</span>
          {#if workspace.showActivityDrawer}
            <ChevronDown size={11} />
          {:else}
            <ChevronUp size={11} />
          {/if}
        </button>
      </div>
    </div>
  </footer>

  <SecretWarningModal />

  <CommandPalette
    bind:open={showCommandPalette}
    onPasteNew={() => patchTabRef?.pasteNew()}
  />

  {#if workspace.toasts.length > 0}
    <div class="fixed bottom-10 right-4 z-50 flex flex-col gap-2 max-w-md">
      {#each workspace.toasts as toast (toast.id)}
        <div
          class="studio-popover px-3 py-2.5 flex items-center gap-2.5 text-xs"
          style="border-color: {levelColor(toast.level)};"
        >
          <span
            class="px-1.5 py-0.5 rounded font-bold text-[10px] uppercase shrink-0"
            style="background: {levelBg(toast.level)}; color: {levelColor(toast.level)};"
          >
            {levelLabel(toast.level)}
          </span>
          <span class="flex-1 leading-snug">{toast.message}</span>
          {#if toast.actionLabel && toast.onAction}
            <button
              type="button"
              class="studio-btn text-[11px] py-0.5 px-2 shrink-0"
              onclick={() => {
                toast.onAction?.();
                workspace.dismissToast(toast.id);
              }}
            >
              {toast.actionLabel}
            </button>
          {/if}
          <button
            type="button"
            class="cursor-pointer p-0.5 rounded shrink-0 studio-row-hover"
            style="color: var(--text-muted);"
            onclick={() => workspace.dismissToast(toast.id)}
          >
            <X size={12} />
          </button>
        </div>
      {/each}
    </div>
  {/if}
</div>
