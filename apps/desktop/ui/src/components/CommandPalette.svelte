<script lang="ts">
  import { fade, scale } from 'svelte/transition';
  import {
    Search,
    Layers,
    FileDiff,
    History,
    Copy,
    FolderOutput,
    ClipboardPaste,
    RefreshCw,
    Sun,
    Moon,
    Languages,
    FolderOpen,
    Sparkles,
    GitBranch,
    FileCode2,
    X,
  } from '@lucide/svelte';
  import { ipc } from '../lib/ipc';
  import { workspace } from '../lib/stores/workspace.svelte';
  import { i18n, t } from '../lib/i18n.svelte';

  let {
    open = $bindable(false),
    onPasteNew,
  }: {
    open: boolean;
    onPasteNew?: () => void;
  } = $props();

  type PaletteItem = {
    id: string;
    group: 'actions' | 'nav' | 'files' | 'projects';
    label: string;
    hint?: string;
    badge?: string;
    badgeStyle?: string;
    icon: string;
    run: () => void | Promise<void>;
  };

  let query = $state('');
  let cursor = $state(0);
  let inputEl = $state<HTMLInputElement | null>(null);

  $effect(() => {
    if (open) {
      query = '';
      cursor = 0;
      setTimeout(() => inputEl?.focus(), 10);
    }
  });

  const allItems = $derived.by<PaletteItem[]>(() => {
    const items: PaletteItem[] = [];
    const hasProj = Boolean(workspace.projectRoot);
    const hasSel =
      workspace.budgetStats.fullCount > 0 || workspace.budgetStats.outlineCount > 0;

    if (hasProj) {
      items.push(
        {
          id: 'nav-bundle',
          group: 'nav',
          label: t('nav.tabBundle'),
          icon: 'layers',
          run: () => {
            workspace.activeTab = 'bundle';
          },
        },
        {
          id: 'nav-patch',
          group: 'nav',
          label: t('nav.tabPatch'),
          icon: 'diff',
          run: () => {
            workspace.activeTab = 'patch';
          },
        },
        {
          id: 'nav-history',
          group: 'nav',
          label: t('nav.tabHistory'),
          icon: 'history',
          run: () => {
            workspace.activeTab = 'history';
          },
        }
      );

      if (hasSel) {
        items.push(
          {
            id: 'act-copy-bundle',
            group: 'actions',
            label: t('budget.copyBundle'),
            icon: 'copy',
            run: () => workspace.requestBundle('clipboard', 'block'),
          },
          {
            id: 'act-export-wwtxt',
            group: 'actions',
            label: t('budget.exportWwtxt'),
            icon: 'export',
            run: () => workspace.requestBundle('wwtxt', 'block'),
          },
          {
            id: 'act-tree-prompt',
            group: 'actions',
            label: t('budget.copyTreePrompt'),
            icon: 'sparkles',
            run: () => workspace.requestBundle('tree_prompt', 'allow'),
          }
        );
      }

      items.push(
        {
          id: 'act-paste-new',
          group: 'actions',
          label: t('patch.pasteNew'),
          hint: 'Ctrl+Shift+V',
          icon: 'paste',
          run: () => {
            workspace.activeTab = 'patch';
            setTimeout(() => onPasteNew?.(), 0);
          },
        },
        {
          id: 'act-git-modified',
          group: 'actions',
          label: t('tree.selectGitModified'),
          icon: 'git',
          run: async () => {
            try {
              const modified = await ipc.getGitModifiedFiles();
              if (modified.length === 0) {
                workspace.pushLog('info', t('tree.gitNoneLog'), true);
                return;
              }
              const set = new Set(modified.map((p) => p.toLowerCase()));
              const updates: [string, boolean, boolean][] = workspace.files.map((f) => [
                f.rel_path,
                set.has(f.rel_path.toLowerCase()),
                false,
              ]);
              const snap = await ipc.updateFileModes(updates);
              workspace.applySnapshot(snap);
              workspace.activeTab = 'bundle';
              workspace.pushLog(
                'success',
                t('tree.gitModifiedLog', { count: modified.length }),
                true
              );
            } catch (e) {
              workspace.pushLog('error', String(e), true);
            }
          },
        },
        {
          id: 'act-suggest-outlines',
          group: 'actions',
          label: t('cmd.suggestOutlines'),
          icon: 'sparkles',
          run: async () => {
            try {
              const res = await ipc.suggestRelatedOutlines();
              if (res.length === 0) {
                workspace.pushLog('info', t('tree.suggestNoneLog'), true);
                return;
              }
              const updates: [string, boolean, boolean][] = res.map((r) => [
                r.rel_path,
                false,
                true,
              ]);
              const snap = await ipc.updateFileModes(updates);
              workspace.applySnapshot(snap);
              workspace.activeTab = 'bundle';
              workspace.pushLog('success', t('tree.suggestAddedLog', { count: res.length }), true);
            } catch (e) {
              workspace.pushLog('error', String(e), true);
            }
          },
        },
        {
          id: 'act-rescan',
          group: 'actions',
          label: t('cmd.rescan'),
          hint: 'F5',
          icon: 'rescan',
          run: () => workspace.rescan(true),
        }
      );
    }

    items.push(
      {
        id: 'act-open-folder',
        group: 'actions',
        label: t('cmd.openFolder'),
        icon: 'folder',
        run: () => workspace.openProjectDialog(),
      },
      {
        id: 'act-toggle-theme',
        group: 'actions',
        label: t('cmd.toggleTheme'),
        icon: workspace.config.theme_mode === 'Dark' ? 'sun' : 'moon',
        run: () => workspace.toggleTheme(),
      },
      {
        id: 'act-toggle-lang',
        group: 'actions',
        label: t('cmd.toggleLang'),
        hint: i18n.locale.toUpperCase(),
        icon: 'lang',
        run: () => workspace.toggleLocale(),
      }
    );

    for (const recent of workspace.config.recent_projects) {
      const name = recent.replace(/\\/g, '/').split('/').filter(Boolean).pop() ?? recent;
      items.push({
        id: `proj-${recent}`,
        group: 'projects',
        label: name,
        hint: recent,
        icon: 'folder',
        run: () => workspace.openProject(recent),
      });
    }

    return items;
  });

  const filteredItems = $derived.by<PaletteItem[]>(() => {
    const kw = query.trim().toLowerCase();
    const base = kw
      ? allItems.filter(
          (item) =>
            item.label.toLowerCase().includes(kw) ||
            (item.hint && item.hint.toLowerCase().includes(kw))
        )
      : allItems;

    const fileMatches: PaletteItem[] = [];
    if (kw.length >= 2 && workspace.files.length > 0) {
      for (const f of workspace.files) {
        if (!f.rel_path.toLowerCase().includes(kw)) continue;
        const mode = f.selected ? 'full' : f.outline_selected ? 'outline' : 'off';
        fileMatches.push({
          id: `file-${f.rel_path}`,
          group: 'files',
          label: f.rel_path,
          badge:
            mode === 'full'
              ? t('tree.modeFull')
              : mode === 'outline'
                ? t('tree.modeOutline')
                : t('tree.modeOff'),
          badgeStyle:
            mode === 'full'
              ? 'background: var(--accent); color: var(--accent-contrast);'
              : mode === 'outline'
                ? 'background: var(--teal); color: var(--teal-contrast);'
                : 'background: var(--bg-elevated); color: var(--text-muted);',
          icon: 'file',
          run: async () => {
            const nextFull = mode === 'off';
            const nextOut = mode === 'full' && f.outline_supported;
            const snap = await ipc.updateFileModes([[f.rel_path, nextFull, nextOut]]);
            workspace.applySnapshot(snap);
          },
        });
        if (fileMatches.length >= 8) break;
      }
    }

    return [...base, ...fileMatches];
  });

  $effect(() => {
    if (cursor >= filteredItems.length) {
      cursor = Math.max(0, filteredItems.length - 1);
    }
  });

  async function executeItem(item: PaletteItem) {
    const keepOpen = item.group === 'files';
    if (!keepOpen) open = false;
    await item.run();
  }

  function handleKeydown(e: KeyboardEvent) {
    if (!open) return;
    if (e.key === 'Escape') {
      e.preventDefault();
      open = false;
      return;
    }
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      if (filteredItems.length > 0) cursor = (cursor + 1) % filteredItems.length;
      return;
    }
    if (e.key === 'ArrowUp') {
      e.preventDefault();
      if (filteredItems.length > 0) {
        cursor = (cursor - 1 + filteredItems.length) % filteredItems.length;
      }
      return;
    }
    if (e.key === 'Enter' && filteredItems[cursor]) {
      e.preventDefault();
      executeItem(filteredItems[cursor]);
    }
  }
</script>

<svelte:window onkeydown={handleKeydown} />

{#if open}
  <div
    transition:fade={{ duration: 100 }}
    class="studio-backdrop fixed inset-0 z-50 flex items-start justify-center pt-[12vh] px-4"
    role="presentation"
    onclick={() => (open = false)}
  >
    <div
      transition:scale={{ start: 0.98, duration: 120 }}
      class="studio-modal w-full max-w-xl overflow-hidden flex flex-col"
      role="dialog"
      tabindex="-1"
      onclick={(e) => e.stopPropagation()}
      onkeydown={(e) => e.stopPropagation()}
    >
      <div
        class="px-3.5 py-2.5 border-b flex items-center gap-2.5"
        style="border-color: var(--border-soft);"
      >
        <Search size={15} style="color: var(--teal);" />
        <input
          bind:this={inputEl}
          class="flex-1 bg-transparent border-0 outline-none text-[13px]"
          style="color: var(--text-primary);"
          placeholder={t('cmd.placeholder')}
          bind:value={query}
        />
        <button type="button" class="studio-btn-ghost p-1" onclick={() => (open = false)}>
          <X size={14} />
        </button>
      </div>

      <div class="max-h-80 overflow-y-auto p-1.5 flex flex-col gap-0.5">
        {#if filteredItems.length === 0}
          <div class="py-8 text-center text-xs" style="color: var(--text-muted);">
            {t('cmd.noResults')}
          </div>
        {:else}
          {#each filteredItems as item, idx (item.id)}
            {@const isSelected = idx === cursor}
            <button
              type="button"
              class="w-full text-left px-2.5 py-2 rounded-lg flex items-center justify-between gap-2.5 text-xs cursor-pointer transition-colors"
              style={isSelected
                ? 'background: var(--accent-bg); color: var(--text-primary);'
                : 'color: var(--text-secondary);'}
              onmouseenter={() => (cursor = idx)}
              onclick={() => executeItem(item)}
            >
              <div class="flex items-center gap-2.5 min-w-0">
                <span class="shrink-0" style="color: {isSelected ? 'var(--teal)' : 'var(--text-muted)'};">
                  {#if item.icon === 'layers'}
                    <Layers size={13} />
                  {:else if item.icon === 'diff'}
                    <FileDiff size={13} />
                  {:else if item.icon === 'history'}
                    <History size={13} />
                  {:else if item.icon === 'copy'}
                    <Copy size={13} />
                  {:else if item.icon === 'export'}
                    <FolderOutput size={13} />
                  {:else if item.icon === 'paste'}
                    <ClipboardPaste size={13} />
                  {:else if item.icon === 'rescan'}
                    <RefreshCw size={13} />
                  {:else if item.icon === 'sun'}
                    <Sun size={13} />
                  {:else if item.icon === 'moon'}
                    <Moon size={13} />
                  {:else if item.icon === 'lang'}
                    <Languages size={13} />
                  {:else if item.icon === 'sparkles'}
                    <Sparkles size={13} />
                  {:else if item.icon === 'git'}
                    <GitBranch size={13} />
                  {:else if item.icon === 'file'}
                    <FileCode2 size={13} />
                  {:else}
                    <FolderOpen size={13} />
                  {/if}
                </span>
                <span class="truncate {item.group === 'files' ? 'font-mono text-[11.5px]' : 'font-medium'}">
                  {item.label}
                </span>
              </div>

              <div class="flex items-center gap-2 shrink-0">
                {#if item.badge}
                  <span
                    class="px-1.5 py-0.5 rounded text-[10px] font-semibold"
                    style={item.badgeStyle}
                  >
                    {item.badge}
                  </span>
                {:else if item.hint}
                  <span
                    class="text-[10.5px] font-mono max-w-44 truncate"
                    style="color: var(--text-muted);"
                  >
                    {item.hint}
                  </span>
                {/if}
              </div>
            </button>
          {/each}
        {/if}
      </div>

      <div
        class="px-3.5 py-1.5 border-t text-[10.5px] flex items-center justify-between"
        style="border-color: var(--border-soft); color: var(--text-muted); background: var(--bg-panel);"
      >
        <span>{t('cmd.hint')}</span>
        <span class="font-mono">Ctrl+K</span>
      </div>
    </div>
  </div>
{/if}
