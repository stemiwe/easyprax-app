<script lang="ts">
  import type { BlobRef, Client, ClientField, MailTemplate } from "../lib/api";
  import { ask } from "../lib/confirm.svelte";
  import { formatDate, formatMoney, isEmail, parseMoney, today } from "../lib/format";
  import { go, href } from "../lib/router.svelte";
  import { app, core, errorText, list, load, remove, save, term, toast } from "../lib/state.svelte";
  import { cleanIcd, derivedKuerzel } from "../lib/texts";
  import { prepareUpload } from "../lib/upload";
  import Field from "../lib/components/Field.svelte";
  import InsurerSelect from "../lib/components/InsurerSelect.svelte";
  import IcdInput from "../lib/components/IcdInput.svelte";
  import DateInput from "../lib/components/DateInput.svelte";

  let { id = "" }: { id?: string } = $props();

  let loading = $state(true);
  let busy = $state(false);
  let error = $state("");
  let errors = $state<Record<string, string>>({});
  let templates = $state<MailTemplate[]>([]);
  let clientFields = $state<ClientField[]>([]);
  let customFields = $state<Record<string, string>>({});
  let name = $state("");
  let fee = $state("");
  let birthInvalid = $state(false);
  // start of therapy as computed by the core (first counting session or the imported date); not typed here
  let start = $state<string | null>(null);
  let others = $state<{ id: string; kuerzel: string; name: string }[]>([]);
  let c = $state({
    kuerzel: "",
    first_name: "", last_name: "", title_pre: "", title_post: "", gender: "" as Client["gender"], salutation: "", email: "", street: "",
    zip_code: "", city: "", phone: "", occupation: "", birth_date: "", svnr: "", insurer: "", diagnosis: "",
    invoice_diagnosis: "" as Client["invoice_diagnosis"], pays_cash: false, mail_template_id: "", started_on: "" as Client["started_on"], closed: false, invoice_password: "", comment: "",
    medical_seen: false, client_info: "",
  });
  let storedSvnr = $state(""); // an older number that doesn't fit "4 digits + birth date" may stay as it is
  // "Ärztliche Bestätigung" (Stefan 2026-12-08): uploaded here (stored with the form) or ticked as seen.
  let medical = $state<BlobRef[]>([]);
  let medicalBusy = $state(false);
  let medicalInput: HTMLInputElement | undefined = $state();

  async function addMedical(files: FileList | null | undefined): Promise<void> {
    if (!files?.length || medicalBusy) return;
    medicalBusy = true; error = "";
    try {
      for (const file of Array.from(files)) {
        // Photos are shrunk first (lib/upload.ts); the 20 MB limit applies to what is uploaded.
        const up = await prepareUpload(file);
        if (up.size > 20 * 1024 * 1024) throw { code: "invalid", message: `„${file.name}“ ist größer als 20 MB.` };
        medical = [...medical, await core("blob_put", { name: up.name, mime: up.mime, data: up.data, purpose: "file" })];
      }
    } catch (e) {
      error = errorText(e);
    } finally {
      medicalBusy = false;
      if (medicalInput) medicalInput.value = "";
    }
  }
  const norm = (x: string) => x.trim().toLowerCase();
  const shortNow = $derived(c.kuerzel.trim() || derivedKuerzel(c.first_name, c.last_name));
  const sameShort = $derived(shortNow ? others.filter((o) => o.id !== id && norm(o.kuerzel) === norm(shortNow)) : []);

  const practice = $derived(app.practice!);
  const defaultTemplate = $derived(templates.find((t) => t.is_default) ?? templates[0]);
  const backTo = $derived(id ? `/klienten/${id}` : "/klienten");

  async function loadAll(): Promise<void> {
    try {
      const [tpls, allClients, cFields] = await Promise.all([list("mail_template"), list("client"), list("client_field")]);
      templates = tpls;
      clientFields = cFields;
      others = allClients.map((x) => ({ id: x.id, kuerzel: x.kuerzel, name: x.full_name ?? `${x.first_name} ${x.last_name}` }));
      const initCustom: Record<string, string> = Object.fromEntries(cFields.map((f) => [f.id, ""]));
      if (id) {
        const x = await load("client", id);
        name = x.full_name ?? `${x.first_name} ${x.last_name}`;
        fee = x.fee === null ? "" : formatMoney(x.fee);
        start = x.start ?? null;
        c = {
          kuerzel: x.kuerzel,
          first_name: x.first_name, last_name: x.last_name, title_pre: x.title_pre, title_post: x.title_post, gender: x.gender, salutation: x.salutation,
          email: x.email, street: x.street, zip_code: x.zip_code, city: x.city, phone: x.phone, occupation: x.occupation, birth_date: x.birth_date ?? "",
          svnr: x.svnr, insurer: x.insurer, diagnosis: x.diagnosis, invoice_diagnosis: x.invoice_diagnosis, pays_cash: x.pays_cash,
          mail_template_id: x.mail_template_id ?? "", started_on: x.started_on, closed: x.closed, invoice_password: x.invoice_password,
          comment: x.comment ?? "", medical_seen: x.medical_seen ?? false, client_info: x.client_info ?? "",
        };
        storedSvnr = x.svnr;
        medical = x.medical_files ?? [];
        customFields = { ...initCustom, ...(x.custom_fields ?? {}) };
      } else {
        customFields = initCustom;
      }
    } catch (e) {
      error = errorText(e);
    } finally {
      loading = false;
    }
  }
  void loadAll();

  function validate(): Partial<Client> | null {
    const e: Record<string, string> = {};
    if (!c.first_name.trim()) e.first_name = "Dieses Feld ist zwingend erforderlich.";
    if (!c.last_name.trim()) e.last_name = "Dieses Feld ist zwingend erforderlich.";
    if ([...c.kuerzel.trim()].length > 20) e.kuerzel = "Höchstens 20 Zeichen.";
    if ([...c.comment.trim()].length > 2000) e.comment = "Höchstens 2000 Zeichen.";
    if ([...c.client_info].length > 20000) e.client_info = "Höchstens 20000 Zeichen.";
    if (c.email.trim() && !isEmail(c.email.trim())) e.email = "Bitte eine gültige E-Mail-Adresse eingeben.";
    if (birthInvalid) e.birth_date = "Bitte ein Datum wie 05.03.1983 eingeben.";
    if (c.svnr && c.svnr !== storedSvnr && !/^\d{4}$/.test(c.svnr)) e.svnr = "Bitte genau 4 Ziffern eingeben.";
    const amount = fee.trim() ? parseMoney(fee) : null;
    if (fee.trim() && (amount === null || amount.startsWith("-"))) e.fee = "Bitte einen Betrag eingeben, z. B. 90,00.";
    const icd = cleanIcd(c.diagnosis);
    if (icd.error) e.diagnosis = icd.error;
    errors = e;
    if (Object.keys(e).length) return null;
    return {
      ...c, kuerzel: c.kuerzel.trim(), comment: c.comment.trim(), first_name: c.first_name.trim(), last_name: c.last_name.trim(), email: c.email.trim(), diagnosis: icd.value, fee: amount,
      birth_date: c.birth_date || null, mail_template_id: c.mail_template_id || null, medical_files: medical,
      custom_fields: Object.fromEntries(Object.entries(customFields).filter(([, v]) => v.trim())),
    };
  }

  async function submit(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy) return;
    const fields = validate();
    if (!fields) { error = "Bitte die markierten Felder prüfen."; return; }
    busy = true; error = "";
    try {
      const saved = await save("client", fields, id || undefined);
      toast("Gespeichert.");
      go(`/klienten/${saved.id}`);
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  async function del(): Promise<void> {
    if (!(await ask(term(`Eintrag von ${name} mit allen Sitzungen wirklich löschen? Das lässt sich nicht rückgängig machen.`), "Löschen", true))) return;
    busy = true; error = "";
    try {
      await remove("client", id);
      toast(`${term("Klient:in")} wurde gelöscht.`);
      go("/klienten");
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }
</script>

<div class="row"><h1>{#if id}Bearbeiten · <a href={href(backTo)}>{name}</a>{:else}{term("Neue:r Klient:in")}{/if}</h1></div>
{#if error}<p class="msg error" role="alert">{error}</p>{/if}
{#if loading}<p class="muted busy">Wird geladen</p>
{:else}
  <form class="card form wide" onsubmit={submit} novalidate>
    <fieldset><legend>Stammdaten</legend>
      <Field label="Kürzel" id="c-short" error={errors.kuerzel} help={["Für anonymisierte Listen und den Datenimport.", `Leer = aus dem Namen (${derivedKuerzel(c.first_name, c.last_name) || "z. B. NiMu"}).`]}>
        <input id="c-short" class="short" type="text" bind:value={c.kuerzel} maxlength="20" autocomplete="off" autocapitalize="off" placeholder={derivedKuerzel(c.first_name, c.last_name)}>
        {#if sameShort.length}<p class="msg warning" role="status">Dieses Kürzel hat schon: {sameShort.map((o) => o.name).join(", ")}. Für den Import sollte es eindeutig sein.</p>{/if}
      </Field>
      <div class="inline-fields">
        <Field label="Vorname" id="c-first" error={errors.first_name}><input id="c-first" type="text" bind:value={c.first_name} maxlength="100" autocomplete="off"></Field>
        <Field label="Nachname" id="c-last" error={errors.last_name}><input id="c-last" type="text" bind:value={c.last_name} maxlength="100" autocomplete="off"></Field>
      </div>
      <div class="inline-fields">
        <Field label="Titel (vorne)" id="c-tpre"><input id="c-tpre" type="text" bind:value={c.title_pre} maxlength="50" autocomplete="off"></Field>
        <Field label="Titel (hinten)" id="c-tpost"><input id="c-tpost" type="text" bind:value={c.title_post} maxlength="50" autocomplete="off"></Field>
      </div>
      <Field label="Anrede" id="c-gender" help={"Bestimmt ${anrede} in E-Mails, wenn unten kein eigener Anrede-Text steht."}>
        <select id="c-gender" bind:value={c.gender}><option value="">– keine Angabe –</option><option value="F">Frau</option><option value="M">Herr</option><option value="N">neutral</option></select>
      </Field>
      <Field label="Adresse" id="c-street"><input id="c-street" type="text" bind:value={c.street} maxlength="200" autocomplete="off"></Field>
      <div class="inline-fields">
        <Field label="PLZ" id="c-zip"><input id="c-zip" type="text" bind:value={c.zip_code} maxlength="10" autocomplete="off" inputmode="numeric"></Field>
        <Field label="Ort" id="c-city"><input id="c-city" type="text" bind:value={c.city} maxlength="100" autocomplete="off"></Field>
      </div>
      <div class="inline-fields">
        <Field label="Telefon" id="c-phone"><input id="c-phone" type="tel" bind:value={c.phone} maxlength="50" autocomplete="off"></Field>
        <Field label="Beruf" id="c-occ"><input id="c-occ" type="text" bind:value={c.occupation} maxlength="100" autocomplete="off"></Field>
      </div>
      <div class="inline-fields">
        <Field label="Geburtsdatum" id="c-birth" error={errors.birth_date}><DateInput id="c-birth" bind:value={c.birth_date} bind:invalid={birthInvalid} openAt="1983-01-01" max={today()} /></Field>
        <Field label="SVNR (4 Stellen)" id="c-svnr" error={errors.svnr} help="Das Geburtsdatum wird automatisch ergänzt."><input id="c-svnr" type="text" inputmode="numeric" value={c.svnr} autocomplete="off"
          oninput={(e) => { c.svnr = e.currentTarget.value.replace(/\D/g, "").slice(0, 4); if (e.currentTarget.value !== c.svnr) e.currentTarget.value = c.svnr; }}></Field>
      </div>
      <Field label="Krankenkasse" id="c-ins"><InsurerSelect id="c-ins" bind:value={c.insurer} /></Field>
    </fieldset>
    <fieldset><legend>Therapiedaten</legend>
      <div class="field"><span class="label">Beginn</span>
        <p class="readonly">{start ? formatDate(start) : "–"} <span class="muted">(automatisch: erste Behandlungssitzung; das Erstgespräch zählt nicht)</span></p></div>
      <Field label="Abgeschlossen" check help={["Erscheint nur unter „abgeschlossene“ und „alle“ (grau).", "Das Ende ist die letzte Sitzung."]}><input id="c-ended" type="checkbox" bind:checked={c.closed}></Field>
      <Field label="ICD-10 Diagnose(n)" id="c-icd" error={errors.diagnosis}><IcdInput id="c-icd" bind:value={c.diagnosis} /></Field>
    </fieldset>
    <fieldset><legend>Ärztliche Bestätigung</legend>
      <div class="field"><span class="label">Ärztliche Bestätigung (Datei)</span>
        {#if medical.length}<ul class="medlist">{#each medical as f (f.id)}<li>{f.name || "Datei"} <button type="button" class="link quiet" aria-label="{f.name} entfernen"
          onclick={() => (medical = medical.filter((x) => x.id !== f.id))}>entfernen</button></li>{/each}</ul>{/if}
        <label class="btn small secondary medbtn" class:busy={medicalBusy}>+ Datei hochladen
          <input bind:this={medicalInput} type="file" multiple class="sr-only" disabled={medicalBusy} onchange={(e) => addMedical(e.currentTarget.files)}></label>
        <small class="muted help"><ul><li>Verschlüsselt gespeichert, getrennt von den übrigen Dateien.</li><li>Fotos über 500 KB werden verkleinert (höchstens 2400 Pixel, JPEG).</li></ul></small></div>
      <Field label="Ärztliche Bestätigung gesehen" check help="Wenn die Bestätigung vorgelegt, aber nicht hochgeladen wurde."><input id="c-medseen" type="checkbox" bind:checked={c.medical_seen}></Field>
    </fieldset>
    <fieldset><legend>E-Mail</legend>
      <Field label="E-Mail" id="c-email" error={errors.email}><input id="c-email" type="email" bind:value={c.email} autocomplete="off" autocapitalize="off"></Field>
      <Field label="Eigener Anrede-Text" id="c-sal" help={["z. B. „Liebe Frau Muster“.", "Leer = automatisch aus Anrede und Vorlage (Sie / Du)."]}>
        <input id="c-sal" type="text" bind:value={c.salutation} maxlength="200" autocomplete="off"></Field>
      <Field label="E-Mail-Vorlage" id="c-tpl" help="Leer = Standardvorlage der Praxis">
        <select id="c-tpl" bind:value={c.mail_template_id}><option value="">Standard{defaultTemplate ? ` (${defaultTemplate.name})` : ""}</option>
          {#each templates as t (t.id)}<option value={t.id}>{t.name}</option>{/each}</select>
      </Field>
    </fieldset>
    <fieldset><legend>Rechnungseinstellungen</legend>
      <div class="inline-fields">
        <Field label="Honorar pro Einheit (€)" id="c-fee" error={errors.fee} help="Leer lassen = Standardhonorar aus den Einstellungen (ändert sich mit ihm).">
          <input id="c-fee" type="text" inputmode="decimal" bind:value={fee} placeholder="Standard: {formatMoney(practice.default_fee)}" autocomplete="off"
            onblur={() => { const m = parseMoney(fee); if (m) fee = formatMoney(m); }}></Field>
        <Field label="zahlt bar" check><input type="checkbox" bind:checked={c.pays_cash}></Field>
      </div>
      <Field label="Diagnose auf Rechnungen" id="c-idiag" help="Leer = Standard der Praxis (Rechnungseinstellungen).">
        <select id="c-idiag" bind:value={c.invoice_diagnosis}><option value="">Standard der Praxis ({practice.show_diagnosis ? "angeben" : "nicht angeben"})</option><option value="J">angeben</option><option value="N">nicht angeben</option></select>
      </Field>
      <Field label="Passwort für Rechnungen" id="c-pw" help={["Leer = aus der Vorlage (Rechnungseinstellungen), sonst zufällig.", term("Der Klientin / dem Klienten persönlich mitteilen.")]}>
        <input id="c-pw" type="text" bind:value={c.invoice_password} maxlength="100" autocomplete="off" autocapitalize="off"></Field>
    </fieldset>
    {#if clientFields.length}
      <fieldset><legend>Zusatzfelder</legend>
        {#each clientFields as f (f.id)}
          <Field label={f.label} id="c-cf-{f.id}">
            {#if f.multiline}
              <textarea id="c-cf-{f.id}" rows="3" bind:value={customFields[f.id]} maxlength="10000"></textarea>
            {:else}
              <input id="c-cf-{f.id}" type="text" bind:value={customFields[f.id]} maxlength="10000" autocomplete="off">
            {/if}
          </Field>
        {/each}
      </fieldset>
    {/if}
    <fieldset><legend>Kommentar</legend>
      <Field label="Kommentar" id="c-comment" error={errors.comment} help={["Nur intern.", term("Symbol in der Liste der Klient:innen; Text beim Darüberfahren.")]}>
        <textarea id="c-comment" rows="3" bind:value={c.comment} maxlength="2000"></textarea></Field>
    </fieldset>
    <fieldset><legend>{term("Informationen für Klient:in")}</legend>
      <Field label="Informationen" id="c-info" error={errors.client_info} help={[term("Freier Text für die Klientin / den Klienten (z. B. Absageregeln, Notfallnummern)."), "In der Übersicht als passwortgeschützte ZIP-Datei per E-Mail senden.", "Passwort wie für Rechnungen."]}>
        <textarea id="c-info" rows="6" bind:value={c.client_info} maxlength="20000"></textarea></Field>
    </fieldset>
    <div class="actions"><button class="btn" class:busy disabled={busy}>Speichern</button> <a href={href(backTo)} class="muted">Abbrechen</a></div>
  </form>
  {#if id}<button type="button" class="link quiet" disabled={busy} onclick={del}>Löschen</button>{/if}
{/if}

<style>
  .short { max-width: 12em; }
  fieldset { border: 1px solid var(--line); border-radius: 10px; padding: 8px 16px 4px; margin: 0 0 16px; min-width: 0; }
  legend { font-weight: 700; color: var(--accent); padding: 0 6px; }
  .readonly { margin: 0; }
  .medlist { margin: 0 0 6px; padding-left: 1.2em; }
  .help ul { margin: 0; padding-left: 1.2em; }
  .medbtn { display: inline-flex; width: auto; align-self: flex-start; }
  .help { display: block; margin-top: 4px; }
  .label { display: block; font-weight: 600; margin-bottom: 4px; }
</style>
