<script lang="ts">
  import { fade, scale } from 'svelte/transition';
  import {
    X,
    ClipboardPaste,
    CheckCircle2,
    AlertCircle,
    HardDrive,
    FileCode2,
    ListTree,
    Trash2,
    Image,
  } from '@lucide/svelte';
  import {
    ipc,
    type FileEntry,
    type PathQueryMatchResult,
    type VisualImageMeta,
  } from '../../lib/ipc';
  import { workspace, formatBytes } from '../../lib/stores/workspace.svelte';
  import { i18n, t } from '../../lib/i18n.svelte';

  let {
    open = $bindable(false),
    mode = 'code',
  }: {
    open: boolean;
    mode?: 'code' | 'images';
  } = $props();

  const emptyResult = (): PathQueryMatchResult => ({
    matched_indices: [],
    disk_fallback_files: [],
    unmatched: [],
  });

  let fullInput = $state('');
  let outlineInput = $state('');
  let fullResult = $state<PathQueryMatchResult>(emptyResult());
  let outlineResult = $state<PathQueryMatchResult>(emptyResult());
  let imageMatches = $state<VisualImageMeta[]>([]);
  let imageUnmatched = $state<string[]>([]);
  let matchingFull = $state(false);
  let matchingOutline = $state(false);
  let applying = $state(false);

  const isImageMode = $derived(mode === 'images');

  $effect(() => {
    if (!open) return;
    const text = fullInput;
    const imgMode = isImageMode;
    if (!text.trim()) {
      fullResult = emptyResult();
      imageMatches = [];
      imageUnmatched = [];
      matchingFull = false;
      return;
    }
    let cancelled = false;
    const timer = setTimeout(async () => {
      matchingFull = true;
      try {
        if (imgMode) {
          const res = await ipc.executeBundleAction('resolve_visual_paths', 'allow', undefined, {
            visualQuery: text,
            visualLimit: 300,
          });
          if (!cancelled) {
            imageMatches = res.scanned_images ?? [];
            imageUnmatched = res.unmatched_paths ?? [];
          }
        } else {
          const res = await ipc.matchPathsQuery(text);
          if (!cancelled) fullResult = res;
        }
      } catch (e) {
        if (!cancelled) workspace.pushLog('error', String(e), true);
      } finally {
        if (!cancelled) matchingFull = false;
      }
    }, 160);
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  });

  $effect(() => {
    if (!open || isImageMode) return;
    const text = outlineInput;
    if (!text.trim()) {
      outlineResult = emptyResult();
      matchingOutline = false;
      return;
    }
    let cancelled = false;
    const timer = setTimeout(async () => {
      matchingOutline = true;
      try {
        const res = await ipc.matchPathsQuery(text);
        if (!cancelled) outlineResult = res;
      } catch (e) {
        if (!cancelled) workspace.pushLog('error', String(e), true);
      } finally {
        if (!cancelled) matchingOutline = false;
      }
    }, 160);
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  });

  interface ResolvedMatch {
    file: FileEntry;
    fromDisk: boolean;
  }

  const fullMatched = $derived.by<ResolvedMatch[]>(() => {
    const out: ResolvedMatch[] = [];
    const seen = new Set<string>();
    for (const idx of fullResult.matched_indices) {
      const f = workspace.files[idx];
      if (f && !seen.has(f.rel_path.toLowerCase())) {
        seen.add(f.rel_path.toLowerCase());
        out.push({ file: f, fromDisk: false });
      }
    }
    for (const df of fullResult.disk_fallback_files) {
      if (!seen.has(df.rel_path.toLowerCase())) {
        seen.add(df.rel_path.toLowerCase());
        out.push({ file: df, fromDisk: true });
      }
    }
    return out;
  });

  const fullKeySet = $derived(new Set(fullMatched.map((m) => m.file.rel_path.toLowerCase())));

  const outlineMatched = $derived.by<
    (ResolvedMatch & { overriddenByFull: boolean; outlineSupported: boolean })[]
  >(() => {
    const out: (ResolvedMatch & { overriddenByFull: boolean; outlineSupported: boolean })[] = [];
    const seen = new Set<string>();
    for (const idx of outlineResult.matched_indices) {
      const f = workspace.files[idx];
      if (f && !seen.has(f.rel_path.toLowerCase())) {
        const key = f.rel_path.toLowerCase();
        seen.add(key);
        out.push({
          file: f,
          fromDisk: false,
          overriddenByFull: fullKeySet.has(key),
          outlineSupported: f.outline_supported,
        });
      }
    }
    for (const df of outlineResult.disk_fallback_files) {
      const key = df.rel_path.toLowerCase();
      if (!seen.has(key)) {
        seen.add(key);
        out.push({
          file: df,
          fromDisk: true,
          overriddenByFull: fullKeySet.has(key),
          outlineSupported: df.outline_supported,
        });
      }
    }
    return out;
  });

  const effectiveOutlineCount = $derived(
    outlineMatched.filter((m) => !m.overriddenByFull && m.outlineSupported).length
  );

  const unsupportedOutlineCount = $derived(
    outlineMatched.filter((m) => !m.overriddenByFull && !m.outlineSupported).length
  );

  const totalActionable = $derived(
    isImageMode ? imageMatches.length : fullMatched.length + effectiveOutlineCount
  );

  async function pasteClipboardTo(slot: 'full' | 'outline') {
    if (isImageMode && slot === 'outline') return;
    let raw = '';
    try {
      raw = await ipc.readClipboard();
    } catch {
      try {
        raw = await navigator.clipboard.readText();
      } catch {
        workspace.pushLog('warning', t('pastePaths.clipboardFallback'), true);
        return;
      }
    }
    const trimmed = raw.trim();
    if (!trimmed) {
      workspace.pushLog('warning', t('pastePaths.clipboardEmpty'), true);
      return;
    }
    if (slot === 'full') {
      fullInput = fullInput.trim() ? `${fullInput.trim()}\n${trimmed}` : trimmed;
    } else {
      outlineInput = outlineInput.trim() ? `${outlineInput.trim()}\n${trimmed}` : trimmed;
    }
  }

  function clearAll() {
    fullInput = '';
    outlineInput = '';
    fullResult = emptyResult();
    outlineResult = emptyResult();
    imageMatches = [];
    imageUnmatched = [];
  }

  async function applySelection(replaceExisting: boolean) {
    if (totalActionable === 0 || applying) return;
    applying = true;
    try {
      if (isImageMode) {
        if (replaceExisting) {
          workspace.replaceVisualSelectionWithMetas(imageMatches);
        } else {
          workspace.setVisualMetasSelected(imageMatches, true);
        }
        workspace.pushLog(
          'success',
          i18n.locale === 'vi'
            ? `Đã áp dụng ${imageMatches.length} ảnh (${replaceExisting ? 'thay thế' : 'cộng thêm'}).`
            : `Applied ${imageMatches.length} image(s) (${replaceExisting ? 'replaced' : 'added'}).`,
          true
        );
        open = false;
        return;
      }

      const prevModes = new Map<string, [boolean, boolean]>();
      for (const f of workspace.files) {
        prevModes.set(f.rel_path.toLowerCase(), [f.selected, f.outline_selected]);
      }

      const fullSet = new Set(fullMatched.map((m) => m.file.rel_path.toLowerCase()));
      const outlineSet = new Set(
        outlineMatched
          .filter((m) => !m.overriddenByFull && m.outlineSupported)
          .map((m) => m.file.rel_path.toLowerCase())
      );

      let workingFiles = workspace.files;
      const fallbackPaths: string[] = [];
      for (const df of fullResult.disk_fallback_files) fallbackPaths.push(df.rel_path);
      for (const df of outlineResult.disk_fallback_files) fallbackPaths.push(df.rel_path);

      if (fallbackPaths.length > 0) {
        const snapWithDisk = await ipc.applyPathQuerySelection(fallbackPaths.join('\n'), false);
        workingFiles = snapWithDisk.files;
      }

      const updates: [string, boolean, boolean][] = [];
      for (const f of workingFiles) {
        const key = f.rel_path.toLowerCase();
        if (fullSet.has(key)) {
          updates.push([f.rel_path, true, false]);
        } else if (outlineSet.has(key)) {
          updates.push([f.rel_path, false, true]);
        } else if (replaceExisting) {
          updates.push([f.rel_path, false, false]);
        } else {
          const prev = prevModes.get(key);
          if (prev) {
            updates.push([f.rel_path, prev[0], prev[1]]);
          } else {
            updates.push([f.rel_path, false, false]);
          }
        }
      }

      const finalSnap = await ipc.updateFileModes(updates);
      workspace.applySnapshot(finalSnap);

      const parts: string[] = [];
      if (fullSet.size > 0) parts.push(`${fullSet.size} ${t('tree.modeFull')}`);
      if (outlineSet.size > 0) parts.push(`${outlineSet.size} ${t('tree.modeOutline')}`);
      workspace.pushLog(
        'success',
        t('pastePaths.appliedLog', {
          parts: parts.join(' + '),
          mode: replaceExisting ? t('pastePaths.modeReplaced') : t('pastePaths.modeAdded'),
        }),
        true
      );
      open = false;
    } catch (e) {
      workspace.pushLog('error', String(e), true);
    } finally {
      applying = false;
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
    transition:fade={{ duration: 120 }}
    class="studio-backdrop fixed inset-0 z-50 flex items-center justify-center p-4"
  >
    <div
      transition:scale={{ start: 0.98, duration: 140 }}
      class="studio-modal w-full max-w-5xl max-h-[88vh] p-5 flex flex-col gap-4 overflow-hidden"
    >
      <div class="flex items-start justify-between gap-3 shrink-0">
        <div>
          <h2 class="text-sm font-bold tracking-tight">
            {isImageMode
              ? i18n.locale === 'vi'
                ? 'Chọn Ảnh Theo Đường Dẫn (Gom PDF)'
                : 'Select Images By Path (Visual PDF)'
              : t('pastePaths.title')}
          </h2>
          <p class="text-xs mt-0.5" style="color: var(--text-muted);">
            {isImageMode
              ? i18n.locale === 'vi'
                ? 'Dán đường dẫn ảnh, thư mục kết quả hoặc mẫu glob (vd: runs/classify/animals_yolov8n/*.png) vào Ô 1.'
                : 'Paste image paths, result folders, or globs (e.g. runs/classify/animals_yolov8n/*.png) into Slot 1.'
              : t('pastePaths.subtitle')}
          </p>
        </div>
        <button
          type="button"
          class="studio-btn-ghost p-1"
          onclick={() => (open = false)}
          title={t('patch.close')}
        >
          <X size={15} />
        </button>
      </div>

      <div class="grid grid-cols-1 lg:grid-cols-2 gap-3.5 flex-1 min-h-0 overflow-hidden">
        <section
          class="rounded-xl border p-3 flex flex-col gap-2.5 min-h-0"
          style="background: var(--bg-panel); border-color: {isImageMode
            ? 'var(--teal-border)'
            : 'var(--accent-border)'};"
        >
          <div class="flex items-center justify-between gap-2 shrink-0">
            <div class="flex items-center gap-2 min-w-0">
              <div
                class="w-6 h-6 rounded-md flex items-center justify-center shrink-0"
                style="background: {isImageMode
                  ? 'var(--teal-bg)'
                  : 'var(--accent-bg)'}; color: {isImageMode ? 'var(--teal)' : 'var(--accent-fg)'};"
              >
                {#if isImageMode}
                  <Image size={13} />
                {:else}
                  <FileCode2 size={13} />
                {/if}
              </div>
              <div class="min-w-0">
                <div class="text-xs font-bold flex items-center gap-1.5">
                  <span>
                    {isImageMode
                      ? i18n.locale === 'vi'
                        ? 'Ô 1 · Đường Dẫn Ảnh (PDF)'
                        : 'Slot 1 · Image Paths (PDF)'
                      : t('pastePaths.slot1Title')}
                  </span>
                  <span
                    class="px-1.5 py-0 rounded text-[10px] font-semibold"
                    style="background: {isImageMode
                      ? 'var(--teal-bg)'
                      : 'var(--accent-bg)'}; color: {isImageMode
                      ? 'var(--teal)'
                      : 'var(--accent-fg)'};"
                  >
                    {t('pastePaths.slot1Badge')}
                  </span>
                </div>
                <div class="text-[11px]" style="color: var(--text-muted);">
                  {isImageMode
                    ? i18n.locale === 'vi'
                      ? 'Ảnh khớp sẽ được đưa vào WWtxt/VisualBundle.pdf'
                      : 'Matched images will be included in WWtxt/VisualBundle.pdf'
                    : t('pastePaths.slot1Desc')}
                </div>
              </div>
            </div>

            <div class="flex items-center gap-1 shrink-0">
              <button
                type="button"
                class="studio-btn text-[11px] py-1 px-2 flex items-center gap-1"
                onclick={() => pasteClipboardTo('full')}
              >
                <ClipboardPaste size={12} />
                <span>{t('pastePaths.paste')}</span>
              </button>
              {#if fullInput}
                <button
                  type="button"
                  class="studio-btn-ghost p-1"
                  title={t('pastePaths.clearSlot1')}
                  onclick={() => (fullInput = '')}
                >
                  <Trash2 size={12} />
                </button>
              {/if}
            </div>
          </div>

          <div class="flex flex-wrap items-center gap-1.5 text-[11px] shrink-0 tabular-nums">
            <span
              class="px-2 py-0.5 rounded-full font-semibold"
              style="background: {isImageMode
                ? 'var(--teal-bg)'
                : 'var(--accent-bg)'}; color: {isImageMode ? 'var(--teal)' : 'var(--accent-fg)'};"
            >
              {t('pastePaths.matched', {
                count: isImageMode ? imageMatches.length : fullMatched.length,
              })}
            </span>
            {#if !isImageMode && fullResult.disk_fallback_files.length > 0}
              <span
                class="px-2 py-0.5 rounded-full font-semibold inline-flex items-center gap-1"
                style="background: var(--teal-bg); color: var(--teal);"
              >
                <HardDrive size={10} />
                {t('pastePaths.fromDisk', { count: fullResult.disk_fallback_files.length })}
              </span>
            {/if}
            {#if (isImageMode ? imageUnmatched.length : fullResult.unmatched.length) > 0}
              <span
                class="px-2 py-0.5 rounded-full font-semibold"
                style="background: var(--danger-bg); color: var(--danger);"
              >
                {t('pastePaths.unmatched', {
                  count: isImageMode ? imageUnmatched.length : fullResult.unmatched.length,
                })}
              </span>
            {/if}
            {#if matchingFull}
              <span style="color: var(--text-muted);">{t('pastePaths.matching')}</span>
            {/if}
          </div>

          <textarea
            rows="6"
            spellcheck="false"
            autocomplete="off"
            class="studio-input font-mono text-[11.5px] resize-none w-full p-2.5 shrink-0"
            placeholder={isImageMode
              ? 'runs/classify/animals_yolov8n/results.png\nruns/classify/animals_yolov8n/*.png'
              : 'src/main.rs\napps/desktop/ui/src/App.svelte\n├── patch_engine.rs'}
            bind:value={fullInput}
          ></textarea>

          <div
            class="flex-1 min-h-28 max-h-44 overflow-y-auto rounded-lg border p-2 font-mono text-[11px] flex flex-col gap-1"
            style="background: var(--bg-canvas); border-color: var(--border-soft);"
          >
            {#if isImageMode}
              {#each imageMatches as item (item.abs_path)}
                <div class="flex items-center justify-between gap-2" style="color: var(--teal);">
                  <span class="truncate flex items-center gap-1.5">
                    <CheckCircle2 size={11} class="shrink-0" />
                    <span class="truncate">{item.rel_path}</span>
                  </span>
                  <span class="text-[10.5px] shrink-0 tabular-nums" style="color: var(--text-muted);">
                    {formatBytes(item.size)}
                  </span>
                </div>
              {/each}
              {#if imageUnmatched.length > 0}
                {#if imageMatches.length > 0}
                  <div class="my-1 border-t" style="border-color: var(--border-soft);"></div>
                {/if}
                {#each imageUnmatched as miss}
                  <div class="flex items-center gap-1.5 truncate" style="color: var(--danger);">
                    <AlertCircle size={11} class="shrink-0" />
                    <span class="truncate">{miss}</span>
                  </div>
                {/each}
              {/if}
              {#if imageMatches.length === 0 && imageUnmatched.length === 0}
                <div class="m-auto text-center font-sans text-[11.5px]" style="color: var(--text-muted);">
                  {i18n.locale === 'vi'
                    ? 'Các ảnh khớp sẽ hiện ở đây.'
                    : 'Matched images appear here.'}
                </div>
              {/if}
            {:else}
              {#each fullMatched as item (item.file.rel_path)}
                <div
                  class="flex items-center justify-between gap-2"
                  style="color: {item.fromDisk ? 'var(--teal)' : 'var(--success)'};"
                >
                  <span class="truncate flex items-center gap-1.5">
                    {#if item.fromDisk}
                      <HardDrive size={11} class="shrink-0" />
                    {:else}
                      <CheckCircle2 size={11} class="shrink-0" />
                    {/if}
                    <span class="truncate">{item.file.rel_path}</span>
                  </span>
                  <span class="text-[10.5px] shrink-0 tabular-nums" style="color: var(--text-muted);">
                    {formatBytes(item.file.size)}
                  </span>
                </div>
              {/each}

              {#if fullResult.unmatched.length > 0}
                {#if fullMatched.length > 0}
                  <div class="my-1 border-t" style="border-color: var(--border-soft);"></div>
                {/if}
                {#each fullResult.unmatched as miss}
                  <div class="flex items-center gap-1.5 truncate" style="color: var(--danger);">
                    <AlertCircle size={11} class="shrink-0" />
                    <span class="truncate">{miss}</span>
                  </div>
                {/each}
              {/if}

              {#if fullMatched.length === 0 && fullResult.unmatched.length === 0}
                <div class="m-auto text-center font-sans text-[11.5px]" style="color: var(--text-muted);">
                  {t('pastePaths.slot1Empty')}
                </div>
              {/if}
            {/if}
          </div>
        </section>

        <section
          class="rounded-xl border p-3 flex flex-col gap-2.5 min-h-0 transition-opacity"
          style="background: var(--bg-panel); border-color: {isImageMode
            ? 'var(--border-soft)'
            : 'var(--teal-border)'}; opacity: {isImageMode ? 0.45 : 1};"
        >
          <div class="flex items-center justify-between gap-2 shrink-0">
            <div class="flex items-center gap-2 min-w-0">
              <div
                class="w-6 h-6 rounded-md flex items-center justify-center shrink-0"
                style="background: var(--teal-bg); color: var(--teal);"
              >
                <ListTree size={13} />
              </div>
              <div class="min-w-0">
                <div class="text-xs font-bold flex items-center gap-1.5">
                  <span>{t('pastePaths.slot2Title')}</span>
                  <span
                    class="px-1.5 py-0 rounded text-[10px] font-semibold"
                    style="background: var(--bg-elevated); color: var(--text-muted);"
                  >
                    {isImageMode
                      ? i18n.locale === 'vi'
                        ? 'Không áp dụng cho ảnh'
                        : 'Disabled for images'
                      : t('pastePaths.slot2Badge')}
                  </span>
                </div>
                <div class="text-[11px]" style="color: var(--text-muted);">
                  {isImageMode
                    ? i18n.locale === 'vi'
                      ? 'Ảnh không có khung hàm/class nên ô này bị tắt.'
                      : 'Images do not have symbol outlines, so this slot is disabled.'
                    : t('pastePaths.slot2Desc')}
                </div>
              </div>
            </div>

            <div class="flex items-center gap-1 shrink-0">
              <button
                type="button"
                class="studio-btn text-[11px] py-1 px-2 flex items-center gap-1 disabled:opacity-40 disabled:cursor-not-allowed"
                disabled={isImageMode}
                onclick={() => pasteClipboardTo('outline')}
              >
                <ClipboardPaste size={12} />
                <span>{t('pastePaths.paste')}</span>
              </button>
              {#if !isImageMode && outlineInput}
                <button
                  type="button"
                  class="studio-btn-ghost p-1"
                  title={t('pastePaths.clearSlot2')}
                  onclick={() => (outlineInput = '')}
                >
                  <Trash2 size={12} />
                </button>
              {/if}
            </div>
          </div>

          <div class="flex flex-wrap items-center gap-1.5 text-[11px] shrink-0 tabular-nums">
            <span
              class="px-2 py-0.5 rounded-full font-semibold"
              style="background: var(--teal-bg); color: var(--teal);"
            >
              {t('pastePaths.ready', { count: isImageMode ? 0 : effectiveOutlineCount })}
            </span>
            {#if !isImageMode && unsupportedOutlineCount > 0}
              <span
                class="px-2 py-0.5 rounded-full font-semibold"
                style="background: var(--warning-bg); color: var(--warning);"
                title={t('pastePaths.noOutlineTip')}
              >
                {t('pastePaths.noOutline', { count: unsupportedOutlineCount })}
              </span>
            {/if}
            {#if !isImageMode && outlineResult.unmatched.length > 0}
              <span
                class="px-2 py-0.5 rounded-full font-semibold"
                style="background: var(--danger-bg); color: var(--danger);"
              >
                {t('pastePaths.unmatched', { count: outlineResult.unmatched.length })}
              </span>
            {/if}
            {#if !isImageMode && matchingOutline}
              <span style="color: var(--text-muted);">{t('pastePaths.matching')}</span>
            {/if}
          </div>

          <textarea
            rows="6"
            spellcheck="false"
            autocomplete="off"
            disabled={isImageMode}
            class="studio-input font-mono text-[11.5px] resize-none w-full p-2.5 shrink-0 disabled:cursor-not-allowed"
            placeholder={isImageMode
              ? i18n.locale === 'vi'
                ? 'Không khả dụng ở chế độ Gom ảnh PDF.'
                : 'Not available in Image PDF mode.'
              : 'crates/smartpatch-core/src/bundler.rs\ncrates/smartpatch-core/src/history.rs'}
            bind:value={outlineInput}
          ></textarea>

          <div
            class="flex-1 min-h-28 max-h-44 overflow-y-auto rounded-lg border p-2 font-mono text-[11px] flex flex-col gap-1"
            style="background: var(--bg-canvas); border-color: var(--border-soft);"
          >
            {#if isImageMode}
              <div class="m-auto text-center font-sans text-[11.5px]" style="color: var(--text-muted);">
                {i18n.locale === 'vi'
                  ? 'Ảnh không có ngữ cảnh khung mã — chỉ cần dán danh sách ảnh ở Ô 1.'
                  : 'Images have no code outline context — paste image paths in Slot 1.'}
              </div>
            {:else}
              {#each outlineMatched as item (item.file.rel_path)}
                <div
                  class="flex items-center justify-between gap-2"
                  style="color: {item.overriddenByFull
                    ? 'var(--text-muted)'
                    : item.outlineSupported
                      ? 'var(--teal)'
                      : 'var(--warning)'};"
                >
                  <span class="truncate flex items-center gap-1.5">
                    {#if item.fromDisk}
                      <HardDrive size={11} class="shrink-0" />
                    {:else if item.outlineSupported}
                      <CheckCircle2 size={11} class="shrink-0" />
                    {:else}
                      <AlertCircle size={11} class="shrink-0" />
                    {/if}
                    <span class="truncate">{item.file.rel_path}</span>
                  </span>
                  <span class="text-[10px] font-sans shrink-0" style="color: var(--text-muted);">
                    {#if item.overriddenByFull}
                      {t('pastePaths.inSlot1')}
                    {:else if !item.outlineSupported}
                      {t('pastePaths.unsupported')}
                    {:else}
                      {formatBytes(item.file.size)}
                    {/if}
                  </span>
                </div>
              {/each}

              {#if outlineResult.unmatched.length > 0}
                {#if outlineMatched.length > 0}
                  <div class="my-1 border-t" style="border-color: var(--border-soft);"></div>
                {/if}
                {#each outlineResult.unmatched as miss}
                  <div class="flex items-center gap-1.5 truncate" style="color: var(--danger);">
                    <AlertCircle size={11} class="shrink-0" />
                    <span class="truncate">{miss}</span>
                  </div>
                {/each}
              {/if}

              {#if outlineMatched.length === 0 && outlineResult.unmatched.length === 0}
                <div class="m-auto text-center font-sans text-[11.5px]" style="color: var(--text-muted);">
                  {t('pastePaths.slot2Empty')}
                </div>
              {/if}
            {/if}
          </div>
        </section>
      </div>

      <div
        class="pt-3 border-t flex flex-wrap items-center justify-between gap-3 shrink-0"
        style="border-color: var(--border-soft);"
      >
        <div class="flex items-center gap-2 text-xs">
          <button
            type="button"
            class="studio-btn-ghost text-xs"
            disabled={!fullInput && !outlineInput}
            onclick={clearAll}
          >
            {t('pastePaths.clearBoth')}
          </button>
          <span class="tabular-nums" style="color: var(--text-muted);">
            {#if isImageMode}
              {t('pastePaths.summary')}
              <strong style="color: var(--teal);">
                {imageMatches.length} {i18n.locale === 'vi' ? 'Ảnh' : 'Images'}
              </strong>
            {:else}
              {t('pastePaths.summary')}
              <strong style="color: var(--text-primary);">{fullMatched.length} {t('tree.modeFull')}</strong>
              +
              <strong style="color: var(--teal);">{effectiveOutlineCount} {t('tree.modeOutline')}</strong>
            {/if}
          </span>
        </div>

        <div class="flex items-center gap-2">
          <button type="button" class="studio-btn-ghost" onclick={() => (open = false)}>
            {t('pastePaths.cancel')}
          </button>
          <button
            type="button"
            class="studio-btn"
            disabled={totalActionable === 0 || applying}
            onclick={() => applySelection(false)}
          >
            {t('pastePaths.addToSelection')}
          </button>
          <button
            type="button"
            class="studio-btn-primary"
            disabled={totalActionable === 0 || applying}
            onclick={() => applySelection(true)}
          >
            {isImageMode
              ? i18n.locale === 'vi'
                ? `Chỉ chọn ${totalActionable} ảnh này`
                : `Apply ${totalActionable} Image(s) Only`
              : t('pastePaths.applyOnly', { count: totalActionable })}
          </button>
        </div>
      </div>
    </div>
  </div>
{/if}
