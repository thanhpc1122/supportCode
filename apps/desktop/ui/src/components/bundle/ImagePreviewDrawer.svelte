<script lang="ts">
  import {
    X,
    Image,
    Maximize2,
    Minimize2,
    ZoomIn,
    ZoomOut,
    RefreshCw,
  } from '@lucide/svelte';
  import { ipc, type VisualImageMeta } from '../../lib/ipc';
  import { workspace } from '../../lib/stores/workspace.svelte';
  import { i18n } from '../../lib/i18n.svelte';

  let {
    image,
    expanded = false,
    onToggleExpand,
    onClose,
  }: {
    image: VisualImageMeta;
    expanded?: boolean;
    onToggleExpand: () => void;
    onClose: () => void;
  } = $props();

  let loading = $state(false);
  let error = $state<string | null>(null);
  let dataUrl = $state<string | null>(null);
  let zoomFull = $state(false);

  const selectedEntry = $derived(
    workspace.visualImages.find(
      (v) => v.abs_path.toLowerCase() === image.abs_path.toLowerCase() && v.selected
    ) ?? null
  );
  const isSelected = $derived(Boolean(selectedEntry));

  $effect(() => {
    const absPath = image.abs_path;
    let cancelled = false;
    loading = true;
    error = null;
    dataUrl = null;
    zoomFull = false;

    ipc
      .executeBundleAction('preview_visual_image', 'allow', undefined, {
        visualQuery: absPath,
      })
      .then((res) => {
        if (cancelled) return;
        dataUrl = res.preview_data_url ?? null;
        if (!dataUrl) {
          error = i18n.locale === 'vi' ? 'Không thể tải ảnh xem trước.' : 'Unable to load preview.';
        }
      })
      .catch((e) => {
        if (!cancelled) error = String(e);
      })
      .finally(() => {
        if (!cancelled) loading = false;
      });

    return () => {
      cancelled = true;
    };
  });
</script>

<div class="studio-card flex flex-col h-full min-w-0 overflow-hidden">
  <div
    class="px-3 py-2 border-b flex items-center justify-between gap-2 shrink-0"
    style="border-color: var(--border-soft);"
  >
    <div class="flex items-center gap-2 min-w-0">
      <Image size={14} class="shrink-0" style="color: var(--teal);" />
      <div class="min-w-0">
        <div class="font-mono text-xs font-semibold truncate" title={image.rel_path}>
          {image.filename}
        </div>
        <div class="font-mono text-[10.5px] truncate" style="color: var(--text-muted);">
          {image.rel_path}
        </div>
      </div>
    </div>

    <div class="flex items-center gap-1.5 shrink-0">
      <div
        class="inline-flex rounded-md border overflow-hidden text-[10.5px] font-semibold"
        style="border-color: var(--border-soft); background: var(--bg-canvas);"
      >
        <button
          type="button"
          class="px-2 py-0.5 cursor-pointer transition-colors"
          style={isSelected
            ? 'background: var(--teal); color: var(--teal-contrast);'
            : 'color: var(--text-muted);'}
          onclick={() => workspace.setVisualMetaSelected(image, true)}
        >
          {i18n.locale === 'vi' ? 'Lấy' : 'In PDF'}
        </button>
        <button
          type="button"
          class="px-2 py-0.5 cursor-pointer transition-colors"
          style={!isSelected
            ? 'background: var(--bg-elevated); color: var(--text-secondary);'
            : 'color: var(--text-muted);'}
          onclick={() => workspace.setVisualMetaSelected(image, false)}
        >
          {i18n.locale === 'vi' ? 'Tắt' : 'Off'}
        </button>
      </div>

      <button
        type="button"
        class="p-1.5 rounded-md cursor-pointer studio-row-hover"
        style="color: var(--text-secondary);"
        title={zoomFull
          ? i18n.locale === 'vi'
            ? 'Thu vừa khung'
            : 'Fit to pane'
          : i18n.locale === 'vi'
            ? 'Phóng 100%'
            : 'Zoom 100%'}
        onclick={() => (zoomFull = !zoomFull)}
      >
        {#if zoomFull}
          <ZoomOut size={13} />
        {:else}
          <ZoomIn size={13} />
        {/if}
      </button>

      <button
        type="button"
        class="p-1.5 rounded-md cursor-pointer studio-row-hover"
        style="color: var(--text-secondary);"
        title={expanded
          ? i18n.locale === 'vi'
            ? 'Thu gọn khung xem trước'
            : 'Restore split width'
          : i18n.locale === 'vi'
            ? 'Mở rộng khung xem trước'
            : 'Expand preview pane'}
        onclick={onToggleExpand}
      >
        {#if expanded}
          <Minimize2 size={13} />
        {:else}
          <Maximize2 size={13} />
        {/if}
      </button>

      <button
        type="button"
        class="p-1.5 rounded-md cursor-pointer studio-row-hover"
        style="color: var(--text-muted);"
        title={i18n.locale === 'vi' ? 'Đóng xem trước' : 'Close preview'}
        onclick={onClose}
      >
        <X size={14} />
      </button>
    </div>
  </div>

  <div
    class="flex-1 min-h-0 overflow-auto p-3 flex items-center justify-center"
    style="background: var(--bg-canvas);"
  >
    {#if loading}
      <div class="flex items-center gap-2 text-xs" style="color: var(--text-muted);">
        <RefreshCw size={14} class="animate-spin" />
        <span>{i18n.locale === 'vi' ? 'Đang tải ảnh...' : 'Loading image...'}</span>
      </div>
    {:else if error}
      <div class="text-xs text-center px-4" style="color: var(--danger);">{error}</div>
    {:else if dataUrl}
      <button
        type="button"
        class="cursor-zoom-in border-0 bg-transparent p-0 {zoomFull
          ? 'cursor-zoom-out'
          : 'max-w-full max-h-full flex items-center justify-center'}"
        onclick={() => (zoomFull = !zoomFull)}
      >
        <img
          src={dataUrl}
          alt={image.rel_path}
          class="rounded-md shadow-sm {zoomFull
            ? 'max-w-none'
            : 'max-w-full max-h-full object-contain'}"
        />
      </button>
    {/if}
  </div>

  {#if selectedEntry}
    <div
      class="px-3 py-2 border-t flex items-center gap-2 shrink-0"
      style="border-color: var(--border-soft);"
    >
      <span class="text-[11px] font-medium shrink-0" style="color: var(--text-muted);">
        {i18n.locale === 'vi' ? 'Ghi chú PDF:' : 'PDF Note:'}
      </span>
      <input
        type="text"
        spellcheck="false"
        class="studio-input flex-1 text-xs py-1 px-2"
        placeholder={i18n.locale === 'vi'
          ? 'Chú thích ngắn cho AI về ảnh này (tùy chọn)...'
          : 'Short caption for AI on this PDF page (optional)...'}
        value={selectedEntry.note}
        oninput={(e) => workspace.updateVisualImageNote(image.abs_path, e.currentTarget.value)}
      />
    </div>
  {/if}
</div>
