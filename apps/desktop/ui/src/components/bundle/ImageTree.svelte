<script lang="ts">
  import {
    Search,
    ChevronRight,
    ChevronDown,
    Folder,
    FolderOpen,
    Image,
    ListFilter,
    RefreshCw,
    X,
    Trash2,
    ChevronsDown,
    ChevronsUp,
    Percent,
  } from '@lucide/svelte';
  import { workspace, formatBytes } from '../../lib/stores/workspace.svelte';
  import { i18n } from '../../lib/i18n.svelte';
  import type { VisualImageMeta, VisualQualityPreset } from '../../lib/ipc';

  let {
    previewPath = null,
    onSelectPreview,
  }: {
    previewPath?: string | null;
    onSelectPreview: (meta: VisualImageMeta) => void;
  } = $props();

  type TreeRow =
    | {
        kind: 'dir';
        key: string;
        dirPath: string;
        name: string;
        depth: number;
        guides: boolean[];
        isLast: boolean;
        expanded: boolean;
        loading: boolean;
        directCount: number;
        totalCount: number;
        selectedCount: number;
        totalBytes: number;
      }
    | {
        kind: 'image';
        key: string;
        depth: number;
        guides: boolean[];
        isLast: boolean;
        meta: VisualImageMeta;
        selected: boolean;
      };

  let search = $state('');
  let onlySelected = $state(false);
  let expandedDirs = $state<Set<string>>(new Set());
  let loadingDirs = $state<Set<string>>(new Set());
  let disabledExts = $state<Set<string>>(new Set());
  let openExtPopover = $state(false);

  $effect(() => {
    if (workspace.projectRoot && !workspace.imageFoldersLoaded && !workspace.imageFoldersLoading) {
      workspace.loadImageFolders();
    }
  });

  const selectedPathSet = $derived(
    new Set(workspace.selectedVisualImages.map((v) => v.abs_path.toLowerCase()))
  );

  const selectedRelList = $derived(
    workspace.selectedVisualImages.map((v) => v.rel_path.toLowerCase())
  );

  const selectedBytes = $derived(
    workspace.selectedVisualImages.reduce((acc, v) => acc + v.size, 0)
  );

  const totalProjectImages = $derived(
    workspace.imageFolders.reduce((acc, f) => acc + f.direct_image_count, 0)
  );

  const projectExtensionCounts = $derived.by(() => {
    const map = new Map<string, number>();
    for (const folder of workspace.imageFolders) {
      for (const [ext, count] of Object.entries(folder.extension_counts)) {
        map.set(ext, (map.get(ext) ?? 0) + count);
      }
    }
    return [...map.entries()].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]));
  });

  function countSelectedUnder(dirPath: string): number {
    if (!dirPath) {
      let c = 0;
      for (const rel of selectedRelList) {
        if (!rel.includes('/')) c += 1;
      }
      return c;
    }
    const prefix = `${dirPath.toLowerCase()}/`;
    let c = 0;
    for (const rel of selectedRelList) {
      if (rel.startsWith(prefix)) c += 1;
    }
    return c;
  }

  interface DirNode {
    name: string;
    dirPath: string;
    directCount: number;
    directBytes: number;
    children: Map<string, DirNode>;
  }

  function computeNodeTotals(node: DirNode): { totalCount: number; totalBytes: number } {
    let totalCount = node.directCount;
    let totalBytes = node.directBytes;
    for (const child of node.children.values()) {
      const sub = computeNodeTotals(child);
      totalCount += sub.totalCount;
      totalBytes += sub.totalBytes;
    }
    return { totalCount, totalBytes };
  }

  const visibleRows = $derived.by<TreeRow[]>(() => {
    const kw = search.trim().toLowerCase();
    const root: DirNode = {
      name: '',
      dirPath: '',
      directCount: 0,
      directBytes: 0,
      children: new Map(),
    };

    for (const f of workspace.imageFolders) {
      let filteredDirectCount = 0;
      for (const [ext, cnt] of Object.entries(f.extension_counts)) {
        if (!disabledExts.has(ext.toLowerCase())) {
          filteredDirectCount += cnt;
        }
      }
      if (filteredDirectCount === 0) continue;

      if (!f.dir_path) {
        root.directCount += filteredDirectCount;
        root.directBytes += f.direct_bytes;
        continue;
      }

      const parts = f.dir_path.split('/');
      let cur = root;
      let acc = '';
      for (const seg of parts) {
        acc = acc ? `${acc}/${seg}` : seg;
        let next = cur.children.get(seg);
        if (!next) {
          next = {
            name: seg,
            dirPath: acc,
            directCount: 0,
            directBytes: 0,
            children: new Map(),
          };
          cur.children.set(seg, next);
        }
        cur = next;
      }
      cur.directCount += filteredDirectCount;
      cur.directBytes += f.direct_bytes;
    }

    const rows: TreeRow[] = [];

    const pushImagesForDir = (dirPath: string, depth: number, guides: boolean[]) => {
      const loaded = workspace.loadedImageDirs[dirPath] ?? [];
      const filtered = loaded.filter((m) => {
        if (disabledExts.has(m.extension.toLowerCase())) return false;
        const isSel = selectedPathSet.has(m.abs_path.toLowerCase());
        if (onlySelected && !isSel) return false;
        if (kw && !m.rel_path.toLowerCase().includes(kw)) return false;
        return true;
      });
      filtered.forEach((meta, idx) => {
        rows.push({
          kind: 'image',
          key: `img:${meta.abs_path}`,
          depth,
          guides,
          isLast: idx === filtered.length - 1,
          meta,
          selected: selectedPathSet.has(meta.abs_path.toLowerCase()),
        });
      });
    };

    const flatten = (node: DirNode, depth: number, ancestorGuides: boolean[]) => {
      const sortedChildren = [...node.children.values()].sort((a, b) =>
        a.name.toLowerCase().localeCompare(b.name.toLowerCase())
      );

      for (let i = 0; i < sortedChildren.length; i++) {
        const child = sortedChildren[i];
        const totals = computeNodeTotals(child);
        if (totals.totalCount === 0) continue;

        const selCount = countSelectedUnder(child.dirPath);
        if (onlySelected && selCount === 0) continue;

        if (kw && !child.dirPath.toLowerCase().includes(kw)) {
          const hasMatchingDescendant = workspace.imageFolders.some(
            (f) =>
              f.dir_path.toLowerCase().startsWith(`${child.dirPath.toLowerCase()}/`) &&
              f.dir_path.toLowerCase().includes(kw)
          );
          const loadedHere = (workspace.loadedImageDirs[child.dirPath] ?? []).some((m) =>
            m.rel_path.toLowerCase().includes(kw)
          );
          if (!hasMatchingDescendant && !loadedHere) continue;
        }

        const isLast = i === sortedChildren.length - 1 && (depth > 0 || root.directCount === 0);
        const expanded = expandedDirs.has(child.dirPath);
        rows.push({
          kind: 'dir',
          key: `dir:${child.dirPath}`,
          dirPath: child.dirPath,
          name: child.name,
          depth,
          guides: ancestorGuides,
          isLast,
          expanded,
          loading: loadingDirs.has(child.dirPath),
          directCount: child.directCount,
          totalCount: totals.totalCount,
          selectedCount: selCount,
          totalBytes: totals.totalBytes,
        });

        if (expanded) {
          const nextGuides = depth === 0 ? [] : [...ancestorGuides, !isLast];
          flatten(child, depth + 1, nextGuides);
          if (child.directCount > 0) {
            pushImagesForDir(child.dirPath, depth + 1, nextGuides);
          }
        }
      }
    };

    flatten(root, 0, []);

    if (root.directCount > 0) {
      const rootSel = countSelectedUnder('');
      if (!onlySelected || rootSel > 0) {
        const expanded = expandedDirs.has('');
        rows.push({
          kind: 'dir',
          key: 'dir:__root__',
          dirPath: '',
          name: i18n.locale === 'vi' ? '(Thư mục gốc dự án)' : '(Project Root)',
          depth: 0,
          guides: [],
          isLast: true,
          expanded,
          loading: loadingDirs.has(''),
          directCount: root.directCount,
          totalCount: root.directCount,
          selectedCount: rootSel,
          totalBytes: root.directBytes,
        });
        if (expanded) {
          pushImagesForDir('', 1, []);
        }
      }
    }

    return rows;
  });

  async function toggleDir(dirPath: string, hasDirectImages: boolean, e?: MouseEvent) {
    e?.stopPropagation();
    const next = new Set(expandedDirs);
    if (next.has(dirPath)) {
      next.delete(dirPath);
      expandedDirs = next;
      return;
    }
    next.add(dirPath);
    expandedDirs = next;

    if (hasDirectImages && !workspace.loadedImageDirs[dirPath]) {
      const nextLoading = new Set(loadingDirs);
      nextLoading.add(dirPath);
      loadingDirs = nextLoading;
      try {
        await workspace.loadVisualDir(dirPath);
      } finally {
        const done = new Set(loadingDirs);
        done.delete(dirPath);
        loadingDirs = done;
      }
    }
  }

  async function selectFirstHalfOfDir(dirPath: string, e: MouseEvent) {
    e.stopPropagation();
    let list = workspace.loadedImageDirs[dirPath];
    if (!list) {
      list = await workspace.loadVisualDir(dirPath);
    }
    const active = list.filter((m) => !disabledExts.has(m.extension.toLowerCase()));
    if (active.length === 0) return;
    const half = Math.max(1, Math.ceil(active.length / 2));
    workspace.setVisualMetasSelected(active.slice(0, half), true);
    workspace.setVisualMetasSelected(active.slice(half), false);
  }

  function collapseAllDirs() {
    expandedDirs = new Set();
  }

  function expandTopLevelDirs() {
    const next = new Set<string>();
    for (const f of workspace.imageFolders) {
      if (!f.dir_path) {
        next.add('');
      } else {
        const top = f.dir_path.split('/')[0];
        next.add(top);
      }
    }
    expandedDirs = next;
  }

  function toggleExtensionFilter(ext: string, enabled: boolean) {
    const low = ext.toLowerCase();
    const next = new Set(disabledExts);
    if (enabled) {
      next.delete(low);
    } else {
      next.add(low);
      workspace.toggleVisualExtension(low, false);
    }
    disabledExts = next;
  }

  const qualityOptions: { id: VisualQualityPreset; labelVi: string; labelEn: string }[] = [
    { id: 'light', labelVi: 'Nhẹ 1200px', labelEn: 'Light 1200px' },
    { id: 'standard', labelVi: 'Chuẩn 2000px', labelEn: 'Std 2000px' },
    { id: 'crisp', labelVi: 'Nét 2800px', labelEn: 'Crisp 2800px' },
  ];
</script>

<svelte:window
  onkeydown={(e) => {
    if (e.key === 'Escape' && openExtPopover) openExtPopover = false;
  }}
/>

{#if openExtPopover}
  <div
    class="fixed inset-0 z-20"
    role="presentation"
    onclick={() => (openExtPopover = false)}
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
          placeholder={i18n.locale === 'vi'
            ? `Lọc thư mục / ảnh (${totalProjectImages} ảnh)...`
            : `Filter image folders (${totalProjectImages} images)...`}
          bind:value={search}
        />
        {#if search}
          <button
            type="button"
            class="shrink-0 cursor-pointer p-0.5 rounded"
            style="color: var(--text-muted);"
            onclick={() => (search = '')}
          >
            <X size={12} />
          </button>
        {/if}
      </div>

      <button
        type="button"
        class="px-2.5 py-1 rounded-md text-xs font-medium cursor-pointer border transition-colors"
        style={onlySelected
          ? 'background: var(--teal); color: var(--teal-contrast); border-color: var(--teal);'
          : 'background: var(--bg-canvas); color: var(--text-muted); border-color: var(--border-soft);'}
        onclick={() => (onlySelected = !onlySelected)}
      >
        {i18n.locale === 'vi' ? 'Đang chọn' : 'Selected only'}
      </button>

      <div
        class="inline-flex items-center rounded-lg border overflow-hidden"
        style="border-color: var(--border-soft); background: var(--bg-canvas);"
      >
        <button
          type="button"
          class="p-1.5 cursor-pointer studio-row-hover"
          style="color: var(--text-secondary);"
          title={i18n.locale === 'vi' ? 'Mở cấp 1' : 'Expand top level'}
          onclick={expandTopLevelDirs}
        >
          <ChevronsDown size={13} />
        </button>
        <div class="w-px h-3.5" style="background: var(--border-soft);"></div>
        <button
          type="button"
          class="p-1.5 cursor-pointer studio-row-hover"
          style="color: var(--text-secondary);"
          title={i18n.locale === 'vi' ? 'Thu gọn tất cả' : 'Collapse all'}
          onclick={collapseAllDirs}
        >
          <ChevronsUp size={13} />
        </button>
      </div>

      <button
        type="button"
        class="studio-btn-ghost text-[11.5px] py-1 px-2 flex items-center gap-1 border"
        style="border-color: var(--border-soft); background: var(--bg-canvas);"
        title={i18n.locale === 'vi' ? 'Quét lại thư mục ảnh' : 'Rescan image folders'}
        onclick={() => workspace.loadImageFolders(true)}
      >
        <RefreshCw size={12} class={workspace.imageFoldersLoading ? 'animate-spin' : ''} />
        <span>{i18n.locale === 'vi' ? 'Quét lại' : 'Rescan'}</span>
      </button>
    </div>

    <div class="flex flex-wrap items-center gap-2 shrink-0">
      <div class="relative">
        <button
          type="button"
          class="studio-btn-ghost text-[11.5px] py-1 px-2 flex items-center gap-1 border"
          style="border-color: {openExtPopover
            ? 'var(--border-strong)'
            : 'var(--border-soft)'}; background: var(--bg-canvas);"
          onclick={() => (openExtPopover = !openExtPopover)}
        >
          <ListFilter size={12} />
          <span>{i18n.locale === 'vi' ? 'Đuôi ảnh' : 'Extensions'}</span>
        </button>

        {#if openExtPopover}
          <div class="studio-popover absolute right-0 mt-1.5 w-64 p-3 z-50 flex flex-col gap-2">
            <div class="flex items-center justify-between">
              <span class="text-xs font-semibold">
                {i18n.locale === 'vi' ? 'Bật / tắt theo đuôi ảnh' : 'Filter by extension'}
              </span>
              <button
                type="button"
                class="cursor-pointer p-0.5"
                style="color: var(--text-muted);"
                onclick={() => (openExtPopover = false)}
              >
                <X size={13} />
              </button>
            </div>
            <div class="flex flex-wrap gap-1.5">
              {#each projectExtensionCounts as [ext, count]}
                {@const active = !disabledExts.has(ext.toLowerCase())}
                <label
                  class="px-2 py-1 rounded-md border text-[11px] flex items-center gap-1.5 cursor-pointer"
                  style="border-color: {active
                    ? 'var(--teal)'
                    : 'var(--border-soft)'}; background: {active
                    ? 'var(--teal-bg)'
                    : 'var(--bg-canvas)'};"
                >
                  <input
                    type="checkbox"
                    checked={active}
                    onchange={(e) => toggleExtensionFilter(ext, e.currentTarget.checked)}
                  />
                  <span class="font-mono font-medium">{ext}</span>
                  <span class="tabular-nums" style="color: var(--text-muted);">({count})</span>
                </label>
              {/each}
            </div>
          </div>
        {/if}
      </div>

      <div class="studio-segmented text-[11px]">
        {#each qualityOptions as q}
          <button
            type="button"
            class="px-2 py-0.5 rounded cursor-pointer transition-colors"
            style={workspace.visualQuality === q.id
              ? 'background: var(--accent); color: var(--accent-contrast); font-weight: 600;'
              : 'color: var(--text-muted);'}
            onclick={() => (workspace.visualQuality = q.id)}
          >
            {i18n.locale === 'vi' ? q.labelVi : q.labelEn}
          </button>
        {/each}
      </div>
    </div>
  </div>

  <div class="flex-1 overflow-y-auto px-1.5 py-1">
    {#if workspace.imageFoldersLoading}
      <div
        class="h-full flex items-center justify-center text-xs gap-2"
        style="color: var(--text-muted);"
      >
        <RefreshCw size={14} class="animate-spin" />
        <span>
          {i18n.locale === 'vi'
            ? 'Đang lập chỉ mục các thư mục chứa ảnh...'
            : 'Indexing folders containing images...'}
        </span>
      </div>
    {:else if visibleRows.length === 0}
      <div
        class="h-full flex flex-col items-center justify-center gap-1.5 text-xs"
        style="color: var(--text-muted);"
      >
        <Image size={24} class="opacity-45" />
        <span>
          {i18n.locale === 'vi'
            ? 'Không có thư mục ảnh nào khớp bộ lọc.'
            : 'No image folders match the current filter.'}
        </span>
      </div>
    {:else}
      <div class="flex flex-col">
        {#each visibleRows as row (row.key)}
          {#if row.kind === 'dir'}
            {@const allSel = row.selectedCount >= row.totalCount && row.totalCount > 0}
            {@const partial = row.selectedCount > 0 && row.selectedCount < row.totalCount}
            <div
              class="relative h-8 flex items-center justify-between gap-2 px-2 rounded-md studio-row-hover"
              style="padding-left: {8 + row.depth * 18}px;"
            >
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

              <div class="flex items-center gap-1.5 min-w-0">
                <button
                  type="button"
                  class="p-0.5 cursor-pointer rounded"
                  style="color: var(--text-muted);"
                  onclick={(e) => toggleDir(row.dirPath, row.directCount > 0, e)}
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
                  onchange={(e) =>
                    workspace.toggleVisualFolderSelection(row.dirPath, e.currentTarget.checked)}
                />
                {#if row.expanded}
                  <FolderOpen
                    size={14}
                    class="shrink-0"
                    style="color: {row.selectedCount > 0 ? 'var(--teal)' : 'var(--text-secondary)'};"
                  />
                {:else}
                  <Folder
                    size={14}
                    class="shrink-0"
                    style="color: {row.selectedCount > 0 ? 'var(--teal)' : 'var(--text-muted)'};"
                  />
                {/if}
                <button
                  type="button"
                  class="text-[12.5px] font-semibold truncate cursor-pointer"
                  onclick={(e) => toggleDir(row.dirPath, row.directCount > 0, e)}
                >
                  {row.name}
                </button>
                <span
                  class="px-1.5 py-0 rounded-full text-[10px] tabular-nums"
                  style="background: {row.selectedCount > 0
                    ? 'var(--teal-bg)'
                    : 'var(--bg-elevated)'}; color: {row.selectedCount > 0
                    ? 'var(--teal)'
                    : 'var(--text-muted)'};"
                >
                  {row.selectedCount}/{row.totalCount}
                </span>
                {#if row.loading}
                  <span class="text-[10.5px]" style="color: var(--text-muted);">
                    {i18n.locale === 'vi' ? 'đang nạp...' : 'loading...'}
                  </span>
                {/if}
              </div>

              <div class="flex items-center gap-2 shrink-0">
                {#if row.directCount >= 2}
                  <button
                    type="button"
                    class="px-2 py-0.5 rounded-md border text-[10px] font-semibold cursor-pointer studio-row-hover flex items-center gap-1"
                    style="background: var(--bg-canvas); color: var(--text-secondary); border-color: var(--border-soft);"
                    title={i18n.locale === 'vi'
                      ? 'Chọn 50% ảnh đầu trong thư mục này và bỏ 50% ảnh sau'
                      : 'Select first 50% of images in this folder'}
                    onclick={(e) => selectFirstHalfOfDir(row.dirPath, e)}
                  >
                    <Percent size={10} />
                    <span>{i18n.locale === 'vi' ? '50% đầu' : 'Top 50%'}</span>
                  </button>
                {/if}
                <span
                  class="font-mono text-[11px] shrink-0 tabular-nums w-16 text-right"
                  style="color: var(--text-muted);"
                >
                  {formatBytes(row.totalBytes)}
                </span>
              </div>
            </div>
          {:else}
            {@const isPrev = previewPath === row.meta.abs_path}
            <div
              class="relative h-8 flex items-center justify-between gap-2 px-2 rounded-md studio-row-hover"
              style="padding-left: {10 + row.depth * 18}px; background: {isPrev
                ? 'var(--teal-bg)'
                : ''}; box-shadow: {isPrev ? 'inset 2px 0 0 var(--teal)' : 'none'};"
            >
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

              <button
                type="button"
                class="flex items-center gap-2 min-w-0 text-left cursor-pointer flex-1 py-0.5"
                onclick={() => onSelectPreview(row.meta)}
                title={i18n.locale === 'vi'
                  ? `Nhấn để xem trước ảnh ${row.meta.rel_path}`
                  : `Click to preview ${row.meta.rel_path}`}
              >
                <Image
                  size={13}
                  class="shrink-0"
                  style="color: {row.selected
                    ? 'var(--teal)'
                    : 'var(--text-muted)'}; opacity: {row.selected ? 1 : 0.5};"
                />
                <span
                  class="font-mono text-[12px] truncate"
                  style="color: {row.selected
                    ? 'var(--text-primary)'
                    : 'var(--text-muted)'}; font-weight: {row.selected ? 500 : 400};"
                >
                  {row.meta.filename}
                </span>
                <span
                  class="px-1.5 py-0 rounded text-[9.5px] font-mono font-semibold uppercase shrink-0"
                  style="background: var(--bg-elevated); color: var(--text-muted);"
                >
                  {row.meta.extension.replace('.', '')}
                </span>
              </button>

              <div class="flex items-center gap-2.5 shrink-0">
                <span
                  class="font-mono text-[10.5px] tabular-nums w-16 text-right"
                  style="color: var(--text-muted);"
                >
                  {formatBytes(row.meta.size)}
                </span>

                <div
                  class="inline-flex rounded-md border overflow-hidden text-[10.5px] font-semibold"
                  style="border-color: var(--border-soft); background: var(--bg-canvas);"
                >
                  <button
                    type="button"
                    class="px-2 py-0.5 cursor-pointer transition-colors"
                    style={row.selected
                      ? 'background: var(--teal); color: var(--teal-contrast);'
                      : 'color: var(--text-muted);'}
                    onclick={() => workspace.setVisualMetaSelected(row.meta, true)}
                  >
                    {i18n.locale === 'vi' ? 'Lấy' : 'In PDF'}
                  </button>
                  <button
                    type="button"
                    class="px-2 py-0.5 cursor-pointer transition-colors"
                    style={!row.selected
                      ? 'background: var(--bg-elevated); color: var(--text-secondary);'
                      : 'color: var(--text-muted);'}
                    onclick={() => workspace.setVisualMetaSelected(row.meta, false)}
                  >
                    {i18n.locale === 'vi' ? 'Tắt' : 'Off'}
                  </button>
                </div>
              </div>
            </div>
          {/if}
        {/each}
      </div>
    {/if}
  </div>

  <div
    class="px-3.5 py-2 border-t flex flex-wrap items-center justify-between gap-2 shrink-0"
    style="border-color: var(--border-soft); background: var(--bg-canvas);"
  >
    <div class="text-xs font-mono tabular-nums" style="color: var(--text-secondary);">
      {i18n.locale === 'vi'
        ? `Đã chọn ${workspace.selectedVisualImages.length} ảnh (${formatBytes(selectedBytes)}) -> WWtxt/VisualBundle.pdf`
        : `Selected ${workspace.selectedVisualImages.length} image(s) (${formatBytes(selectedBytes)}) -> WWtxt/VisualBundle.pdf`}
    </div>

    {#if workspace.selectedVisualImages.length > 0}
      <button
        type="button"
        class="studio-btn-ghost text-xs flex items-center gap-1"
        style="color: var(--danger);"
        onclick={() => workspace.clearVisualImages()}
      >
        <Trash2 size={12} />
        <span>{i18n.locale === 'vi' ? 'Bỏ chọn hết' : 'Clear'}</span>
      </button>
    {/if}
  </div>
</div>
