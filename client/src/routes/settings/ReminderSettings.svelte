<script lang="ts">
  import { href } from "../../lib/router.svelte";
  import { formatMoney, parseMoney } from "../../lib/format";
  import { app, errorText, loadPractice, save, toast } from "../../lib/state.svelte";
  import Field from "../../lib/components/Field.svelte";
  import Icon from "../../lib/components/Icon.svelte";

  const DEFAULT_BODIES = {
    1: "bei der Durchsicht meiner Buchhaltung ist mir aufgefallen, dass die unten angeführte Rechnung noch offen ist. Sollte sich Ihre Überweisung mit diesem Schreiben gekreuzt haben, betrachten Sie diese Erinnerung bitte als gegenstandslos.",
    2: "leider konnte ich bislang keinen Zahlungseingang für die unten angeführte Rechnung feststellen. Ich ersuche Sie höflich, den offenen Betrag bis zum angegebenen Fälligkeitsdatum auf das untenstehende Konto zu überweisen.",
    3: "trotz meiner bisherigen Erinnerungen ist die unten angeführte Rechnung weiterhin unbeglichen. Ich ersuche Sie dringend, den offenen Betrag bis zum angegebenen Fälligkeitsdatum auf das untenstehende Konto zu überweisen.",
  };

  const p = app.practice!;
  let reminderTermDays = $state<number | null>(p.reminder_term_days ?? 14);
  let reminderFee = $state(formatMoney(p.reminder_fee ?? "0.00"));
  let reminderAttachment = $state<"reminder_pdf" | "invoice_pdf">(
    p.reminder_attachment === "invoice_pdf" ? "invoice_pdf" : "reminder_pdf",
  );
  let reminderText1 = $state(p.reminder_text_1 || DEFAULT_BODIES[1]);
  let reminderText2 = $state(p.reminder_text_2 || DEFAULT_BODIES[2]);
  let reminderText3 = $state(p.reminder_text_3 || DEFAULT_BODIES[3]);
  let busy = $state(false);
  let error = $state("");
  let errors = $state<Record<string, string>>({});

  async function submit(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy) return;
    const e: Record<string, string> = {};
    const days = reminderTermDays;
    if (days === null || !Number.isInteger(days) || days < 1 || days > 90) {
      e.reminder_term_days = "Bitte eine ganze Zahl von 1 bis 90 eingeben.";
    }
    const fee = parseMoney(reminderFee || "0");
    if (fee === null || fee.startsWith("-")) {
      e.reminder_fee = "Bitte einen Betrag ab 0,00 eingeben.";
    }
    errors = e;
    if (Object.keys(e).length) { error = "Bitte die markierten Felder prüfen."; return; }
    busy = true; error = "";
    try {
      await save("practice", {
        reminder_term_days: days!,
        reminder_fee: fee!,
        reminder_attachment: reminderAttachment,
        reminder_text_1: reminderText1.trim(),
        reminder_text_2: reminderText2.trim(),
        reminder_text_3: reminderText3.trim(),
      });
      await loadPractice();
      toast("Einstellungen für Zahlungserinnerungen gespeichert.");
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }
</script>

<ul class="explain muted">
  <li>Hier legen Sie Zahlungsfrist, Mahngebühr, PDF-Anhang und die Standardtexte für Zahlungserinnerungen und Mahnungen fest.</li>
  <li>Die E-Mail-Texte (Du und Sie) für Zahlungserinnerung, 1. Mahnung und 2. Mahnung bearbeiten Sie unter <a href={href("/einstellungen/rechnungen/vorlagen")}>Einstellungen → Rechnungen → E-Mail-Vorlagen</a>.</li>
</ul>
{#if error}<p class="msg error" role="alert">{error}</p>{/if}
<form class="card form" onsubmit={submit} novalidate>
  <fieldset><legend>Zahlungserinnerungen</legend>
    <div class="inline-fields">
      <Field label="Neue Zahlungsfrist (Tage)" id="r-rem-days" error={errors.reminder_term_days} help="Zahlungsfrist ab Erstellungsdatum der Erinnerung/Mahnung (1 bis 90 Tage, Standard 14).">
        <input id="r-rem-days" class="num" type="number" min="1" max="90" step="1" inputmode="numeric" bind:value={reminderTermDays}></Field>
      <Field label="Mahngebühr (€)" id="r-rem-fee" error={errors.reminder_fee} help="Standard-Mahnspesen (pro Schreiben änderbar; 0,00 = keine Gebühr).">
        <input id="r-rem-fee" class="num" type="text" inputmode="decimal" bind:value={reminderFee} autocomplete="off" onblur={() => { const m = parseMoney(reminderFee || "0"); if (m) reminderFee = formatMoney(m); }}></Field>
    </div>
    <Field label="PDF-Anhang bei Zahlungserinnerung (Stufe 1)" id="r-rem-att" help={["Wählt aus, welches PDF per E-Mail an eine Zahlungserinnerung angehängt wird (mit dem Rechnungs-Passwort geschützt).", "Bei 1. und 2. Mahnung wird immer das Mahnungs-PDF mit aktueller Frist und eventueller Gebühr angehängt."]}>
      <select id="r-rem-att" bind:value={reminderAttachment}>
        <option value="reminder_pdf">Eigenes PDF der Zahlungserinnerung mitschicken (Standard)</option>
        <option value="invoice_pdf">Originalrechnung noch einmal mitschicken</option>
      </select>
    </Field>
  </fieldset>
  <fieldset><legend>Standardtexte im PDF</legend>
    <Field label="Text: Zahlungserinnerung (Stufe 1)" id="r-rem-t1" help="Anrede und Rechnungsdaten werden im PDF automatisch ergänzt.">
      <textarea id="r-rem-t1" rows="4" bind:value={reminderText1} maxlength="10000"></textarea>
    </Field>
    <Field label="Text: 1. Mahnung (Stufe 2)" id="r-rem-t2">
      <textarea id="r-rem-t2" rows="4" bind:value={reminderText2} maxlength="10000"></textarea>
    </Field>
    <Field label="Text: 2. Mahnung (Stufe 3)" id="r-rem-t3">
      <textarea id="r-rem-t3" rows="4" bind:value={reminderText3} maxlength="10000"></textarea>
    </Field>
  </fieldset>
  <div class="actions"><button class="btn" class:busy disabled={busy}><Icon name="save" size={16} /> Speichern</button></div>
</form>
