<script lang="ts">
  import { confirmAction } from './confirm.svelte';
  import PathInput from './PathInput.svelte';
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import Btn from '../shared/Btn.svelte';
  import { lookup, t } from '../shared/i18n.svelte';
  import { listenPrefs, saveListenPrefs } from './listen.svelte';
  import type { VoiceConfig, VoiceConfigView, VoiceEngineView } from '../shared/ipc.generated';

  let view = $state<VoiceConfigView>();
  let config = $state<VoiceConfig>();
  /** Claves nuevas por motor; se envían al guardar y se borran de la memoria. */
  let secrets = $state<Record<string, string>>({});
  let busy = $state(false);
  let error = $state('');
  let saved = $state(false);

  onMount(() => {
    invoke<VoiceConfigView>('voice_get_config').then(apply).catch(fail);
  });

  function apply(next: VoiceConfigView) {
    view = next;
    config = structuredClone($state.snapshot(next.config));
    error = '';
  }

  const fail = (code: unknown) => { error = String(code); busy = false; };
  const engine = (list: VoiceEngineView[], id: string) => list.find((e) => e.id === id);
  const hasKey = (id: string) => view?.credentials.includes(id) ?? false;

  /** Guarda la configuración y, junto con ella, las claves nuevas escritas. */
  async function save() {
    if (!config || busy) return;
    busy = true;
    saved = false;
    try {
      for (const [id, secret] of Object.entries(secrets)) {
        if (secret.trim()) {
          apply(await invoke<VoiceConfigView>('voice_set_config', { config, engine: id, secret }));
        }
      }
      apply(await invoke<VoiceConfigView>('voice_set_config', { config, engine: null, secret: null }));
      secrets = {};
      saved = true;
    } catch (code) {
      fail(code);
    }
    busy = false;
  }

  async function forget(id: string) {
    if (!(await confirmAction(t('voice.forgetAsk')))) return;
    busy = true;
    try { apply(await invoke<VoiceConfigView>('voice_delete_credential', { engine: id })); } catch (code) { fail(code); }
    busy = false;
  }
</script>

<section class="voice" aria-label={t('tab.voice')}>
  <p class="help">{t('voice.lead')}</p>
  {#if error}<p role="alert" data-testid="voice-error">{lookup(`voice.err.${error}`, {}, t('voice.err.unknown'))}</p>{/if}

  {#if view && config}
    <form onsubmit={(event) => { event.preventDefault(); void save(); }}>
      <label>{t('voice.language')}
        <select data-testid="voice-language" bind:value={config.language}>
          <option value="es">Español</option>
          <option value="en">English</option>
        </select>
      </label>

      {#each [{ side: 'stt', title: t('voice.stt'), list: view.stt_engines }, { side: 'tts', title: t('voice.tts'), list: view.tts_engines }] as part (part.side)}
        {@const cfg = part.side === 'stt' ? config.stt : config.tts}
        {@const info = engine(part.list, cfg.engine)}
        <fieldset>
          <legend>{part.title}</legend>
          <label>{t('voice.engine')}
            <select data-testid={`voice-${part.side}-engine`} bind:value={cfg.engine}>
              {#each part.list as option (option.id)}<option value={option.id}>{option.label}</option>{/each}
            </select>
          </label>
          {#if cfg.engine === 'whisper-local'}
            <p class="help">{t('voice.localHelp')}</p>
            <label>{t('voice.executable')}
              <PathInput mode="file" title={t('voice.executable')} extensions={['exe']} bind:value={cfg.executable} placeholder="C:\whisper\whisper-server.exe" testid="voice-stt-executable" />
            </label>
            <label>{t('voice.modelFile')}
              <PathInput mode="file" title={t('voice.modelFile')} extensions={['bin', 'gguf']} bind:value={cfg.model} placeholder="C:\whisper\ggml-base.bin" testid={`voice-${part.side}-model`} />
            </label>
          {:else if cfg.engine === 'system' && part.side === 'stt'}
            <p class="help" data-testid="voice-system-help">{t('voice.systemSttHelp')}</p>
          {:else if cfg.engine === 'web-speech'}
            <p class="help">{t('voice.webSpeechHelp')}</p>
          {:else if cfg.engine === 'faster-whisper'}
            <p class="help">{t('voice.fasterHelp')}</p>
            <label>{t('voice.python')}
              <PathInput mode="file" title={t('voice.python')} extensions={['exe']} bind:value={cfg.executable} placeholder="python" testid="voice-stt-executable" />
            </label>
            <label>{t('voice.model')}
              <input data-testid={`voice-${part.side}-model`} bind:value={cfg.model} placeholder="base" autocomplete="off" spellcheck="false" />
            </label>
          {:else}
            <label>{t('voice.model')}
              <input data-testid={`voice-${part.side}-model`} bind:value={cfg.model} placeholder={info?.default_model || ''} autocomplete="off" spellcheck="false" />
            </label>
          {/if}
          {#if part.side === 'tts'}
            <label>{t('voice.voice')}
              <input data-testid="voice-tts-voice" bind:value={cfg.voice} placeholder={info?.default_voice || ''} autocomplete="off" spellcheck="false" />
            </label>
          {/if}
          {#if info?.needs_credential}
            <label>{t('voice.key')} {hasKey(info.id) ? `· ${t('voice.keySaved')}` : ''}
              <input type="password" data-testid={`voice-${part.side}-key`} autocomplete="off" spellcheck="false"
                placeholder={hasKey(info.id) ? '••••••••' : ''} bind:value={secrets[info.id]} />
            </label>
            {#if hasKey(info.id)}
              <div><Btn icon="trash" label={t('voice.forget')} variant="danger" type="button" disabled={busy} data-testid={`voice-${part.side}-forget`} onclick={() => forget(info.id)} /></div>
            {/if}
          {/if}
        </fieldset>
      {/each}

      <fieldset>
        <legend>{t('voice.liveHeader')}</legend>
        <p class="help">{t('voice.listenHelp')}</p>
        <label class="check">
          <input type="checkbox" data-testid="voice-live" bind:checked={listenPrefs.live} onchange={saveListenPrefs} />
          {t('voice.live')}
        </label>
        <label>{t('voice.silence')}
          <input type="number" min="0" max="30" step="1" data-testid="voice-silence" bind:value={listenPrefs.silenceSeconds} onchange={saveListenPrefs} />
        </label>
        <label class="check">
          <input type="checkbox" data-testid="voice-ack" bind:checked={listenPrefs.ack} onchange={saveListenPrefs} />
          {t('voice.ack')}
        </label>
        <label>{t('voice.interrupt')}
          <select data-testid="voice-interrupt" bind:value={listenPrefs.interrupt} onchange={saveListenPrefs}>
            <option value="auto">{t('voice.interrupt.auto')}</option>
            <option value="on">{t('voice.interrupt.on')}</option>
            <option value="off">{t('voice.interrupt.off')}</option>
          </select>
          <small>{t('voice.interrupt.note')}</small>
        </label>
        <label>{t('voice.wake')}
          <input data-testid="voice-wake" maxlength="60" bind:value={listenPrefs.wakePhrase} onchange={saveListenPrefs} autocomplete="off" spellcheck="false" />
        </label>
      </fieldset>

      <label class="check">
        <input type="checkbox" data-testid="voice-speak-replies" bind:checked={config.speak_replies} />
        {t('voice.speakReplies')}
      </label>
      <div class="actions">
        <Btn icon="save" label={t('skills.save')} variant="solid" disabled={busy} data-testid="voice-save" />
        {#if saved}<span class="ok" role="status">{t('voice.saved')}</span>{/if}
      </div>
    </form>
  {/if}
</section>

<style>
  .voice { display: grid; gap: 10px; max-width: 640px; }
  form { display: grid; gap: 12px; }
  fieldset { display: grid; gap: 8px; margin: 0; padding: 10px 12px 12px; border: 1px solid var(--line); border-radius: 10px; }
  legend { padding: 0 6px; color: var(--aqua); font-size: .86rem; }
  label { display: grid; gap: 4px; font-size: .86rem; }
  input:not([type='checkbox']) { width: 100%; padding: 8px; font: inherit; font-size: .95rem; color: var(--ink); background: var(--surface); border: 1px solid var(--outline); border-radius: 8px; }
  .check { display: flex; align-items: center; gap: 8px; }
  .check input { width: auto; }
  .help { margin: 0; color: var(--muted); font-size: .8rem; }
  .actions { display: flex; align-items: center; gap: 12px; }
  .ok { color: var(--aqua); font-size: .8rem; }
</style>
