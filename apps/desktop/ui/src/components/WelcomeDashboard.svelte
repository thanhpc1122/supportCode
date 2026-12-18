<script lang="ts">
  import { FolderOpen, Layers, FileDiff, History, ArrowRight } from '@lucide/svelte';
  import { workspace } from '../lib/stores/workspace.svelte';
  import { t } from '../lib/i18n.svelte';
</script>

<div class="h-full overflow-y-auto px-6 py-10 flex flex-col items-center">
  <div class="w-full max-w-4xl flex flex-col gap-8">
    <div class="text-center flex flex-col items-center gap-3 pt-2">
      <svg viewBox="0 0 48 48" class="w-12 h-12 mb-1" aria-hidden="true">
        <circle cx="24" cy="24" r="22" fill="#0b0b0e" stroke="var(--teal)" stroke-width="1.6" />
        <path
          d="M24 2 A22 22 0 0 1 24 46 A11 11 0 0 1 24 24 A11 11 0 0 0 24 2 Z"
          fill="#f7f7f9"
        />
        <circle cx="24" cy="13" r="3.4" fill="#0b0b0e" />
        <circle cx="24" cy="35" r="3.4" fill="#f7f7f9" />
      </svg>

      <span
        class="px-3 py-1 rounded-full text-[11px] font-bold tracking-wider uppercase"
        style="background: var(--bg-elevated); color: var(--text-secondary); border: 1px solid var(--border-soft);"
      >
        {t('welcome.badge')}
      </span>
      <h1 class="text-2xl font-bold tracking-tight">
        {t('welcome.title')}
      </h1>
      <p class="text-xs sm:text-sm max-w-xl leading-relaxed" style="color: var(--text-secondary);">
        {t('welcome.subtitle')}
      </p>
      <button
        type="button"
        class="studio-btn-primary mt-2 px-5 py-2.5 text-[13px] flex items-center gap-2"
        onclick={() => workspace.openProjectDialog()}
      >
        <FolderOpen size={15} />
        <span>{t('welcome.openBtn')}</span>
      </button>
    </div>

    <div class="grid grid-cols-1 md:grid-cols-3 gap-3.5">
      <div class="studio-card p-4 flex flex-col gap-2">
        <div
          class="w-8 h-8 rounded-lg flex items-center justify-center border"
          style="background: var(--bg-elevated); color: var(--text-primary); border-color: var(--border-soft);"
        >
          <Layers size={15} />
        </div>
        <div class="font-semibold text-[13px]">{t('welcome.card1Title')}</div>
        <p class="text-xs leading-relaxed" style="color: var(--text-muted);">
          {t('welcome.card1Desc')}
        </p>
      </div>

      <div class="studio-card p-4 flex flex-col gap-2">
        <div
          class="w-8 h-8 rounded-lg flex items-center justify-center border"
          style="background: var(--bg-elevated); color: var(--text-primary); border-color: var(--border-soft);"
        >
          <FileDiff size={15} />
        </div>
        <div class="font-semibold text-[13px]">{t('welcome.card2Title')}</div>
        <p class="text-xs leading-relaxed" style="color: var(--text-muted);">
          {t('welcome.card2Desc')}
        </p>
      </div>

      <div class="studio-card p-4 flex flex-col gap-2">
        <div
          class="w-8 h-8 rounded-lg flex items-center justify-center border"
          style="background: var(--teal-bg); color: var(--teal); border-color: var(--teal-border);"
        >
          <History size={15} />
        </div>
        <div class="font-semibold text-[13px]">{t('welcome.card3Title')}</div>
        <p class="text-xs leading-relaxed" style="color: var(--text-muted);">
          {t('welcome.card3Desc')}
        </p>
      </div>
    </div>

    {#if workspace.config.recent_projects.length > 0}
      <div class="flex flex-col gap-2.5">
        <div
          class="text-[11px] font-semibold uppercase tracking-wider"
          style="color: var(--text-muted);"
        >
          {t('welcome.recentProjects')}
        </div>
        <div class="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
          {#each workspace.config.recent_projects as recent}
            {@const label = recent.replace(/\\/g, '/').split('/').filter(Boolean).pop() ?? recent}
            <button
              type="button"
              class="studio-card p-3.5 text-left flex items-center justify-between gap-3 cursor-pointer studio-row-hover"
              onclick={() => workspace.openProject(recent)}
            >
              <div class="min-w-0">
                <div class="font-semibold text-[13px] truncate">{label}</div>
                <div
                  class="text-[11px] font-mono truncate mt-0.5"
                  style="color: var(--text-muted);"
                >
                  {recent}
                </div>
              </div>
              <ArrowRight size={14} class="shrink-0" style="color: var(--text-secondary);" />
            </button>
          {/each}
        </div>
      </div>
    {/if}
  </div>
</div>
