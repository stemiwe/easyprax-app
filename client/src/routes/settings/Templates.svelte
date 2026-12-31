<script lang="ts">
  import type { MailTemplate, MailTemplateKind } from "../../lib/api";
  import { ask } from "../../lib/confirm.svelte";
  import { errorText, list, remove, save, term, toast } from "../../lib/state.svelte";
  import { MAIL_TEMPLATE_KINDS, unknownVariables } from "../../lib/texts";
  import Field from "../../lib/components/Field.svelte";
  import Icon from "../../lib/components/Icon.svelte";
  import Variables from "../../lib/components/Variables.svelte";
  import Hint from "../../lib/components/Hint.svelte";

  const KIND_OPTIONS: [MailTemplateKind, string][] = [
    ["invoice", "Rechnung"],
    ["reminder_1", "Zahlungserinnerung"],
    ["reminder_2", "1. Mahnung"],
    ["reminder_3", "2. Mahnung"],
  ];

  type Draft = Omit<MailTemplate, "id" | "kind"> & { id: string; kind: MailTemplateKind };
  const blank = (): Draft => ({
    id: "",
    name: "",
    kind: "invoice",
    subject: "Rechnung ${rechnungsnummer} vom ${datum}",
    body: "",
    body_cash: "",
    informal: false,
    is_default: false,
  });

  let loading = $state(true);
  let busy = $state(false);
  let error = $state("");
  let templates = $state<Draft[]>([]);
  let open = $state<string | null>(null); // id of the template being edited, "" = new
  let draft = $state<Draft>(blank());
  let errors = $state<Record<string, string>>({});

  async function loadAll(): Promise<void> {
    try {
      const rows = await list("mail_template");
      templates = rows.map((t) => ({ ...t, kind: (t.kind ?? "invoice") as MailTemplateKind }));
    } catch (e) {
      error = errorText(e);
    } finally {
      loading = false;
    }
  }
  void loadAll();

  function edit(t: Draft | null): void {
    draft = t ? { ...t } : blank();
    open = draft.id; errors = {}; error = "";
  }

  async function submit(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy) return;
    const e: Record<string, string> = {};
    const requiredKeys: ("name" | "subject" | "body" | "body_cash")[] =
      draft.kind === "invoice" ? ["name", "subject", "body", "body_cash"] : ["name", "subject", "body"];
    for (const k of requiredKeys) {
      if (!draft[k].trim()) e[k] = "Dieses Feld ist zwingend erforderlich.";
      else if (k !== "name") {
        const u = unknownVariables(draft[k]);
        if (u.length) e[k] = `Unbekannte Variable: ${u.map((n) => `\${${n}}`).join(", ")}`;
      }
    }
    errors = e;
    if (Object.keys(e).length) { error = "Bitte die markierten Felder prüfen."; return; }
    busy = true; error = "";
    try {
      const { id, ...fields } = draft;
      await save("mail_template", { ...fields, name: fields.name.trim(), body_cash: fields.kind === "invoice" ? fields.body_cash : "" }, id || undefined);
      toast("Vorlage gespeichert.");
      open = null;
      await loadAll();
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }

  const canDelete = $derived(
    !!draft.id && (draft.kind !== "invoice" || templates.filter((t) => t.kind === "invoice").length > 1),
  );

  async function del(t: Draft): Promise<void> {
    if (!(await ask(term(`Vorlage „${t.name}“ löschen? Klient:innen mit dieser Vorlage bekommen wieder die Standardvorlage.`), "Löschen", true))) return;
    busy = true; error = "";
    try {
      await remove("mail_template", t.id);
      toast("Vorlage gelöscht.");
      open = null;
    } catch (e) {
      error = errorText(e);
    }
    await loadAll();
    busy = false;
  }
</script>

<Hint>{term("Jede:r Klient:in bekommt Rechnungen mit der zugewiesenen Rechnungsvorlage (sonst mit der Standardvorlage). Zahlungserinnerungen und Mahnungen wählen automatisch die passende Vorlage in derselben Anredeform (Du / Sie).")}</Hint>
{#if error}<p class="msg error" role="alert">{error}</p>{/if}
<Variables />
{#if loading}<p class="muted busy">Wird geladen</p>
{:else if open === null}
  <div class="card scroll">
    <fieldset><legend>E-Mail-Vorlagen</legend>
    <table class="reflow">
      <thead><tr><th>Name</th><th>Typ</th><th>Betreff</th><th>Form</th><th>Aktionen</th></tr></thead>
      <tbody>
        {#each templates as t (t.id)}
          <tr>
            <td><button type="button" class="link" onclick={() => edit(t)}>{t.name}</button>{#if t.is_default} <span class="tag ok">Standard</span>{/if}</td>
            <td data-label="Typ">{MAIL_TEMPLATE_KINDS[t.kind] ?? "Rechnung"}</td>
            <td data-label="Betreff" class="wrap">{t.subject}</td>
            <td data-label="Form">{t.informal ? "Du" : "Sie"}</td>
            <td><button type="button" class="link" onclick={() => edit(t)}>bearbeiten</button></td>
          </tr>
        {/each}
      </tbody>
    </table>
    <div class="actions gap"><button type="button" class="btn" onclick={() => edit(null)}>+ Neue Vorlage</button></div>
    </fieldset>
  </div>
{:else}
  <form class="card form" onsubmit={submit} novalidate>
    <fieldset><legend>{draft.id ? templates.find((t) => t.id === draft.id)?.name : "Neue Vorlage"}</legend>
    <div class="inline-fields">
      <Field label="Name" id="t-name" error={errors.name} help="z. B. Sie, Du, förmlich"><input id="t-name" type="text" bind:value={draft.name} maxlength="50" autocomplete="off"></Field>
      <Field label="Typ" id="t-kind" help="Legt fest, wofür diese Vorlage verwendet wird.">
        <select id="t-kind" bind:value={draft.kind}>
          {#each KIND_OPTIONS as [k, label] (k)}<option value={k}>{label}</option>{/each}
        </select>
      </Field>
    </div>
    <Field label="Standardvorlage für diesen Typ" check help={draft.kind === "invoice" ? term("für Klient:innen ohne eigene Vorlage") : "Standard für diesen Erinnerungstyp, wenn keine passendere Du/Sie-Vorlage gewählt ist."}>
      <input type="checkbox" bind:checked={draft.is_default}></Field>
    <Field label="Du-Form (für die automatische Anrede)" check help={"${anrede} wird ohne eigenen Anrede-Text zu „Liebe Nina“ statt „Sehr geehrte Frau Muster“."}>
      <input type="checkbox" bind:checked={draft.informal}></Field>
    <Field label="Betreff" id="t-subject" error={errors.subject}><input id="t-subject" type="text" bind:value={draft.subject} maxlength="200" autocomplete="off"></Field>
    <Field label="E-Mail-Text" id="t-body" error={errors.body} help={"Variablen: ${anrede}, ${rechnungsnummer}, ${datum}, ${betrag}, ${neue_frist}, ${gesamtbetrag} … (Liste oben)"}>
      <textarea id="t-body" rows="9" bind:value={draft.body}></textarea></Field>
    {#if draft.kind === "invoice"}
      <Field label="E-Mail-Text bei Bar- und Kartenzahlung" id="t-cash" error={errors.body_cash}><textarea id="t-cash" rows="7" bind:value={draft.body_cash}></textarea></Field>
    {/if}
    </fieldset>
    <div class="actions">
      <button class="btn" class:busy disabled={busy}><Icon name="save" size={16} /> Speichern</button>
      <button type="button" class="btn secondary" disabled={busy} onclick={() => (open = null)}><Icon name="x" size={16} /> Abbrechen</button>
      {#if canDelete}<button type="button" class="btn secondary" disabled={busy} onclick={() => del(draft)}><Icon name="trash" size={16} /> Löschen</button>{/if}
    </div>
  </form>
{/if}
