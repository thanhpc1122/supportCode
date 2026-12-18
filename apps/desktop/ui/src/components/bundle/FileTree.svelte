<script lang="ts">
  import { createVirtualizer } from '@tanstack/svelte-virtual';
  import { get } from 'svelte/store';
  import {
    Search,
    ChevronRight,
    ChevronDown,
    Folder,
    FolderOpen,
    SlidersHorizontal,
    Bookmark,
    ListFilter,
    X,
    Trash2,
    FileCode2,
    ChevronsDown,
    ChevronsUp,
    Zap,
    GitBranch,
    History,
    ArrowLeftRight,
  } from '@lucide/svelte';
  import { ipc, type FileEntry } from '../../lib/ipc';
  import { workspace, formatBytes } from '../../lib/stores/workspace.svelte';
  import { t } from '../../lib/i18n.svelte';

  type SortMode = 'path' | 'size' | 'selected';
  type OpenPopover = 'ext' | 'preset' | 'rules' | 'quick' | null;

  type RowItem =
    | {
        kind: 'dir';
        key: string;
        dirPath: string;
        name: string;
        depth: number;
        guides: boolean[];
        isLast: boolean;
        hasVisibleChildren: boolean;
        selectedCount: number;
        outlineCount: number;
        outlineableCount: number;
        totalCount: number;
        bytes: number;
        allOutline: boolean;
        expanded: boolean;
      }
    | {
        kind: 'file';
        key: string;
        depth: number;
        guides: boolean[];
        isLast: boolean;
        file: FileEntry;
      };

  let {
    previewPath,
    onSelectPreview,
  }: {
    previewPath: string | null;
    onSelectPreview: (file: FileEntry) => void;
  } = $props();

  let search = $state('');
  let onlySelected = $state(false);
  let sortMode = $state<SortMode>('path');
  let treeView = $state(true);
  let collapsedDirs = $state<Set<string>>(new Set());

  let openPopover = $state<OpenPopover>(null);
  let presetName = $state('');
  let excludedFoldersText = $state('');
  let extraExtText = $state('');

  let scrollEl = $state<HTMLDivElement | null>(null);

  $effect(() => {
    excludedFoldersText = workspace.rules.excluded_folders.join('\n');
    extraExtText = workspace.rules.extra_extensions.join(', ');
  });

  const filteredFiles = $derived.by(() => {
    const kw = search.trim().toLowerCase();
    const list = workspace.files.filter((f) => {
      if (onlySelected && !f.selected && !f.outline_selected) return false;
      if (kw && !f.rel_path.toLowerCase().includes(kw)) return false;
      return true;
    });

    if (sortMode === 'size') {
      return [...list].sort((a, b) => b.size - a.size || a.rel_path.localeCompare(b.rel_path));
    }
    if (sortMode === 'selected') {
      return [...list].sort(
        (a, b) =>
          Number(b.selected) - Number(a.selected) ||
          Number(b.outline_selected) - Number(a.outline_selected) ||
          a.rel_path.localeCompare(b.rel_path)
      );
    }
    return list;
  });

  const presetCount = $derived(Object.keys(workspace.rules.presets).length);
  const maxFileSize = $derived(
    workspace.files.reduce((max, f) => (f.size > max ? f.size : max), 1)
  );
  const hasSubdirs = $derived(filteredFiles.some((f) => f.rel_path.includes('/')));

  interface TempNode {
    dirs: Map<string, TempNode>;
    files: FileEntry[];
  }

  function collectStats(node: TempNode): {
    sel: number;
    out: number;
    outlineable: number;
    tot: number;
    bytes: number;
  } {
    let sel = 0;
    let out = 0;
    let outlineable = 0;
    let tot = 0;
    let bytes = 0;
    for (const f of node.files) {
      tot += 1;
      bytes += f.size;
      if (f.outline_supported) outlineable += 1;
      if (f.selected) sel += 1;
      else if (f.outline_selected && f.outline_supported) out += 1;
    }
    for (const child of node.dirs.values()) {
      const cs = collectStats(child);
      sel += cs.sel;
      out += cs.out;
      outlineable += cs.outlineable;
      tot += cs.tot;
      bytes += cs.bytes;
    }
    return { sel, out, outlineable, tot, bytes };
  }

  const visibleRows = $derived.by<RowItem[]>(() => {
    if (!treeView) {
      return filteredFiles.map((file) => ({
        kind: 'file',
        key: `f:${file.rel_path}`,
        depth: 0,
        guides: [],
        isLast: false,
        file,
      }));
    }

    const root: TempNode = { dirs: new Map(), files: [] };
    for (const f of filteredFiles) {
      const parts = f.rel_path.split('/');
      let cur = root;
      for (let i = 0; i < parts.length - 1; i++) {
        const seg = parts[i];
        let next = cur.dirs.get(seg);
        if (!next) {
          next = { dirs: new Map(), files: [] };
          cur.dirs.set(seg, next);
        }
        cur = next;
      }
      cur.files.push(f);
    }

    const rows: RowItem[] = [];
    const flatten = (node: TempNode, prefix: string, depth: number, ancestorGuides: boolean[]) => {
      const sortedDirs = [...node.dirs.entries()].sort((a, b) =>
        a[0].toLowerCase().localeCompare(b[0].toLowerCase())
      );
      const totalChildren = sortedDirs.length + node.files.length;
      let childIdx = 0;

      for (const [name, child] of sortedDirs) {
        const isLast = childIdx === totalChildren - 1;
        childIdx += 1;
        const fullDir = prefix ? `${prefix}/${name}` : name;
        const expanded = !collapsedDirs.has(fullDir);
        const hasChildren = child.dirs.size > 0 || child.files.length > 0;
        const st = collectStats(child);
        rows.push({
          kind: 'dir',
          key: `d:${fullDir}`,
          dirPath: fullDir,
          name,
          depth,
          guides: ancestorGuides,
          isLast,
          hasVisibleChildren: expanded && hasChildren,
          selectedCount: st.sel,
          outlineCount: st.out,
          outlineableCount: st.outlineable,
          totalCount: st.tot,
          bytes: st.bytes,
          allOutline: st.outlineable > 0 && st.out === st.outlineable,
          expanded,
        });
        if (expanded && hasChildren) {
          const nextGuides = depth === 0 ? [] : [...ancestorGuides, !isLast];
          flatten(child, fullDir, depth + 1, nextGuides);
        }
      }

      for (const f of node.files) {
        const isLast = childIdx === totalChildren - 1;
        childIdx += 1;
        rows.push({
          kind: 'file',
          key: `f:${f.rel_path}`,
          depth,
          guides: ancestorGuides,
          isLast,
          file: f,
        });
      }
    };

    flatten(root, '', 0, []);
    return rows;
  });

  const virtualizer = createVirtualizer<HTMLDivElement, HTMLDivElement>({
    count: 0,
    getScrollElement: () => scrollEl,
    estimateSize: () => 32,
    overscan: 16,
  });

  $effect.pre(() => {
    const rows = visibleRows;
    const count = rows.length;
    const el = scrollEl;
    const v = get(virtualizer);
    v.setOptions({
      count,
      getScrollElement: () => el,
      estimateSize: () => 32,
      overscan: 16,
    });
    v.measure();
  });

  function togglePopover(target: Exclude<OpenPopover, null>) {
    openPopover = openPopover === target ? null : target;
  }

  async function setFileMode(relPath: string, mode: 'full' | 'outline' | 'off') {
    const snap = await ipc.updateFileModes([[relPath, mode === 'full', mode === 'outline']]);
    workspace.applySnapshot(snap);
  }

  async function toggleFolderSelection(dirPath: string, selectAll: boolean) {
    const prefix = `${dirPath.toLowerCase()}/`;
    const updates: [string, boolean, boolean][] = [];
    for (const f of workspace.files) {
      if (f.rel_path.toLowerCase().startsWith(prefix)) {
        updates.push([f.rel_path, selectAll, false]);
      }
    }
    if (updates.length === 0) return;
    const snap = await ipc.updateFileModes(updates);
    workspace.applySnapshot(snap);
  }

  async function toggleFolderOutline(dirPath: string, enableOutline: boolean) {
    const prefix = `${dirPath.toLowerCase()}/`;
    const updates: [string, boolean, boolean][] = [];
    for (const f of workspace.files) {
      if (f.outline_supported && f.rel_path.toLowerCase().startsWith(prefix)) {
        updates.push([f.rel_path, false, enableOutline]);
      }
    }
    if (updates.length === 0) return;
    const snap = await ipc.updateFileModes(updates);
    workspace.applySnapshot(snap);
  }

  async function selectGitModified() {
    openPopover = null;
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
      workspace.pushLog('success', t('tree.gitModifiedLog', { count: modified.length }), true);
    } catch (e) {
      workspace.pushLog('error', String(e), true);
    }
  }

  async function selectLatestMilestoneFiles() {
    openPopover = null;
    const latest = workspace.transactions[0];
    if (!latest) return;
    const set = new Set(latest.files.map((f) => f.rel_path.toLowerCase()));
    let hit = 0;
    const updates: [string, boolean, boolean][] = workspace.files.map((f) => {
      const match = set.has(f.rel_path.toLowerCase());
      if (match) hit += 1;
      return [f.rel_path, match, false];
    });
    const snap = await ipc.updateFileModes(updates);
    workspace.applySnapshot(snap);
    workspace.pushLog(
      'success',
      t('tree.milestoneSelectedLog', { count: hit, seq: latest.sequence_number }),
      true
    );
  }

  async function invertVisibleSelection() {
    openPopover = null;
    const updates: [string, boolean, boolean][] = filteredFiles.map((f) => [
      f.rel_path,
      !f.selected,
      false,
    ]);
    const snap = await ipc.updateFileModes(updates);
    workspace.applySnapshot(snap);
  }

  async function selectAllVisible(selected: boolean) {
    const updates: [string, boolean, boolean][] = filteredFiles.map((f) => [
      f.rel_path,
      selected,
      false,
    ]);
    const snap = await ipc.updateFileModes(updates);
    workspace.applySnapshot(snap);
  }

  function toggleDir(dirPath: string, e?: MouseEvent) {
    e?.stopPropagation();
    const next = new Set(collapsedDirs);
    if (next.has(dirPath)) next.delete(dirPath);
    else next.add(dirPath);
    collapsedDirs = next;
  }

  function collapseAll(collapse: boolean) {
    if (!collapse) {
      collapsedDirs = new Set();
      return;
    }
    const next = new Set<string>();
    for (const f of filteredFiles) {
      const parts = f.rel_path.split('/');
      let acc = '';
      for (let i = 0; i < parts.length - 1; i++) {
        acc = acc ? `${acc}/${parts[i]}` : parts[i];
        next.add(acc);
      }
    }
    collapsedDirs = next;
  }

  async function toggleExtension(ext: string, enable: boolean) {
    const updates: [string, boolean, boolean][] = workspace.files
      .filter((f) => f.extension === ext)
      .map((f) => [f.rel_path, enable, false]);
    const snap = await ipc.updateFileModes(updates);
    workspace.applySnapshot(snap);

    const disabled = new Set(workspace.rules.disabled_extensions);
    if (enable) disabled.delete(ext);
    else disabled.add(ext);
    const nextRules = {
      ...workspace.rules,
      disabled_extensions: [...disabled].sort(),
    };
    const snap2 = await ipc.saveProjectRules(nextRules);
    workspace.applySnapshot(snap2);
  }

  async function savePreset() {
    const name = presetName.trim();
    if (!name) return;
    const selectedPaths = workspace.files.filter((f) => f.selected).map((f) => f.rel_path);
    const nextRules = {
      ...workspace.rules,
      presets: { ...workspace.rules.presets, [name]: selectedPaths },
    };
    const snap = await ipc.saveProjectRules(nextRules);
    workspace.applySnapshot(snap);
    presetName = '';
    workspace.pushLog(
      'success',
      t('tree.savedPresetLog', { name, count: selectedPaths.length }),
      true
    );
  }

  async function applyPreset(name: string) {
    const paths = workspace.rules.presets[name];
    if (!paths) return;
    const set = new Set(paths.map((p) => p.toLowerCase()));
    const updates: [string, boolean, boolean][] = workspace.files.map((f) => [
      f.rel_path,
      set.has(f.rel_path.toLowerCase()),
      false,
    ]);
    const snap = await ipc.updateFileModes(updates);
    workspace.applySnapshot(snap);
    openPopover = null;
    workspace.pushLog('success', t('tree.appliedPresetLog', { name }), true);
  }

  async function deletePreset(name: string) {
    const nextPresets = { ...workspace.rules.presets };
    delete nextPresets[name];
    const snap = await ipc.saveProjectRules({ ...workspace.rules, presets: nextPresets });
    workspace.applySnapshot(snap);
  }

  async function saveRulesAndRescan() {
    const nextRules = {
      ...workspace.rules,
      excluded_folders: excludedFoldersText
        .split('\n')
        .map((s) => s.trim())
        .filter(Boolean),
      extra_extensions: extraExtText
        .split(/[,;\s]+/)
        .map((s) => s.trim())
        .filter(Boolean),
    };
    const snap = await ipc.saveProjectRules(nextRules);
    workspace.applySnapshot(snap);
    openPopover = null;
    await workspace.rescan(true);
  }
</script>

<svelte:window
  onkeydown={(e) => {
    if (e.key === 'Escape' && openPopover) openPopover = null;
  }}
/>

{#if openPopover}
  <div
    class="fixed inset-0 z-20"
    role="presentation"
    onclick={() => (openPopover = null)}
  ></div>
{/if}

<div class="studio-card flex flex-col h-full min-w-0 overflow-hidden">
  <div
    class="px-3 py-2 border-b flex flex-wrap items-center justify-between gap-2 shrink-0 relative z-30"
    style="border-color: var(--border-soft);"
  >
    <div class="flex flex-wrap items-center gap-1.5 min-w-0 flex-1">
      <div class="studio-input flex items-center gap-1.5 flex-1 min-w-44 max-w-64 py-1 px-2.5">
        <Search size={13} class="shrink-0 pointer-events-none" style="color: var(--text-muted);" />
        <input
          spellcheck="false"
          class="flex-1 min-w-0 bg-transparent border-0 outline-none text-xs"
          style="color: var(--text-primary);"
          placeholder={t('tree.filterPlaceholder', {
            shown: filteredFiles.length,
            total: workspace.files.length,
          })}
          bind:value={search}
        />
        {#if search}
          <button
            type="button"
            class="shrink-0 cursor-pointer p-0.5 rounded"
            style="color: var(--text-muted);"
            onclick={() => (search = '')}
            title={t('tree.clearFilter')}
          >
            <X size={12} />
          </button>
        {/if}
      </div>

      <button
        type="button"
        class="px-2.5 py-1 rounded-md text-xs font-medium cursor-pointer border transition-colors"
        style={onlySelected
          ? 'background: var(--accent); color: var(--accent-contrast); border-color: var(--accent);'
          : 'background: var(--bg-canvas); color: var(--text-muted); border-color: var(--border-soft);'}
        onclick={() => (onlySelected = !onlySelected)}
        title={t('tree.activeOnlyTooltip')}
      >
        {t('tree.activeOnly')}
      </button>

      <select
        class="studio-input py-1 px-2 text-xs"
        aria-label="Sort files"
        bind:value={sortMode}
      >
        <option value="path">{t('tree.sortPath')}</option>
        <option value="size">{t('tree.sortSize')}</option>
        <option value="selected">{t('tree.sortSelected')}</option>
      </select>

      <div class="studio-segmented text-[11.5px]">
        <button
          type="button"
          class="px-2 py-0.5 rounded cursor-pointer transition-colors"
          style={treeView
            ? 'background: var(--accent); color: var(--accent-contrast); font-weight: 600;'
            : 'color: var(--text-muted);'}
          onclick={() => (treeView = true)}
        >
          {t('tree.viewTree')}
        </button>
        <button
          type="button"
          class="px-2 py-0.5 rounded cursor-pointer transition-colors"
          style={!treeView
            ? 'background: var(--accent); color: var(--accent-contrast); font-weight: 600;'
            : 'color: var(--text-muted);'}
          onclick={() => (treeView = false)}
        >
          {t('tree.viewFlat')}
        </button>
      </div>

      <div
        class="inline-flex items-center rounded-lg border overflow-hidden text-[11.5px]"
        style="border-color: var(--border-soft); background: var(--bg-canvas);"
      >
        <button
          type="button"
          class="px-2 py-1 cursor-pointer studio-row-hover font-medium"
          style="color: var(--text-secondary);"
          onclick={() => selectAllVisible(true)}
          title={t('tree.allTooltip')}
        >
          {t('tree.all')}
        </button>
        <div class="w-px h-3.5" style="background: var(--border-soft);"></div>
        <button
          type="button"
          class="px-2 py-1 cursor-pointer studio-row-hover font-medium"
          style="color: var(--text-secondary);"
          onclick={() => selectAllVisible(false)}
          title={t('tree.noneTooltip')}
        >
          {t('tree.none')}
        </button>
      </div>

      <div class="relative">
        <button
          type="button"
          class="studio-btn-ghost text-[11.5px] py-1 px-2 flex items-center gap-1 border"
          style="border-color: {openPopover === 'quick'
            ? 'var(--border-strong)'
            : 'var(--border-soft)'}; background: {openPopover === 'quick'
            ? 'var(--bg-elevated)'
            : 'var(--bg-canvas)'}; color: var(--text-secondary);"
          onclick={() => togglePopover('quick')}
        >
          <Zap size={12} style="color: var(--teal);" />
          <span>{t('tree.quickSelect')}</span>
        </button>

        {#if openPopover === 'quick'}
          <div class="studio-popover absolute left-0 mt-1.5 w-64 p-1.5 z-50 flex flex-col gap-0.5">
            <button
              type="button"
              class="studio-menu-item text-xs flex items-start gap-2"
              onclick={selectGitModified}
            >
              <GitBranch size={13} class="mt-0.5 shrink-0" style="color: var(--teal);" />
              <div>
                <div class="font-semibold">{t('tree.selectGitModified')}</div>
                <div class="text-[11px]" style="color: var(--text-muted);">
                  {t('tree.selectGitDesc')}
                </div>
              </div>
            </button>
            {#if workspace.transactions.length > 0}
              <button
                type="button"
                class="studio-menu-item text-xs flex items-start gap-2"
                onclick={selectLatestMilestoneFiles}
              >
                <History size={13} class="mt-0.5 shrink-0" style="color: var(--text-secondary);" />
                <div>
                  <div class="font-semibold">
                    {t('tree.selectLatestMilestone', {
                      seq: workspace.transactions[0].sequence_number,
                    })}
                  </div>
                  <div class="text-[11px]" style="color: var(--text-muted);">
                    {t('tree.selectLatestDesc')}
                  </div>
                </div>
              </button>
            {/if}
            <div class="my-0.5 border-t" style="border-color: var(--border-soft);"></div>
            <button
              type="button"
              class="studio-menu-item text-xs flex items-center gap-2"
              onclick={invertVisibleSelection}
            >
              <ArrowLeftRight size={13} class="shrink-0" style="color: var(--text-muted);" />
              <span class="font-medium">{t('tree.invertSelection')}</span>
            </button>
          </div>
        {/if}
      </div>

      {#if treeView}
        <div
          class="inline-flex items-center rounded-lg border overflow-hidden"
          style="border-color: var(--border-soft); background: var(--bg-canvas);"
        >
          <button
            type="button"
            class="p-1.5 cursor-pointer studio-row-hover disabled:opacity-35 disabled:cursor-not-allowed"
            style="color: var(--text-secondary);"
            disabled={!hasSubdirs}
            title={t('tree.expandAll')}
            onclick={() => collapseAll(false)}
          >
            <ChevronsDown size={13} />
          </button>
          <div class="w-px h-3.5" style="background: var(--border-soft);"></div>
          <button
            type="button"
            class="p-1.5 cursor-pointer studio-row-hover disabled:opacity-35 disabled:cursor-not-allowed"
            style="color: var(--text-secondary);"
            disabled={!hasSubdirs}
            title={t('tree.collapseAll')}
            onclick={() => collapseAll(true)}
          >
            <ChevronsUp size={13} />
          </button>
        </div>
      {/if}
    </div>

    <div
      class="flex items-center gap-0.5 p-0.5 rounded-lg border shrink-0"
      style="background: var(--bg-canvas); border-color: var(--border-soft);"
    >
      <div class="relative">
        <button
          type="button"
          class="studio-btn-ghost text-[11.5px] py-1 px-2 flex items-center gap-1"
          style={openPopover === 'ext'
            ? 'background: var(--bg-elevated); color: var(--text-primary);'
            : ''}
          onclick={() => togglePopover('ext')}
        >
          <ListFilter size={12} />
          <span>{t('tree.extensions')}</span>
        </button>

        {#if openPopover === 'ext'}
          <div class="studio-popover absolute right-0 mt-2 w-76 p-3 z-50 flex flex-col gap-2">
            <div class="flex items-center justify-between">
              <span class="text-xs font-semibold">{t('tree.toggleExtensions')}</span>
              <button
                type="button"
                class="cursor-pointer p-0.5"
                style="color: var(--text-muted);"
                onclick={() => (openPopover = null)}
              >
                <X size={13} />
              </button>
            </div>
            <div class="max-h-60 overflow-y-auto flex flex-wrap gap-1.5">
              {#each workspace.extCounts as [ext, count, active]}
                <label
                  class="px-2 py-1 rounded-md border text-[11px] flex items-center gap-1.5 cursor-pointer transition-colors"
                  style="border-color: {active
                    ? 'var(--accent-border)'
                    : 'var(--border-soft)'}; background: {active
                    ? 'var(--accent-bg)'
                    : 'var(--bg-canvas)'};"
                >
                  <input
                    type="checkbox"
                    checked={active}
                    onchange={(e) => toggleExtension(ext, e.currentTarget.checked)}
                  />
                  <span class="font-mono font-medium">{ext}</span>
                  <span class="tabular-nums" style="color: var(--text-muted);">({count})</span>
                </label>
              {/each}
            </div>
          </div>
        {/if}
      </div>

      <div class="relative">
        <button
          type="button"
          class="studio-btn-ghost text-[11.5px] py-1 px-2 flex items-center gap-1"
          style={openPopover === 'preset'
            ? 'background: var(--bg-elevated); color: var(--text-primary);'
            : ''}
          onclick={() => togglePopover('preset')}
        >
          <Bookmark size={12} />
          <span>{t('tree.presets')}</span>
          {#if presetCount > 0}
            <span class="font-mono text-[10.5px] tabular-nums" style="color: var(--text-muted);">
              ({presetCount})
            </span>
          {/if}
        </button>

        {#if openPopover === 'preset'}
          <div class="studio-popover absolute right-0 mt-2 w-76 p-3 z-50 flex flex-col gap-2.5">
            <div class="flex items-center justify-between">
              <span class="text-xs font-semibold">{t('tree.selectionPresets')}</span>
              <button
                type="button"
                class="cursor-pointer p-0.5"
                style="color: var(--text-muted);"
                onclick={() => (openPopover = null)}
              >
                <X size={13} />
              </button>
            </div>
            <div class="flex gap-1.5">
              <input
                class="studio-input flex-1 text-xs py-1"
                placeholder={t('tree.savePresetPlaceholder')}
                bind:value={presetName}
                onkeydown={(e) => e.key === 'Enter' && savePreset()}
              />
              <button type="button" class="studio-btn-primary text-xs py-1" onclick={savePreset}>
                {t('tree.save')}
              </button>
            </div>
            {#if presetCount === 0}
              <div class="text-[11.5px] py-2 text-center" style="color: var(--text-muted);">
                {t('tree.noPresets')}
              </div>
            {:else}
              <div class="flex flex-col gap-1 max-h-52 overflow-y-auto">
                {#each Object.entries(workspace.rules.presets) as [name, paths]}
                  <div class="flex items-center justify-between gap-1.5 text-xs">
                    <button
                      type="button"
                      class="studio-menu-item flex-1 truncate flex items-center justify-between gap-2"
                      onclick={() => applyPreset(name)}
                    >
                      <span class="truncate font-medium">{name}</span>
                      <span
                        class="font-mono text-[10.5px] shrink-0 tabular-nums"
                        style="color: var(--text-muted);"
                      >
                        {paths.length}
                      </span>
                    </button>
                    <button
                      type="button"
                      class="p-1.5 rounded cursor-pointer studio-row-hover"
                      style="color: var(--danger);"
                      title={t('tree.deletePreset')}
                      onclick={() => deletePreset(name)}
                    >
                      <Trash2 size={12} />
                    </button>
                  </div>
                {/each}
              </div>
            {/if}
          </div>
        {/if}
      </div>

      <div class="relative">
        <button
          type="button"
          class="studio-btn-ghost text-[11.5px] py-1 px-2 flex items-center gap-1"
          style={openPopover === 'rules'
            ? 'background: var(--bg-elevated); color: var(--text-primary);'
            : ''}
          onclick={() => togglePopover('rules')}
        >
          <SlidersHorizontal size={12} />
          <span>{t('tree.rules')}</span>
        </button>

        {#if openPopover === 'rules'}
          <div class="studio-popover absolute right-0 mt-2 w-80 p-3.5 z-50 flex flex-col gap-2.5 text-xs">
            <div class="flex items-center justify-between">
              <span class="font-semibold">{t('tree.scannerRules')}</span>
              <button
                type="button"
                class="cursor-pointer p-0.5"
                style="color: var(--text-muted);"
                onclick={() => (openPopover = null)}
              >
                <X size={13} />
              </button>
            </div>
            <label class="flex items-center gap-2 cursor-pointer">
              <input
                type="checkbox"
                checked={workspace.rules.respect_gitignore}
                onchange={(e) => {
                  workspace.rules = {
                    ...workspace.rules,
                    respect_gitignore: e.currentTarget.checked,
                  };
                }}
              />
              <span>{t('tree.respectGitignore')}</span>
            </label>
            <label class="flex items-center justify-between gap-2">
              <span style="color: var(--text-secondary);">{t('tree.autoUncheckKb')}</span>
              <input
                type="number"
                min="0"
                max="5000"
                class="studio-input w-24 py-1 text-right font-mono text-xs"
                value={workspace.rules.large_file_auto_exclude_kb}
                onchange={(e) => {
                  workspace.rules = {
                    ...workspace.rules,
                    large_file_auto_exclude_kb: Number(e.currentTarget.value),
                  };
                }}
              />
            </label>
            <label class="flex flex-col gap-1">
              <span style="color: var(--text-muted);">{t('tree.excludedFolders')}</span>
              <textarea
                rows="3"
                spellcheck="false"
                class="studio-input font-mono text-[11px]"
                bind:value={excludedFoldersText}
              ></textarea>
            </label>
            <label class="flex flex-col gap-1">
              <span style="color: var(--text-muted);">{t('tree.extraExtensions')}</span>
              <input
                spellcheck="false"
                class="studio-input font-mono text-[11px]"
                placeholder=".wgsl, .zig"
                bind:value={extraExtText}
              />
            </label>
            <button type="button" class="studio-btn-primary text-xs py-1.5" onclick={saveRulesAndRescan}>
              {t('tree.saveRulesRescan')}
            </button>
          </div>
        {/if}
      </div>
    </div>
  </div>

  <div bind:this={scrollEl} class="flex-1 overflow-y-auto px-1.5 py-1">
    {#if visibleRows.length === 0}
      <div
        class="h-full flex flex-col items-center justify-center gap-1.5 text-xs"
        style="color: var(--text-muted);"
      >
        <span>{t('tree.noFilesMatch')}</span>
        {#if search || onlySelected}
          <button
            type="button"
            class="studio-btn-ghost text-xs"
            style="color: var(--text-primary);"
            onclick={() => {
              search = '';
              onlySelected = false;
            }}
          >
            {t('tree.resetFilters')}
          </button>
        {/if}
      </div>
    {:else}
      <div style="height: {$virtualizer.getTotalSize()}px; width: 100%; position: relative;">
        {#each $virtualizer.getVirtualItems() as vRow (visibleRows[vRow.index]?.key ?? vRow.index)}
          {@const row = visibleRows[vRow.index]}
          {#if row}
          <div
            style="position: absolute; top: 0; left: 0; width: 100%; height: {vRow.size}px; transform: translateY({vRow.start}px);"
            class="flex items-center"
          >
            {#if row.kind === 'dir'}
              {@const allSel = row.selectedCount === row.totalCount && row.totalCount > 0}
              {@const partial = row.selectedCount > 0 && row.selectedCount < row.totalCount}
              <div
                class="relative w-full h-full flex items-center justify-between gap-2 px-2 rounded-md studio-row-hover"
                style="padding-left: {8 + row.depth * 18}px;"
              >
                {#if treeView}
                  {#each row.guides as showPipe, gIdx}
                    {#if showPipe}
                      <span
                        class="pointer-events-none absolute top-0 bottom-0 w-px"
                        style="left: {15 + gIdx * 18}px; background: var(--tree-guide);"
                      ></span>
                    {/if}
                  {/each}

                  {#if row.depth > 0}
                    <span
                      class="pointer-events-none absolute top-0 w-px"
                      style="left: {15 + (row.depth - 1) * 18}px; height: {row.isLast ? '50%' : '100%'}; background: var(--tree-guide);"
                    ></span>
                    <span
                      class="pointer-events-none absolute h-px"
                      style="left: {15 + (row.depth - 1) * 18}px; top: 50%; width: 9px; background: var(--tree-guide);"
                    ></span>
                  {/if}

                  {#if row.hasVisibleChildren}
                    <span
                      class="pointer-events-none absolute bottom-0 w-px"
                      style="left: {15 + row.depth * 18}px; top: 22px; background: var(--tree-guide);"
                    ></span>
                  {/if}
                {/if}

                <div class="flex items-center gap-1.5 min-w-0">
                  <button
                    type="button"
                    class="p-0.5 cursor-pointer rounded"
                    style="color: var(--text-muted);"
                    onclick={(e) => toggleDir(row.dirPath, e)}
                  >
                    {#if row.expanded}
                      <ChevronDown size={13} />
                    {:else}
                      <ChevronRight size={13} />
                    {/if}
                  </button>
                  <input
                    type="checkbox"
                    checked={allSel}
                    indeterminate={partial}
                    onchange={(e) => toggleFolderSelection(row.dirPath, e.currentTarget.checked)}
                  />
                  {#if row.expanded}
                    <FolderOpen
                      size={14}
                      class="shrink-0"
                      style="color: {allSel ? 'var(--text-primary)' : 'var(--text-secondary)'};"
                    />
                  {:else}
                    <Folder
                      size={14}
                      class="shrink-0"
                      style="color: {allSel ? 'var(--text-primary)' : 'var(--text-muted)'};"
                    />
                  {/if}
                  <button
                    type="button"
                    class="text-[12.5px] font-semibold truncate cursor-pointer"
                    onclick={(e) => toggleDir(row.dirPath, e)}
                  >
                    {row.name}
                  </button>
                  <span
                    class="px-1.5 py-0 rounded-full text-[10px] tabular-nums"
                    style="background: var(--bg-elevated); color: var(--text-muted);"
                  >
                    {row.selectedCount}/{row.totalCount}
                  </span>
                  {#if row.outlineCount > 0}
                    <span
                      class="px-1.5 py-0 rounded-full text-[10px] tabular-nums"
                      style="background: var(--teal-bg); color: var(--teal);"
                    >
                      {t('tree.outlineShort', { count: row.outlineCount })}
                    </span>
                  {/if}
                </div>
                <div class="flex items-center gap-2 shrink-0">
                  {#if row.outlineableCount > 0}
                    <button
                      type="button"
                      class="px-2 py-0.5 rounded-md border text-[10px] font-semibold cursor-pointer transition-colors"
                      style={row.allOutline
                        ? 'background: var(--teal); color: var(--teal-contrast); border-color: var(--teal);'
                        : 'background: var(--bg-canvas); color: var(--text-muted); border-color: var(--border-soft);'}
                      title={t('tree.folderOutlineTip')}
                      onclick={() => toggleFolderOutline(row.dirPath, !row.allOutline)}
                    >
                      {t('tree.modeOutline')}
                    </button>
                  {/if}
                  <span
                    class="font-mono text-[11px] shrink-0 tabular-nums w-14 text-right"
                    style="color: var(--text-muted);"
                  >
                    {formatBytes(row.bytes)}
                  </span>
                </div>
              </div>
            {:else}
              {@const f = row.file}
              {@const mode = f.selected ? 'full' : f.outline_selected ? 'outline' : 'off'}
              {@const isPrev = previewPath === f.rel_path}
              {@const sizePct = Math.max(4, Math.min(100, Math.round((f.size / maxFileSize) * 100)))}
              <div
                class="relative w-full h-full flex items-center justify-between gap-2 px-2 rounded-md studio-row-hover"
                style="padding-left: {10 + row.depth * 18}px; background: {isPrev
                  ? 'var(--accent-bg)'
                  : ''}; box-shadow: {isPrev ? 'inset 2px 0 0 var(--accent)' : 'none'};"
              >
                {#if treeView}
                  {#each row.guides as showPipe, gIdx}
                    {#if showPipe}
                      <span
                        class="pointer-events-none absolute top-0 bottom-0 w-px"
                        style="left: {15 + gIdx * 18}px; background: var(--tree-guide);"
                      ></span>
                    {/if}
                  {/each}

                  {#if row.depth > 0}
                    <span
                      class="pointer-events-none absolute top-0 w-px"
                      style="left: {15 + (row.depth - 1) * 18}px; height: {row.isLast ? '50%' : '100%'}; background: var(--tree-guide);"
                    ></span>
                    <span
                      class="pointer-events-none absolute h-px"
                      style="left: {15 + (row.depth - 1) * 18}px; top: 50%; width: 10px; background: var(--tree-guide);"
                    ></span>
                  {/if}
                {/if}

                <button
                  type="button"
                  class="flex items-center gap-2 min-w-0 text-left cursor-pointer flex-1 py-0.5"
                  onclick={() => onSelectPreview(f)}
                  title={t('tree.clickToPreview', { path: f.rel_path })}
                >
                  <FileCode2
                    size={13}
                    class="shrink-0"
                    style="color: {mode === 'full'
                      ? 'var(--text-primary)'
                      : mode === 'outline'
                        ? 'var(--teal)'
                        : 'var(--text-muted)'}; opacity: {mode === 'off' ? 0.45 : 1};"
                  />
                  <span
                    class="font-mono text-[12px] truncate"
                    style="color: {mode === 'full'
                      ? 'var(--text-primary)'
                      : mode === 'outline'
                        ? 'var(--teal)'
                        : 'var(--text-muted)'}; font-weight: {mode === 'full' ? 500 : 400};"
                  >
                    {treeView ? f.filename : f.rel_path}
                  </span>
                  {#if f.is_large}
                    <span
                      class="px-1.5 py-0 rounded text-[9.5px] font-semibold shrink-0"
                      style="background: var(--warning-bg); color: var(--warning);"
                    >
                      {t('tree.largeBadge')}
                    </span>
                  {/if}
                </button>

                <div class="flex items-center gap-2.5 shrink-0">
                  <div class="hidden sm:flex items-center gap-1.5">
                    <div class="size-meter-track">
                      <div
                        class="size-meter-fill"
                        style="width: {sizePct}%; background: {f.is_large
                          ? 'var(--warning)'
                          : mode === 'outline'
                            ? 'var(--teal)'
                            : mode === 'full'
                              ? 'var(--accent)'
                              : 'var(--text-muted)'}; opacity: {mode === 'off' ? 0.35 : 0.85};"
                      ></div>
                    </div>
                  </div>
                  <span
                    class="font-mono text-[10.5px] tabular-nums w-14 text-right"
                    style="color: var(--text-muted);"
                  >
                    {formatBytes(f.size)}
                  </span>

                  <div
                    class="inline-flex rounded-md border overflow-hidden text-[10.5px] font-semibold"
                    style="border-color: var(--border-soft); background: var(--bg-canvas);"
                  >
                    <button
                      type="button"
                      class="px-2 py-0.5 cursor-pointer transition-colors"
                      style={mode === 'full'
                        ? 'background: var(--accent); color: var(--accent-contrast);'
                        : 'color: var(--text-muted);'}
                      onclick={() => setFileMode(f.rel_path, 'full')}
                    >
                      {t('tree.modeFull')}
                    </button>
                    <button
                      type="button"
                      class="px-2 py-0.5 cursor-pointer transition-colors disabled:opacity-30 disabled:cursor-not-allowed"
                      disabled={!f.outline_supported}
                      title={f.outline_supported
                        ? t('tree.outlineSupportedTip')
                        : t('tree.outlineUnsupportedTip')}
                      style={mode === 'outline'
                        ? 'background: var(--teal); color: var(--teal-contrast);'
                        : 'color: var(--text-muted);'}
                      onclick={() => setFileMode(f.rel_path, 'outline')}
                    >
                      {t('tree.modeOutline')}
                    </button>
                    <button
                      type="button"
                      class="px-2 py-0.5 cursor-pointer transition-colors"
                      style={mode === 'off'
                        ? 'background: var(--bg-elevated); color: var(--text-secondary);'
                        : 'color: var(--text-muted);'}
                      onclick={() => setFileMode(f.rel_path, 'off')}
                    >
                      {t('tree.modeOff')}
                    </button>
                  </div>
                </div>
              </div>
            {/if}
          </div>
          {/if}
        {/each}
      </div>
    {/if}
  </div>
</div>
