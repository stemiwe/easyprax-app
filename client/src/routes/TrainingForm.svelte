<script lang="ts">
  // Optional module "Ausbildungen" (0.3): one training with title, date, ECTS, remarks and attached files (certificates).
  // Files of a saved training are stored right away (like on a session); a new one keeps them until "Speichern".
  import type { BlobRef, Training } from "../lib/api";
  import { ask } from "../lib/confirm.svelte";
  import { formatDate, today } from "../lib/format";
  import { go, href } from "../lib/router.svelte";
  import { errorText, load, remove, save, toast } from "../lib/state.svelte";
  import { formatUnits, parseUnits } from "../lib/units";
  import Field from "../lib/components/Field.svelte";
  import Files from "../lib/components/Files.svelte";
  import Icon from "../lib/components/Icon.svelte";

  let { id = "" }: { id?: string } = $props();

  let loading = $state(true);
  let busy = $state(false);
  let error = $state("");
  let errors = $state<Record<string, string>>({});
  let title = $state("");
  let date = $state(today());
  let ects = $state("");
  let remarks = $state("");
  let files = $state<BlobRef[]>([]);

  async function loadAll(): Promise<void> {
    try {
      if (id) {
        const x: Training = await load("training", id);
        title = x.title; date = x.date; ects = formatUnits(x.ects); remarks = x.remarks; files = x.files;
      }
    } catch (e) {
      error = errorText(e);
    } finally {
      loading = false;
    }
  }
  void loadAll();

  async function submit(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy) return;
    const e: Record<string, string> = {};
    if (!title.trim()) e.title = "Dieses Feld ist zwingend erforderlich.";
    if (!date) e.date = "Dieses Feld ist zwingend erforderlich.";
    const credits = parseUnits(ects);
    if (Number.isNaN(credits) || (credits !== null && (credits <= 0 || credits > 1000))) e.ects = "Bitte eine Zahl von 0,01 bis 1000 eingeben, z. B. 7,5 (oder leer lassen).";
    errors = e;
    if (Object.keys(e).length) { error = "Bitte die markierten Felder prüfen."; return; }
    busy = true; error = "";
    try {
      await save("training", { title: title.trim(), date, ects: credits, remarks, files }, id || undefined);
      toast("Gespeichert.");
      go("/ausbildungen");
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }

  async function del(): Promise<void> {
    if (busy || !id || !(await ask(`Ausbildung „${title}“ vom ${formatDate(date)}${files.length ? " mit ihren Dateien" : ""} wirklich löschen?`, "Löschen", true))) return;
    busy = true; error = "";
    try {
      await remove("training", id);
      toast("Die Ausbildung wurde gelöscht.");
      go("/ausbildungen");
    } catch (err) {
      error = errorText(err);
      busy = false;
    }
  }
</script>

<h1>{id ? "Ausbildung bearbeiten" : "Neue Ausbildung"}</h1>
{#if error}<p class="msg error" role="alert">{error}</p>{/if}
{#if loading}<p class="muted busy">Wird geladen</p>
{:else}
  <form class="card form wide" onsubmit={submit} novalidate>
    <Field label="Titel" id="t-title" error={errors.title}><input id="t-title" type="text" bind:value={title} maxlength="300" autocomplete="off"></Field>
    <div class="inline-fields">
      <Field label="Datum" id="t-date" error={errors.date} help="Zählt für das Ziel, wenn es im eingestellten Zeitraum liegt."><input id="t-date" type="date" bind:value={date}></Field>
      <Field label="ECTS" id="t-ects" error={errors.ects}><input id="t-ects" class="num" type="text" inputmode="decimal" bind:value={ects} autocomplete="off"></Field>
    </div>
    <Field label="Bemerkungen" id="t-remarks"><textarea id="t-remarks" rows="4" maxlength="5000" bind:value={remarks}></textarea></Field>
    <div class="field"><span class="label">Dateien</span>
      <Files type="training" {id} bind:files addLabel="+ Dateien hinzufügen" /></div>
    <div class="actions">
      <button class="btn" class:busy disabled={busy}><Icon name="save" size={16} /> Speichern</button>
      <a href={href("/ausbildungen")} class="btn secondary"><Icon name="x" size={16} /> Abbrechen</a>
      {#if id}<button type="button" class="btn secondary" disabled={busy} onclick={del}><Icon name="trash" size={16} /> Löschen</button>{/if}
    </div>
  </form>
{/if}
