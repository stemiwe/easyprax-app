<script lang="ts">
  import type { BlobRef, Practice } from "../../lib/api";
  import { bytesToBase64, fileSize } from "../../lib/format";
  import { withLegacyBold } from "../../lib/richtext";
  import { href } from "../../lib/router.svelte";
  import { app, core, errorText, loadPractice, save, term, toast } from "../../lib/state.svelte";
  import Field from "../../lib/components/Field.svelte";
  import RichText from "../../lib/components/RichText.svelte";

  const p = app.practice!;
  let f = $state({
    name: p.name, letterhead: withLegacyBold(p.letterhead), registration_note: p.registration_note, status: p.status ?? "registered", therapy_method: p.therapy_method,
    signature_align: p.signature_align ?? "left", terminology: p.terminology,
  });
  let busy = $state(false);
  let error = $state("");
  let errors = $state<Record<string, string>>({});
  let images = $state<Record<"logo" | "signature", { ref: BlobRef | null; url: string }>>({ logo: { ref: p.logo, url: "" }, signature: { ref: p.signature, url: "" } });

  async function preview(which: "logo" | "signature"): Promise<void> {
    const ref = images[which].ref;
    if (!ref) { images[which].url = ""; return; }
    try {
      const b = await core("blob_get", { id: ref.id });
      images[which].url = `data:${b.mime};base64,${b.data}`;
    } catch {
      images[which].url = "";
    }
  }
  void preview("logo");
  void preview("signature");

  async function upload(which: "logo" | "signature", input: HTMLInputElement): Promise<void> {
    const file = input.files?.[0];
    input.value = "";
    if (!file) return;
    if (!["image/png", "image/jpeg"].includes(file.type)) { error = "Bitte ein Bild als PNG oder JPEG wählen."; return; }
    if (file.size > 5 * 1024 * 1024) { error = "Die Datei ist zu groß (höchstens 5 MB)."; return; }
    busy = true; error = "";
    try {
      const ref = await core("blob_put", { name: file.name, mime: file.type, data: bytesToBase64(new Uint8Array(await file.arrayBuffer())) });
      await save("practice", { [which]: ref });
      images[which].ref = ref;
      await Promise.all([preview(which), loadPractice()]);
      toast(which === "logo" ? "Logo gespeichert." : "Stempel / Unterschrift gespeichert.");
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  async function clearImage(which: "logo" | "signature"): Promise<void> {
    busy = true; error = "";
    try {
      await save("practice", { [which]: null });
      images[which] = { ref: null, url: "" };
      await loadPractice();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  const plain = (t: string) => t.replace(/<\/?[biu]>/g, "").trim();

  async function submit(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy) return;
    const e: Record<string, string> = {};
    if (!f.name.trim()) e.name = "Dieses Feld ist zwingend erforderlich.";
    if (!plain(f.letterhead)) e.letterhead = "Dieses Feld ist zwingend erforderlich.";
    errors = e;
    if (Object.keys(e).length) { error = "Bitte die markierten Felder prüfen."; return; }
    busy = true; error = "";
    try {
      await save("practice", { ...f, name: f.name.trim() } as Partial<Practice>);
      await loadPractice();
      toast("Einstellungen gespeichert.");
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }
</script>

<ul class="explain muted">
  <li>Gilt für alle Dokumente der Praxis: Rechnungen, Zeitbestätigungen, Informationen für {term("Klient:innen")}.</li>
  <li>Bankverbindung und Rechnungstexte: <a href={href("/einstellungen/rechnungen")}>Einstellungen → Rechnungen</a>.</li>
</ul>
{#if error}<p class="msg error" role="alert">{error}</p>{/if}
<form class="card form" onsubmit={submit} novalidate>
  <fieldset><legend>Basisdaten</legend>
  <Field label="Name" id="p-name" error={errors.name}><input id="p-name" type="text" bind:value={f.name} maxlength="200" autocomplete="off"></Field>
  <Field label="Briefkopf" id="p-head" error={errors.letterhead} help={["Eine Zeile pro Zeile im Briefkopf (Name, Titel, Adresse, E-Mail).", "Die erste Zeile wird größer gedruckt.", "Text markieren, dann F / K / U für fett, kursiv, unterstrichen."]}>
    <RichText id="p-head" label="Briefkopf" rows={5} bind:value={f.letterhead} /></Field>
  <div class="field"><strong id="p-status">Status</strong>
    <div class="segmented status" role="group" aria-labelledby="p-status">
      <button type="button" class:on={f.status === "training"} aria-pressed={f.status === "training"} onclick={() => (f.status = "training")}>In Ausbildung unter Supervision</button>
      <button type="button" class:on={f.status === "registered"} aria-pressed={f.status === "registered"} onclick={() => (f.status = "registered")}>Eingetragen</button>
    </div>
    {#if f.status === "training"}<small class="fhelp"><ul>
      <li>„In Ausbildung unter Supervision“ steht auf allen Dokumenten statt des Eintragungsvermerks.</li>
      <li>Neue Rechnungen: SVNR ist nicht angehakt (je Rechnung änderbar).</li>
      <li>Beim Speichern kommt die Dienstleistung „Psychotherapie in Ausbildung unter Supervision“ dazu, falls sie fehlt.</li>
    </ul></small>{/if}</div>
  <Field label="Eintragungsvermerk" id="p-reg" help={f.status === "training" ? "Wird erst mit dem Status „Eingetragen“ gedruckt." : "Steht klein oben rechts auf der Rechnung."}>
    <RichText id="p-reg" label="Eintragungsvermerk" rows={2} bind:value={f.registration_note} /></Field>
  <Field label="Psychotherapiemethode" id="p-method"><input id="p-method" type="text" bind:value={f.therapy_method} maxlength="200" autocomplete="off"></Field>
  <Field label="Bezeichnung" id="p-term" help="So heißen die Personen in der ganzen Anwendung.">
    <select id="p-term" bind:value={f.terminology}><option value="K">Klient:in</option><option value="P">Patient:in</option></select>
  </Field>
  </fieldset>

  <fieldset><legend>Logo und Stempel</legend>
  <p class="muted">PNG oder JPEG, höchstens 5 MB. Steht auf Rechnungen und anderen Dokumenten (z. B. Zeitbestätigung); ein neues Bild ist sofort gespeichert.</p>
  {#each [["logo", "Logo"], ["signature", "Stempel / Unterschrift"]] as const as [which, label] (which)}
    <Field {label} id="p-{which}">
      {#if images[which].ref}
        {#if images[which].url}<img class="thumb" src={images[which].url} alt="{label}: Vorschau">{/if}
        <span class="muted">{images[which].ref?.name} ({fileSize(images[which].ref?.size ?? 0)})
          <button type="button" class="link quiet" disabled={busy} onclick={() => clearImage(which)}>entfernen</button></span>
      {/if}
      <input id="p-{which}" type="file" accept="image/png,image/jpeg" disabled={busy} onchange={(e) => upload(which, e.currentTarget)}>
    </Field>
  {/each}
  <Field label="Ausrichtung von Stempel / Unterschrift" id="p-align">
    <select id="p-align" bind:value={f.signature_align}><option value="left">links</option><option value="center">mittig</option><option value="right">rechts</option></select>
  </Field>
  </fieldset>
  <div class="actions"><button class="btn" class:busy disabled={busy}>Speichern</button></div>
</form>

<style>
  .segmented.status { align-self: flex-start; margin: 0; }
</style>
