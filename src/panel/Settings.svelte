<script lang="ts">
  import type { Snippet } from 'svelte';
  import Icon, { type IconName } from '../shared/Icon.svelte';
  import { t } from '../shared/i18n.svelte';
  import type { AppSettingsView } from '../shared/ipc.generated';
  import { getReducedMotion, native, publishActivity, setReducedMotion } from '../shared/visual-host';
  import { scenarios } from './demo';
  import AgentsTab from './AgentsTab.svelte';
  import DevicesTab from './DevicesTab.svelte';
  import ChatProvider from './ChatProvider.svelte';
  import Gallery from './Gallery.svelte';
  import ThemePicker from './ThemePicker.svelte';
  import McpTab from './McpTab.svelte';
  import MemoryTab from './MemoryTab.svelte';
  import ChatMemorySettings from './ChatMemorySettings.svelte';
  import ProjectsTab from './ProjectsTab.svelte';
  import Profiles from './Profiles.svelte';
  import type { ReviewApi } from './review-api';
  import ReviewSettings from './ReviewSettings.svelte';
  import Skills from './Skills.svelte';
  import SystemTab from './SystemTab.svelte';
  import VoiceTab from './VoiceTab.svelte';
  import TriggersTab from './TriggersTab.svelte';
  import RiskSettings from './RiskSettings.svelte';
  import BrowserSettings from './BrowserSettings.svelte';
  import ComputerSettings from './ComputerSettings.svelte';
  import ContactsSettings from './ContactsSettings.svelte';
  import ObservationSettings from './ObservationSettings.svelte';
  import BriefingSettings from './BriefingSettings.svelte';
  import WebSettings from './WebSettings.svelte';

  export type Tab = 'system' | 'voice' | 'provider' | 'agents' | 'memory' | 'projects' | 'triggers' | 'skills' | 'mcp' | 'avatar' | 'review' | 'profiles' | 'devices' | 'web';

  let { review, view, onchange, visible, reduced, initialTab = undefined, reviewTool, openConversation = undefined, openProjectChat = undefined }: {
    review: ReviewApi;
    view: AppSettingsView | undefined;
    onchange: (view: AppSettingsView) => void;
    visible: boolean;
    reduced: boolean;
    initialTab?: Tab;
    /** Herramienta de revisión de diffs, que vive en el host del panel. */
    reviewTool: Snippet;
    /** Abre una conversación en el chat (para ver de dónde salió una memoria). */
    openConversation?: (id: string) => void;
    /** Abre un chat en blanco de un proyecto. */
    openProjectChat?: (project: string) => void;
  } = $props();

  type TabInfo = { id: Tab; icon: IconName; native: boolean };
  // Fuera del host nativo solo tienen sentido las pestañas que no dependen de él.
  const all: TabInfo[] = [
    { id: 'system', icon: 'power', native: true },
    { id: 'voice', icon: 'mic', native: true },
    { id: 'provider', icon: 'cloud', native: true },
    { id: 'web', icon: 'search', native: true },
    { id: 'agents', icon: 'bot', native: true },
    { id: 'memory', icon: 'memory', native: true },
    { id: 'projects', icon: 'folder', native: true },
    { id: 'triggers', icon: 'clock', native: true },
    { id: 'skills', icon: 'book', native: true },
    { id: 'mcp', icon: 'plug', native: true },
    { id: 'avatar', icon: 'smile', native: false },
    { id: 'review', icon: 'review', native: false },
    { id: 'profiles', icon: 'users', native: true },
    { id: 'devices', icon: 'phone', native: true },
  ];
  const tabs = all.filter((tab) => native || !tab.native);

  // svelte-ignore state_referenced_locally
  let tab = $state<Tab>(initialTab ?? tabs[0].id);
  let manualMotion = $state(getReducedMotion());
  let heading = $state<HTMLHeadingElement>();
  let selectedScenario = $state(0);

  /** Solo en la demo del navegador: publica una pose para el avatar abierto en otra pestaña. */
  function previewScenario(index: number) {
    selectedScenario = index;
    void publishActivity(scenarios[index].activity);
  }

  $effect(() => {
    if (initialTab && tabs.some((candidate) => candidate.id === initialTab)) tab = initialTab;
  });

  const name = (id: Tab) => t(`tab.${id}`);

  /** Flechas, Inicio y Fin recorren las pestañas como en un tablist nativo. */
  function keys(event: KeyboardEvent) {
    const at = tabs.findIndex((candidate) => candidate.id === tab);
    const next = event.key === 'ArrowRight' ? at + 1 : event.key === 'ArrowLeft' ? at - 1
      : event.key === 'Home' ? 0 : event.key === 'End' ? tabs.length - 1 : undefined;
    if (next === undefined) return;
    event.preventDefault();
    tab = tabs[(next + tabs.length) % tabs.length].id;
    (event.currentTarget as HTMLElement).querySelector<HTMLElement>('[aria-selected="true"]')?.focus();
  }
</script>

<div class="settings-shell">
  <div class="tabs" role="tablist" aria-label={t('settings.title')} tabindex="-1" onkeydown={keys}>
    {#each tabs as item (item.id)}
      <button role="tab" class="icon-btn" id={`tab-${item.id}`} aria-selected={tab === item.id}
        aria-controls="tab-body" tabindex={tab === item.id ? 0 : -1}
        title={name(item.id)} aria-label={name(item.id)} data-testid={`settings-tab-${item.id}`}
        onclick={() => tab = item.id}>
        <Icon name={item.icon} />
      </button>
    {/each}
  </div>

  <div class="tab-body" id="tab-body" role="tabpanel" aria-labelledby={`tab-${tab}`}>
    <h1 tabindex="-1" bind:this={heading}>{name(tab)}</h1>
    {#if tab === 'system'}
      <SystemTab />
    {:else if tab === 'voice'}
      <VoiceTab />
    {:else if tab === 'provider'}
      <ChatProvider />
    {:else if tab === 'web'}
      <WebSettings />
    {:else if tab === 'review'}
      {@render reviewTool()}
      <ReviewSettings {review} {view} {onchange} />
    {:else if tab === 'avatar'}
      <section class="motion">
        <label class="check-label" for="reduce-motion">
          <input id="reduce-motion" type="checkbox" checked={manualMotion} onchange={(event) => {
            manualMotion = event.currentTarget.checked;
            setReducedMotion(manualMotion);
          }}/>
          {t('motion.reduced')}
        </label>
        <p class="help">{t('motion.help')}</p>
      </section>
      {#if !native}
        <section class="motion">
          <label for="scenario">{t('avatar.preview')}</label>
          <select id="scenario" value={selectedScenario} onchange={(event) => previewScenario(event.currentTarget.selectedIndex)}>
            {#each scenarios as scenario, index (scenario.key)}
              <option value={index}>{t(`task.${scenario.key}`)}</option>
            {/each}
          </select>
          <a href="./avatar.html" target="boetos-avatar">{t('avatar.open')}</a>
        </section>
      {/if}
      <ThemePicker />
      <Gallery {visible} {reduced} />
    {:else if tab === 'agents'}
      <AgentsTab />
      <RiskSettings />
      <ComputerSettings />
      <ObservationSettings />
      <ContactsSettings />
      <BrowserSettings />
    {:else if tab === 'memory'}
      <ChatMemorySettings />
      <MemoryTab {openConversation} />
    {:else if tab === 'projects'}
      <ProjectsTab onchat={openProjectChat} />
    {:else if tab === 'triggers'}
      <TriggersTab />
      <BriefingSettings />
    {:else if tab === 'profiles'}
      <Profiles />
    {:else if tab === 'devices'}
      <DevicesTab />
    {:else if tab === 'mcp'}
      <McpTab />
    {:else}
      <Skills />
    {/if}
  </div>
</div>

<style>
  .settings-shell { display: flex; flex-direction: column; flex: 1; min-height: 0; }
  .tabs {
    display: flex; gap: 4px; padding: 8px 14px 0; border-bottom: 1px solid var(--line); flex: none;
  }
  .tabs .icon-btn { width: 40px; height: 36px; border-radius: 8px 8px 0 0; border-bottom: 2px solid transparent; }
  .tabs .icon-btn[aria-selected='true'] { color: var(--aqua); border-bottom-color: var(--aqua); background: #12303a; }
  .tab-body { flex: 1; min-height: 0; overflow-y: auto; scrollbar-width: none; padding: 16px 22px 24px; display: grid; gap: 12px; align-content: start; }
  .tab-body::-webkit-scrollbar { display: none; }
  h1 { margin: 0; font-size: 1.15rem; letter-spacing: -.02em; line-height: 1.2; }
  .help { margin: 4px 0 0; color: var(--muted); font-size: .8rem; }
  .motion { display: grid; gap: 2px; }
  /* Los paneles heredados traían su propio padding y desplazamiento: el contenedor ya los aporta. */
  .tab-body :global(.settings), .tab-body :global(.gallery-page), .tab-body :global(.mcp), .tab-body :global(.skills) {
    padding: 0; overflow: visible; flex: none; max-width: 640px;
  }
  .tab-body :global(.skills h1), .tab-body :global(.mcp h1), .tab-body :global(.profiles h1) { display: none; }
</style>
