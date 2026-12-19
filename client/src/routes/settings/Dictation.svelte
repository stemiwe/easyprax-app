<script lang="ts">
  // Einstellungen → Sitzungen → Diktat: optional speech-to-text for session notes. The model is downloaded only here, on
  // request; until one is installed the session form shows no microphone buttons.
  import { onDestroy } from "svelte";
  import { call } from "../../lib/api";
  import { formatSize, type DictationModels } from "../../lib/dictation";
  import { refreshDictation } from "../../lib/dictation.svelte";
  import { ask } from "../../lib/confirm.svelte";
  import { errorText, toast } from "../../lib/state.svelte";

  let data = $state<DictationModels | null>(null);
  let error = $state("");
  let busy = $state(false);
  let timer: ReturnType<typeof setTimeout> | null = null;
  let wasRunning = false;

  async function load(): Promise<void> {
    timer = null;
    try {
      data = await call("dictation_models", {});
      error = "";
    } catch (e) {
      error = errorText(e);
      return;
    }
    const running = data.download.running;
    if (wasRunning && !running) {
      if (data.download.error) toast(data.download.error, "error");
      else if (data.download.model && data.models.find((m) => m.id === data!.download.model)?.installed) toast("Sprachmodell installiert. Die Mikrofon-Knöpfe erscheinen jetzt bei den Sitzungsnotizen.");
      void refreshDictation(true);
    }
    wasRunning = running;
    if (running) timer = setTimeout(load, 700);
  }
  void load();
  onDestroy(() => { if (timer) clearTimeout(timer); });

  async function run(fn: () => Promise<DictationModels>): Promise<void> {
    busy = true;
    try {
      data = await fn();
      wasRunning = data.download.running;
      if (data.download.running && !timer) timer = setTimeout(load, 700);
      void refreshDictation(true);
    } catch (e) {
      toast(errorText(e), "error");
    } finally {
      busy = false;
    }
  }

  const download = (model: string) => run(() => call("dictation_download", { model }));
  const cancelDownload = () => run(() => call("dictation_download_cancel", {}));
  const select = (model: string) => run(() => call("dictation_select", { model }));
  async function remove(model: string, label: string): Promise<void> {
    if (!(await ask(`Sprachmodell „${label}“ von diesem Gerät entfernen? Es lässt sich jederzeit wieder herunterladen.`, "Entfernen", true))) return;
    await run(() => call("dictation_delete", { model }));
  }

  const percent = $derived(data && data.download.total ? Math.floor((data.download.downloaded / data.download.total) * 100) : 0);
</script>

<ul class="explain muted">
    <li>Sitzungsnotizen sprechen statt tippen: Ein Mikrofon-Knopf bei jedem Notizfeld nimmt auf und fügt den Text an der Schreibmarke ein.</li>
    <li>Der Text bleibt wie getippter Text bearbeitbar und wird erst mit „Speichern“ gespeichert.</li>
    <li>Die Umwandlung läuft vollständig auf diesem Gerät (Whisper); die Aufnahme verlässt das Gerät nie.</li>
    <li>Die Aufnahme wird nicht gespeichert und gleich nach der Umwandlung aus dem Speicher gelöscht.</li>
    <li>Dafür braucht easyPrax einmalig ein Sprachmodell (rund 500 MB, nur der Download braucht Internet).</li>
    <li>Das Diktat ist freiwillig: ohne Modell gibt es keine Mikrofon-Knöpfe.</li>
  </ul>
{#if error}<p class="msg error" role="alert">{error}</p>{/if}
<div class="card form">
  <fieldset><legend>Sprachmodell</legend>
  {#if !data}{#if !error}<p class="muted busy">Wird geladen</p>{/if}
  {:else}
    {#if !data.cpu_supported}
      <p class="msg error" role="alert">Der Prozessor dieses Geräts ist für das Diktat zu alt (AVX2 fehlt).</p>
    {/if}
    <table class="dictation-models">
      <thead><tr><th>Sprachmodell</th><th class="num">Größe</th><th>Status</th><th>Aktionen</th></tr></thead>
      <tbody>
        {#each data.models as m (m.id)}
          {@const loading = data.download.running && data.download.model === m.id}
          <tr>
            <td><strong>{m.label}</strong><br><small class="muted">{m.description}</small></td>
            <td class="num">{formatSize(m.size)}</td>
            <td>
              {#if loading}
                <progress max="100" value={percent} aria-label="Download {m.label}"></progress>
                <small>{percent} % ({formatSize(data.download.downloaded)} von {formatSize(m.size)})</small>
              {:else if m.installed}{m.active ? "Installiert, in Verwendung" : "Installiert"}
              {:else}<span class="muted">Nicht installiert</span>{/if}
            </td>
            <td><div class="acts">
              {#if loading}<button type="button" class="btn small secondary" onclick={cancelDownload} disabled={busy}>Abbrechen</button>
              {:else if m.installed}
                {#if !m.active}<button type="button" class="btn small secondary" onclick={() => select(m.id)} disabled={busy}>Verwenden</button>{/if}
                <button type="button" class="btn small secondary" onclick={() => remove(m.id, m.label)} disabled={busy}>Entfernen</button>
              {:else}
                <button type="button" class="btn small" onclick={() => download(m.id)} disabled={busy || data.download.running || !data.cpu_supported}>Herunterladen</button>
              {/if}
            </div></td>
          </tr>
        {/each}
      </tbody>
    </table>
    <ul class="explain muted">
      <li>Quelle: offizielle Whisper-Modelle (whisper.cpp, Hugging Face), auf eine feste Version festgelegt.</li>
      <li>Die Prüfsumme wird vor der Verwendung geprüft.</li>
      <li>Die Sprache ist fest auf Deutsch eingestellt.</li>
    </ul>
  {/if}
  </fieldset>
</div>
