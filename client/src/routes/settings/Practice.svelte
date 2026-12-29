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
    name: p.name, address: p.address ?? "", letterhead: withLegacyBold(p.letterhead), registration_note: p.registration_note, status: p.status ?? "registered", therapy_method: p.therapy_method,
    signature_align: p.signature_align ?? "left", terminology: p.terminology,
    letterhead_hide_head: !!p.letterhead_hide_head,
    letterhead_top_mm: (p.letterhead_top_mm ?? 20) as number | null,
    letterhead_bottom_mm: (p.letterhead_bottom_mm ?? 18) as number | null,
  });
  let busy = $state(false);
  let error = $state("");
  let errors = $state<Record<string, string>>({});
  type ImageField = "logo" | "signature" | "letterhead_file";
  let images = $state<Record<ImageField, { ref: BlobRef | null; url: string }>>({
    logo: { ref: p.logo, url: "" },
    signature: { ref: p.signature, url: "" },
    letterhead_file: { ref: p.letterhead_file ?? null, url: "" },
  });

  async function preview(which: ImageField): Promise<void> {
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
  void preview("letterhead_file");

  async function upload(which: ImageField, input: HTMLInputElement): Promise<void> {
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
      toast(which === "logo" ? "Logo gespeichert." : which === "signature" ? "Stempel / Unterschrift gespeichert." : "Briefpapier gespeichert.");
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  async function clearImage(which: ImageField): Promise<void> {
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
    const topMm = f.letterhead_top_mm;
    if (topMm === null || !Number.isInteger(topMm) || topMm < 5 || topMm > 100) e.letterhead_top_mm = "Bitte eine ganze Zahl von 5 bis 100 eingeben.";
    const bottomMm = f.letterhead_bottom_mm;
    if (bottomMm === null || !Number.isInteger(bottomMm) || bottomMm < 5 || bottomMm > 100) e.letterhead_bottom_mm = "Bitte eine ganze Zahl von 5 bis 100 eingeben.";
    errors = e;
    if (Object.keys(e).length) { error = "Bitte die markierten Felder prüfen."; return; }
    busy = true; error = "";
    try {
      await save("practice", {
        ...f,
        name: f.name.trim(),
        address: f.address.trim(),
        letterhead_top_mm: topMm!,
        letterhead_bottom_mm: bottomMm!,
      } as Partial<Practice>);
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
  <Field label="Praxisadresse" id="p-address" help="Anschrift der Praxis (z. B. für Berichte und Briefe).">
    <textarea id="p-address" rows="2" bind:value={f.address} maxlength="500"></textarea></Field>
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

  <fieldset><legend>Briefpapier</legend>
  <ul class="explain muted">
    <li>Optionales A4-Hintergrundbild (PNG oder JPEG, höchstens 5 MB) für Rechnungen, Mahnungen und Berichte.</li>
    <li>Ein neues Bild wird sofort gespeichert; Abstände und Kopfzeile mit „Speichern“ übernehmen.</li>
  </ul>
  <Field label="Briefpapier-Hintergrund (PNG/JPEG)" id="p-letterhead-file">
    {#if images.letterhead_file.ref}
      {#if images.letterhead_file.url}<img class="thumb" src={images.letterhead_file.url} alt="Briefpapier: Vorschau">{/if}
      <span class="muted">{images.letterhead_file.ref.name} ({fileSize(images.letterhead_file.ref.size)})
        <button type="button" class="link quiet" disabled={busy} onclick={() => clearImage("letterhead_file")}>entfernen</button></span>
    {/if}
    <input id="p-letterhead-file" type="file" accept="image/png,image/jpeg" disabled={busy} onchange={(e) => upload("letterhead_file", e.currentTarget)}>
  </Field>
  <Field label="Kopfzeile ausblenden" check help="Blendet den Text-Briefkopf und das Logo aus, wenn das Briefpapier bereits einen eigenen Kopf enthält.">
    <input id="p-lh-hide" type="checkbox" bind:checked={f.letterhead_hide_head}></Field>
  <div class="inline-fields">
    <Field label="Abstand oben (mm)" id="p-lh-top" error={errors.letterhead_top_mm} help="5 bis 100 mm (Standard 20 mm).">
      <input id="p-lh-top" class="num" type="number" min="5" max="100" step="1" inputmode="numeric" bind:value={f.letterhead_top_mm}></Field>
    <Field label="Abstand unten (mm)" id="p-lh-bottom" error={errors.letterhead_bottom_mm} help="5 bis 100 mm (Standard 18 mm).">
      <input id="p-lh-bottom" class="num" type="number" min="5" max="100" step="1" inputmode="numeric" bind:value={f.letterhead_bottom_mm}></Field>
  </div>
  </fieldset>
  <div class="actions"><button class="btn" class:busy disabled={busy}>Speichern</button></div>
</form>

<style>
  .segmented.status { align-self: flex-start; margin: 0; }
</style>
