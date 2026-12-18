<script lang="ts">
  import {
    Image,
    Plus,
    FolderSearch,
    FileInput,
    Trash2,
    ArrowUp,
    ArrowDown,
    FileOutput,
    Search,
    Clock,
    X,
    AlertTriangle,
  } from '@lucide/svelte';
  import { workspace, formatBytes } from '../../lib/stores/workspace.svelte';
  import { i18n } from '../../lib/i18n.svelte';
  import type { VisualQualityPreset } from '../../lib/ipc';

  let { open = $bindable(false) }: { open: boolean } = $props();

  let exporting = $state(false);
  let search = $state('');
  let showPasteBox = $state(false);
  let pasteQuery = $state('');
  let pasteUnmatched = $state<string[]>([]);
  let resolvingPaths = $state(false);

  const selectedCount = $derived(workspace.selectedVisualImages.length);
  const selectedBytes = $derived(
    workspace.selectedVisualImages.reduce((acc, item) => acc + item.size, 0)
  );

  const extensionStats = $derived.by(() => {
    const map = new Map<string, { total: number; selected: number }>();
    for (const img of workspace.visualImages) {
      const ext = img.extension || '(img)';
      const prev = map.get(ext) ?? { total: 0, selected: 0 };
      prev.total += 1;
      if (img.selected) prev.selected += 1;
      map.set(ext, prev);
    }
    return [...map.entries()].sort((a, b) => b[1].total - a[1].total || a[0].localeCompare(b[0]));
  });

  const visibleImages = $derived.by(() => {
    const kw = search.trim().toLowerCase();
    if (!kw) return workspace.visualImages;
    return workspace.visualImages.filter(
      (img) =>
        img.rel_path.toLowerCase().includes(kw) ||
        img.filename.toLowerCase().includes(kw) ||
        img.note.toLowerCase().includes(kw)
    );
  });

  const selectedIndexMap = $derived.by(() => {
    const map = new Map<string, number>();
    let n = 0;
    for (const img of workspace.visualImages) {
      if (img.selected) {
        n += 1;
        map.set(img.abs_path, n);
      }
    }
    return map;
  });

  const qualityOptions: { id: VisualQualityPreset; labelVi: string; labelEn: string }[] = [
    { id: 'light', labelVi: 'Nhẹ (1200px)', labelEn: 'Light (1200px)' },
    { id: 'standard', labelVi: 'Chuẩn (2000px)', labelEn: 'Standard (2000px)' },
    { id: 'crisp', labelVi: 'Sắc nét (2800px)', labelEn: 'Crisp (2800px)' },
  ];

  async function handleResolvePaths() {
    const q = pasteQuery.trim();
    if (!q || resolvingPaths) return;
    resolvingPaths = true;
    try {
      const res = await workspace.resolveAndAddVisualPaths(q, 200);
      pasteUnmatched = res.unmatched;
      if (res.added > 0 && res.unmatched.length === 0) {
        pasteQuery = '';
        showPasteBox = false;
      }
    } catch (e) {
      workspace.pushLog('error', String(e), true);
    } finally {
      resolvingPaths = false;
    }
  }

  function applyVisibleBulk(mode: 'all' | 'none' | 'invert') {
    const visibleSet = new Set(visibleImages.map((v) => v.abs_path));
    if (mode === 'all') workspace.setVisualImagesSelected(visibleSet, true);
    else if (mode === 'none') workspace.setVisualImagesSelected(visibleSet, false);
    else workspace.invertVisualImagesSelected(visibleSet);
  }

  async function handleGeneratePdf() {
    if (selectedCount === 0 || exporting) return;
    exporting = true;
    try {
      await workspace.requestBundle('visual_pdf', 'allow');
      open = false;
    } finally {
      exporting = false;
    }
  }
</script>

<svelte:window
  onkeydown={(e) => {
    if (e.key === 'Escape' && open) open = false;
  }}
/>

{#if open}
  <div
    class="fixed inset-0 z-50 flex items-center justify-center p-4"
    style="background: rgba(0, 0, 0, 0.55);"
    role="presentation"
    onclick={(e) => {
      if (e.target === e.currentTarget) open = false;
    }}
  >
    <div
      class="studio-card w-full max-w-3xl max-h-[86vh] flex flex-col overflow-hidden"
      role="dialog"
      aria-modal="true"
    >
      <div
        class="px-4 py-3 border-b flex items-center justify-between gap-3 shrink-0"
        style="border-color: var(--border-soft);"
      >
        <div class="flex items-center gap-2.5 min-w-0">
          <div
            class="w-7 h-7 rounded-lg flex items-center justify-center shrink-0"
            style="background: var(--teal-bg); color: var(--teal);"
          >
            <Image size={15} />
          </div>
          <div class="min-w-0">
            <div class="text-sm font-semibold truncate">
              {i18n.locale === 'vi' ? 'Visual Bundle (Gom ảnh PDF)' : 'Visual Bundle (Image-to-PDF)'}
            </div>
            <div class="text-[11.5px] truncate" style="color: var(--text-muted);">
              {i18n.locale === 'vi'
                ? 'Chọn ảnh, quét thư mục hoặc dán đường dẫn/glob để xuất WWtxt/VisualBundle.pdf.'
                : 'Pick images, scan a folder, or paste paths/globs to export WWtxt/VisualBundle.pdf.'}
            </div>
          </div>
        </div>
        <button
          type="button"
          class="p-1.5 rounded-md cursor-pointer studio-row-hover"
          style="color: var(--text-muted);"
          onclick={() => (open = false)}
        >
          <X size={15} />
        </button>
      </div>

      <div
        class="px-4 py-2.5 border-b flex flex-wrap items-center justify-between gap-2 shrink-0"
        style="border-color: var(--border-soft); background: var(--bg-canvas);"
      >
        <div class="flex flex-wrap items-center gap-1.5">
          <button
            type="button"
            class="studio-btn-accent-soft flex items-center gap-1.5 text-xs py-1 px-2.5"
            onclick={() => workspace.pickAndAddVisualImages()}
          >
            <Plus size={13} />
            <span>{i18n.locale === 'vi' ? 'Chọn ảnh...' : 'Add Images...'}</span>
          </button>

          <button
            type="button"
            class="studio-btn flex items-center gap-1.5 text-xs py-1 px-2.5"
            onclick={() => workspace.pickAndScanVisualFolder(200)}
          >
            <FolderSearch size={13} />
            <span>{i18n.locale === 'vi' ? 'Quét thư mục...' : 'Scan Folder...'}</span>
          </button>

          <button
            type="button"
            class="studio-btn flex items-center gap-1.5 text-xs py-1 px-2.5"
            style={showPasteBox
              ? 'background: var(--teal-bg); color: var(--teal); border-color: var(--teal);'
              : ''}
            onclick={() => {
              showPasteBox = !showPasteBox;
              pasteUnmatched = [];
            }}
          >
            <FileInput size={13} />
            <span>{i18n.locale === 'vi' ? 'Dán đường dẫn' : 'Paste Paths'}</span>
          </button>
        </div>

        {#if workspace.visualImages.length > 0}
          <button
            type="button"
            class="studio-btn-ghost text-xs flex items-center gap-1"
            style="color: var(--danger);"
            onclick={() => workspace.clearVisualImages()}
          >
            <Trash2 size={12} />
            <span>{i18n.locale === 'vi' ? 'Xóa danh sách' : 'Clear All'}</span>
          </button>
        {/if}
      </div>

      {#if showPasteBox}
        <div
          class="px-4 py-2.5 border-b flex flex-col gap-2 shrink-0"
          style="border-color: var(--border-soft); background: var(--bg-panel);"
        >
          <textarea
            rows="3"
            spellcheck="false"
            autocomplete="off"
            class="studio-input font-mono text-[11.5px] resize-none w-full p-2"
            placeholder={i18n.locale === 'vi'
              ? 'Dán đường dẫn ảnh, thư mục hoặc mẫu glob (mỗi dòng 1 mục), ví dụ:\noutputs/plots/*.png\nruns/exp1/confusion_matrix.jpg'
              : 'Paste image paths, folders, or glob patterns (one per line), e.g.:\noutputs/plots/*.png\nruns/exp1/confusion_matrix.jpg'}
            bind:value={pasteQuery}
          ></textarea>
          <div class="flex items-center justify-between gap-2">
            <div class="text-[11px] truncate" style="color: var(--danger);">
              {#if pasteUnmatched.length > 0}
                {i18n.locale === 'vi'
                  ? `Không khớp ${pasteUnmatched.length} dòng: ${pasteUnmatched.slice(0, 2).join(', ')}`
                  : `${pasteUnmatched.length} unmatched: ${pasteUnmatched.slice(0, 2).join(', ')}`}
              {/if}
            </div>
            <div class="flex items-center gap-1.5 shrink-0">
              <button
                type="button"
                class="studio-btn-ghost text-xs py-1"
                onclick={() => {
                  showPasteBox = false;
                  pasteUnmatched = [];
                }}
              >
                {i18n.locale === 'vi' ? 'Đóng' : 'Cancel'}
              </button>
              <button
                type="button"
                class="studio-btn-primary text-xs py-1 px-2.5"
                disabled={!pasteQuery.trim() || resolvingPaths}
                onclick={handleResolvePaths}
              >
                {i18n.locale === 'vi' ? 'Nạp ảnh khớp' : 'Add Matching Images'}
              </button>
            </div>
          </div>
        </div>
      {/if}

      {#if workspace.visualImages.length > 0}
        <div
          class="px-4 py-2 border-b flex flex-col gap-2 shrink-0"
          style="border-color: var(--border-soft);"
        >
          <div class="flex flex-wrap items-center justify-between gap-2">
            <div class="studio-input flex items-center gap-1.5 flex-1 min-w-44 py-1 px-2.5">
              <Search size={12} class="shrink-0" style="color: var(--text-muted);" />
              <input
                type="text"
                spellcheck="false"
                class="flex-1 min-w-0 bg-transparent border-0 outline-none text-xs"
                style="color: var(--text-primary);"
                placeholder={i18n.locale === 'vi'
                  ? `Lọc ảnh (${visibleImages.length}/${workspace.visualImages.length})...`
                  : `Filter images (${visibleImages.length}/${workspace.visualImages.length})...`}
                bind:value={search}
              />
              {#if search}
                <button
                  type="button"
                  class="cursor-pointer p-0.5"
                  style="color: var(--text-muted);"
                  onclick={() => (search = '')}
                >
                  <X size={11} />
                </button>
              {/if}
            </div>

            <div class="flex flex-wrap items-center gap-1.5 text-[11px]">
              <div
                class="inline-flex items-center rounded-md border overflow-hidden"
                style="border-color: var(--border-soft); background: var(--bg-canvas);"
              >
                <button
                  type="button"
                  class="px-2 py-1 cursor-pointer studio-row-hover font-medium"
                  onclick={() => applyVisibleBulk('all')}
                >
                  {i18n.locale === 'vi' ? 'Hết' : 'All'}
                </button>
                <div class="w-px h-3.5" style="background: var(--border-soft);"></div>
                <button
                  type="button"
                  class="px-2 py-1 cursor-pointer studio-row-hover font-medium"
                  onclick={() => applyVisibleBulk('none')}
                >
                  {i18n.locale === 'vi' ? 'Bỏ' : 'None'}
                </button>
                <div class="w-px h-3.5" style="background: var(--border-soft);"></div>
                <button
                  type="button"
                  class="px-2 py-1 cursor-pointer studio-row-hover font-medium"
                  onclick={() => applyVisibleBulk('invert')}
                >
                  {i18n.locale === 'vi' ? 'Đảo' : 'Invert'}
                </button>
              </div>

              <div
                class="inline-flex items-center gap-1 px-2 py-0.5 rounded-md border"
                style="border-color: var(--border-soft); background: var(--bg-canvas);"
              >
                <Clock size={11} style="color: var(--teal);" />
                <span style="color: var(--text-muted);">
                  {i18n.locale === 'vi' ? 'Mới nhất:' : 'Latest:'}
                </span>
                {#each [5, 10, 20] as n}
                  <button
                    type="button"
                    class="px-1.5 py-0.5 rounded cursor-pointer studio-row-hover font-mono font-semibold"
                    style="color: var(--text-primary);"
                    onclick={() => workspace.selectLatestVisualImages(n)}
                  >
                    {n}
                  </button>
                {/each}
              </div>
            </div>
          </div>

          <div class="flex flex-wrap items-center gap-1.5">
            {#each extensionStats as [ext, st]}
              {@const active = st.selected > 0}
              <label
                class="px-2 py-0.5 rounded-md border text-[11px] flex items-center gap-1.5 cursor-pointer select-none transition-colors"
                style="border-color: {active
                  ? 'var(--teal)'
                  : 'var(--border-soft)'}; background: {active
                  ? 'var(--teal-bg)'
                  : 'var(--bg-canvas)'};"
              >
                <input
                  type="checkbox"
                  checked={st.selected === st.total}
                  indeterminate={st.selected > 0 && st.selected < st.total}
                  onchange={(e) => workspace.toggleVisualExtension(ext, e.currentTarget.checked)}
                />
                <span class="font-mono font-medium">{ext}</span>
                <span class="tabular-nums" style="color: var(--text-muted);">
                  ({st.selected}/{st.total})
                </span>
              </label>
            {/each}

            {#if workspace.visualScanTruncated}
              <span
                class="ml-auto inline-flex items-center gap-1 text-[11px] px-2 py-0.5 rounded-md"
                style="background: var(--warning-bg); color: var(--warning);"
              >
                <AlertTriangle size={11} />
                {i18n.locale === 'vi'
                  ? 'Đã giới hạn 200 ảnh đầu tiên để tránh lag.'
                  : 'Capped at first 200 images to keep UI fast.'}
              </span>
            {/if}
          </div>
        </div>
      {/if}

      <div class="flex-1 overflow-y-auto p-3 flex flex-col gap-2 min-h-48">
        {#if workspace.visualImages.length === 0}
          <div
            class="h-full min-h-40 flex flex-col items-center justify-center gap-2 text-center px-6"
            style="color: var(--text-muted);"
          >
            <Image size={26} class="opacity-45" />
            <div class="text-xs font-medium" style="color: var(--text-secondary);">
              {i18n.locale === 'vi'
                ? 'Chưa có ảnh nào trong hàng đợi.'
                : 'No images queued yet.'}
            </div>
            <div class="text-[11.5px] max-w-md">
              {i18n.locale === 'vi'
                ? 'Bấm Chọn ảnh, Quét thư mục hoặc Dán đường dẫn/glob. Sau đó bật/tắt theo đuôi (.png, .jpg, .webp) hoặc lấy N ảnh mới nhất.'
                : 'Use Add Images, Scan Folder, or Paste Paths/Globs. Then toggle by extension (.png, .jpg, .webp) or pick the latest N images.'}
            </div>
          </div>
        {:else if visibleImages.length === 0}
          <div
            class="h-full min-h-32 flex flex-col items-center justify-center gap-1 text-xs"
            style="color: var(--text-muted);"
          >
            <span>
              {i18n.locale === 'vi' ? 'Không có ảnh nào khớp từ khóa lọc.' : 'No images match filter.'}
            </span>
          </div>
        {:else}
          {#each visibleImages as img (img.abs_path)}
            {@const pdfIdx = selectedIndexMap.get(img.abs_path)}
            <div
              class="p-2.5 rounded-lg border flex flex-col gap-1.5 transition-opacity"
              style="border-color: {img.selected
                ? 'var(--border-strong)'
                : 'var(--border-soft)'}; background: var(--bg-canvas); opacity: {img.selected
                ? 1
                : 0.58};"
            >
              <div class="flex items-center justify-between gap-2">
                <div class="flex items-center gap-2 min-w-0">
                  <input
                    type="checkbox"
                    checked={img.selected}
                    onchange={(e) =>
                      workspace.toggleVisualImage(img.abs_path, e.currentTarget.checked)}
                  />
                  {#if pdfIdx}
                    <span
                      class="px-1.5 py-0.5 rounded text-[10px] font-mono font-semibold shrink-0 tabular-nums"
                      style="background: var(--teal-bg); color: var(--teal);"
                    >
                      {pdfIdx}/{selectedCount}
                    </span>
                  {/if}
                  <span
                    class="px-1.5 py-0 rounded text-[9.5px] font-mono font-semibold uppercase shrink-0"
                    style="background: var(--bg-elevated); color: var(--text-secondary);"
                  >
                    {img.extension.replace('.', '') || 'img'}
                  </span>
                  <span class="font-mono text-xs truncate" title={img.abs_path}>
                    {img.rel_path}
                  </span>
                </div>
                <div class="flex items-center gap-1.5 shrink-0">
                  {#if img.size > 0}
                    <span
                      class="font-mono text-[10.5px] tabular-nums"
                      style="color: var(--text-muted);"
                    >
                      {formatBytes(img.size)}
                    </span>
                  {/if}
                  <button
                    type="button"
                    class="p-1 rounded cursor-pointer studio-row-hover"
                    style="color: var(--text-muted);"
                    title={i18n.locale === 'vi' ? 'Đẩy lên' : 'Move up'}
                    onclick={() => workspace.moveVisualImage(img.abs_path, -1)}
                  >
                    <ArrowUp size={12} />
                  </button>
                  <button
                    type="button"
                    class="p-1 rounded cursor-pointer studio-row-hover"
                    style="color: var(--text-muted);"
                    title={i18n.locale === 'vi' ? 'Đẩy xuống' : 'Move down'}
                    onclick={() => workspace.moveVisualImage(img.abs_path, 1)}
                  >
                    <ArrowDown size={12} />
                  </button>
                  <button
                    type="button"
                    class="p-1 rounded cursor-pointer studio-row-hover"
                    style="color: var(--danger);"
                    title={i18n.locale === 'vi' ? 'Bỏ ảnh này' : 'Remove image'}
                    onclick={() => workspace.removeVisualImage(img.abs_path)}
                  >
                    <Trash2 size={12} />
                  </button>
                </div>
              </div>

              {#if img.selected}
                <input
                  type="text"
                  spellcheck="false"
                  class="studio-input text-xs py-1 px-2"
                  placeholder={i18n.locale === 'vi'
                    ? 'Ghi chú ngắn cho trang PDF (tùy chọn)...'
                    : 'Optional short caption note for this PDF page...'}
                  value={img.note}
                  oninput={(e) => workspace.updateVisualImageNote(img.abs_path, e.currentTarget.value)}
                />
              {/if}
            </div>
          {/each}
        {/if}
      </div>

      <div
        class="px-4 py-3 border-t flex flex-wrap items-center justify-between gap-3 shrink-0"
        style="border-color: var(--border-soft);"
      >
        <div class="flex flex-wrap items-center gap-2.5">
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

          <span class="text-xs font-mono tabular-nums" style="color: var(--text-muted);">
            {i18n.locale === 'vi'
              ? `${selectedCount} ảnh${selectedBytes > 0 ? ` (${formatBytes(selectedBytes)})` : ''}`
              : `${selectedCount} selected${selectedBytes > 0 ? ` (${formatBytes(selectedBytes)})` : ''}`}
          </span>
        </div>

        <div class="flex items-center gap-2">
          <button type="button" class="studio-btn text-xs" onclick={() => (open = false)}>
            {i18n.locale === 'vi' ? 'Đóng' : 'Close'}
          </button>
          <button
            type="button"
            class="studio-btn-primary text-xs flex items-center gap-1.5"
            disabled={selectedCount === 0 || exporting}
            onclick={handleGeneratePdf}
          >
            <FileOutput size={13} />
            <span>
              {i18n.locale === 'vi' ? 'Xuất VisualBundle.pdf' : 'Generate VisualBundle.pdf'}
            </span>
          </button>
        </div>
      </div>
    </div>
  </div>
{/if}
