<script lang="ts">
  import type { FileEntry, VisualImageMeta } from '../../lib/ipc';
  import { workspace } from '../../lib/stores/workspace.svelte';
  import TokenBudgetBar from '../TokenBudgetBar.svelte';
  import FileTree from './FileTree.svelte';
  import ImageTree from './ImageTree.svelte';
  import FilePreviewDrawer from './FilePreviewDrawer.svelte';
  import ImagePreviewDrawer from './ImagePreviewDrawer.svelte';
  import PathPasteModal from './PathPasteModal.svelte';

  let previewFile = $state<FileEntry | null>(null);
  let previewImage = $state<VisualImageMeta | null>(null);
  let showPathPaste = $state(false);

  let splitContainer = $state<HTMLDivElement | null>(null);
  let leftPct = $state(54);
  let dragging = $state(false);
  let expandedPreview = $state(false);

  const hasPreview = $derived(
    workspace.bundleViewMode === 'images' ? Boolean(previewImage) : Boolean(previewFile)
  );

  function startResize(e: PointerEvent) {
    e.preventDefault();
    dragging = true;
    expandedPreview = false;
  }

  function handlePointerMove(e: PointerEvent) {
    if (!dragging || !splitContainer) return;
    const rect = splitContainer.getBoundingClientRect();
    if (rect.width <= 0) return;
    const next = ((e.clientX - rect.left) / rect.width) * 100;
    leftPct = Math.max(26, Math.min(76, Math.round(next * 10) / 10));
  }

  function stopResize() {
    dragging = false;
  }

  function toggleExpandPreview() {
    expandedPreview = !expandedPreview;
    leftPct = expandedPreview ? 28 : 54;
  }
</script>

<svelte:window onpointermove={handlePointerMove} onpointerup={stopResize} />

<div class="h-full flex flex-col gap-2.5 min-h-0 {dragging ? 'select-none cursor-col-resize' : ''}">
  <TokenBudgetBar onOpenPathPaste={() => (showPathPaste = true)} />

  <div bind:this={splitContainer} class="flex-1 min-h-0 flex flex-col lg:flex-row gap-2 lg:gap-0">
    <div
      class="min-h-0 min-w-0 flex-1"
      style={hasPreview ? `flex: 0 0 ${leftPct}%;` : ''}
    >
      {#if workspace.bundleViewMode === 'images'}
        <ImageTree
          previewPath={previewImage?.abs_path ?? null}
          onSelectPreview={(meta) => {
            if (previewImage?.abs_path === meta.abs_path) {
              previewImage = null;
            } else {
              previewImage = meta;
            }
          }}
        />
      {:else}
        <FileTree
          previewPath={previewFile?.rel_path ?? null}
          onSelectPreview={(f) => {
            if (previewFile?.rel_path === f.rel_path) {
              previewFile = null;
            } else {
              previewFile = f;
            }
          }}
        />
      {/if}
    </div>

    {#if hasPreview}
      <div
        role="separator"
        aria-orientation="vertical"
        title="Drag to resize"
        class="hidden lg:flex w-2.5 shrink-0 items-center justify-center cursor-col-resize group"
        onpointerdown={startResize}
      >
        <div
          class="w-1 h-12 rounded-full transition-colors"
          style="background: {dragging ? 'var(--teal)' : 'var(--border-strong)'};"
        ></div>
      </div>

      <div class="min-h-0 min-w-0 flex-1">
        {#if workspace.bundleViewMode === 'images' && previewImage}
          <ImagePreviewDrawer
            image={previewImage}
            expanded={expandedPreview}
            onToggleExpand={toggleExpandPreview}
            onClose={() => (previewImage = null)}
          />
        {:else if previewFile}
          <FilePreviewDrawer
            relPath={previewFile.rel_path}
            outlineSupported={previewFile.outline_supported}
            onClose={() => (previewFile = null)}
          />
        {/if}
      </div>
    {/if}
  </div>

  <PathPasteModal bind:open={showPathPaste} mode={workspace.bundleViewMode} />
</div>
