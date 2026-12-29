<script lang="ts">
  // Finanzen (/finanzen[/<sub?>]): Einnahmen-Ausgaben Übersicht, Buchungen, Wiederkehrende Buchungen,
  // Fahrtenbuch (Kilometergeld & Taggeld), USt-Übersicht (Ist/Soll), Bankimport & Steuerberater-XLSX.
  import type {
    BankImportRow, BankPreview, BlobRef, Booking, BookingCategory, Client, Commands,
    FinanceSummary, FinanceVat, PaymentMethod, RecurringBooking, Trip,
  } from "../lib/api";
  import { ask } from "../lib/confirm.svelte";
  import { demo } from "../lib/env";
  import { base64ToBytes, euro, fileSize, formatDate, formatMoney, parseMoney, today } from "../lib/format";
  import { downloadPdf, printPdf } from "../lib/pdf";
  import { href } from "../lib/router.svelte";
  import { core, errorCode, errorText, list, remove, save, term, toast } from "../lib/state.svelte";
  import { PAYMENT_METHODS } from "../lib/texts";
  import { prepareUpload } from "../lib/upload";
  import ClientSelect from "../lib/components/ClientSelect.svelte";
  import DateInput from "../lib/components/DateInput.svelte";
  import Dialog from "../lib/components/Dialog.svelte";
  import Hint from "../lib/components/Hint.svelte";
  import Icon from "../lib/components/Icon.svelte";
  import PdfViewer from "../lib/components/PdfViewer.svelte";

  type SubTab = "uebersicht" | "buchungen" | "wiederkehrend" | "fahrtenbuch" | "ust" | "bankimport";
  const TABS: [SubTab, string][] = [
    ["uebersicht", "Übersicht"],
    ["buchungen", "Buchungen"],
    ["wiederkehrend", "Wiederkehrend"],
    ["fahrtenbuch", "Fahrtenbuch"],
    ["ust", "USt-Übersicht"],
    ["bankimport", "Bankimport"],
  ];
  const TAB_KEYS = new Set<string>(TABS.map(([k]) => k));
  const MONTH_NAMES = [
    "Jänner", "Februar", "März", "April", "Mai", "Juni",
    "Juli", "August", "September", "Oktober", "November", "Dezember",
  ];
  const INTERVAL_LABELS: Record<RecurringBooking["interval"], string> = {
    M: "monatlich",
    Q: "vierteljährlich",
    J: "jährlich",
  };
  const MAX_RECEIPT = 20 * 1024 * 1024;
  const BANK_SHOW = 200;

  let { sub = "uebersicht" }: { sub?: string } = $props();

  const normalizeTab = (v: string | undefined): SubTab =>
    (v && TAB_KEYS.has(v) ? (v as SubTab) : "uebersicht");

  // svelte-ignore state_referenced_locally (initial sub-tab synced below via $effect)
  let activeTab = $state<SubTab>(normalizeTab(sub));
  $effect(() => {
    if (sub && TAB_KEYS.has(sub)) activeTab = sub as SubTab;
  });

  let year = $state<number>(Number(today().slice(0, 4)) || 2026);
  let loading = $state(true);
  let busy = $state("");
  let error = $state("");

  // Core data
  let summary = $state<FinanceSummary | null>(null);
  let bookings = $state<Booking[]>([]);
  let categories = $state<BookingCategory[]>([]);
  let recurring = $state<RecurringBooking[]>([]);
  let trips = $state<Trip[]>([]);
  let clients = $state<Client[]>([]);

  // USt tab state
  let vatByPayment = $state(true);
  let vatData = $state<FinanceVat | null>(null);
  let vatLoading = $state(false);

  // Buchungen filter & dialog state
  let bookingKindFilter = $state<"all" | "A" | "E">("all");
  let bookingDialogOpen = $state(false);
  let bookingEditId = $state("");
  let bKind = $state<"A" | "E">("A");
  let bDate = $state(today());
  let bAmount = $state("");
  let bText = $state("");
  let bCategoryId = $state("");
  let bMethod = $state<PaymentMethod>("U");
  let bVat = $state("0");
  let bNumber = $state("");
  let bReceipt = $state<BlobRef | null>(null);
  let bError = $state("");

  // Recurring dialog state
  let recDialogOpen = $state(false);
  let recEditId = $state("");
  let rKind = $state<"A" | "E">("A");
  let rText = $state("");
  let rAmount = $state("");
  let rCategoryId = $state("");
  let rMethod = $state<PaymentMethod>("U");
  let rVat = $state("0");
  let rInterval = $state<"M" | "Q" | "J">("M");
  let rStart = $state(today());
  let rEnd = $state("");
  let rError = $state("");

  // Trip dialog & PDF preview state
  let tripDialogOpen = $state(false);
  let tripEditId = $state("");
  let tDate = $state(today());
  let tStartTime = $state("");
  let tEndDate = $state("");
  let tEndTime = $state("");
  let tOrigin = $state("");
  let tDestination = $state("");
  let tPurpose = $state("");
  let tKm = $state("");
  let tClientId = $state("");
  let tError = $state("");

  let tripsPdfOpen = $state(false);
  let tripsPdfData = $state("");
  let tripsPdfFilename = $state("");

  // Bank import state
  let bankText = $state("");
  let bankFileName = $state("");
  let bankPreview = $state<BankPreview | null>(null);
  let bankShowAll = $state(false);
  let bankCol = $state<{ text?: number; amount?: number; date?: number; partner?: number }>({});
  let bankChecked = $state<Record<number, boolean>>({});
  let bankKinds = $state<Record<number, "A" | "E">>({});
  let bankDates = $state<Record<number, string>>({});
  let bankTexts = $state<Record<number, string>>({});
  let bankCats = $state<Record<number, string>>({});
  let bankVats = $state<Record<number, string>>({});

  // Formatting & parsing helpers
  const formatTenths = (tenths: number): string => {
    const t = Math.max(0, Math.round(tenths || 0));
    return t % 10 === 0 ? String(t / 10) : (t / 10).toFixed(1).replace(".", ",");
  };
  const formatKm = (tenths: number): string =>
    (Math.max(0, Math.round(tenths || 0)) / 10).toFixed(1).replace(".", ",");
  const rateLabel = (tenths: number): string =>
    tenths === 0 ? "0 % (steuerfrei)" : `${formatTenths(tenths)} %`;

  function parseVat(input: string): number | null {
    const s = input.trim().replace(",", ".");
    if (!s) return 0;
    if (!/^\d+(\.\d)?$/.test(s)) return null;
    const tenths = Math.round(Number(s) * 10);
    return tenths >= 0 && tenths <= 990 ? tenths : null;
  }

  function parseKmTenths(input: string): number | null {
    const s = input.trim().replace(",", ".");
    if (!s) return 0;
    if (!/^\d+(\.\d)?$/.test(s)) return null;
    const tenths = Math.round(Number(s) * 10);
    return tenths >= 0 && tenths <= 10_000_000 ? tenths : null;
  }

  function splitVatPreview(amountStr: string, vatStr: string): { net: string; vat: string; gross: string; rate: number } | null {
    const rate = parseVat(vatStr);
    if (!rate || rate <= 0) return null;
    const m = amountStr.trim() ? parseMoney(amountStr) : null;
    if (!m || m.startsWith("-")) return null;
    const gross = Math.round(Number(m) * 100);
    const denom = 1000 + rate;
    const net = Math.floor((2 * gross * 1000 + denom) / (2 * denom));
    return { net: (net / 100).toFixed(2), vat: ((gross - net) / 100).toFixed(2), gross: (gross / 100).toFixed(2), rate };
  }

  const bookingVatPreview = $derived(splitVatPreview(bAmount, bVat));

  async function loadAll(targetYear = year): Promise<void> {
    error = "";
    try {
      const [sum, bList, cList, rList, tList, clList] = await Promise.all([
        core("finance_summary", { year: targetYear }),
        list("booking"),
        list("booking_category"),
        list("recurring_booking"),
        list("trip"),
        list("client"),
      ]);
      summary = sum;
      bookings = bList;
      categories = cList;
      recurring = rList;
      trips = tList;
      clients = clList;
    } catch (e) {
      error = errorText(e);
    } finally {
      loading = false;
    }
  }

  async function loadVat(targetYear = year, byPayment = vatByPayment): Promise<void> {
    vatLoading = true;
    try {
      vatData = await core("finance_vat", { year: targetYear, by_payment: byPayment });
    } catch (e) {
      error = errorText(e);
    } finally {
      vatLoading = false;
    }
  }

  void loadAll();

  $effect(() => {
    if (activeTab === "ust") void loadVat(year, vatByPayment);
  });

  async function changeYear(nextYear: number): Promise<void> {
    year = nextYear;
    await loadAll(nextYear);
    if (activeTab === "ust") await loadVat(nextYear, vatByPayment);
  }

  const yearChoices = $derived.by(() => {
    const ys = summary?.years?.length ? [...summary.years] : [year];
    if (!ys.includes(year)) ys.push(year);
    return ys.sort((a, b) => b - a);
  });

  // Filtered bookings for selected year and kind
  const yearPrefix = $derived(`${year}-`);
  const filteredBookings = $derived(
    bookings.filter((b) => b.date.startsWith(yearPrefix) && (bookingKindFilter === "all" || b.kind === bookingKindFilter)),
  );
  const bookingsSum = $derived.by(() => {
    let cents = 0;
    for (const b of filteredBookings) cents += Math.round(Number(b.amount) * 100) * (b.kind === "A" ? -1 : 1);
    return (cents / 100).toFixed(2);
  });

  // Due recurring bookings banner count
  const dueRecurringCount = $derived.by(() => {
    const t = today();
    return recurring.filter((r) => !!r.next_due && r.next_due <= t).length;
  });

  // Filtered trips for selected year
  const yearTrips = $derived(trips.filter((t) => t.date.startsWith(yearPrefix)));
  const yearTripsTotals = $derived.by(() => {
    let km = 0, kmMoney = 0, perDiem = 0;
    for (const t of yearTrips) {
      km += t.km;
      kmMoney += Math.round(Number(t.km_money ?? 0) * 100);
      perDiem += Math.round(Number(t.per_diem ?? 0) * 100);
    }
    return {
      km,
      kmMoney: (kmMoney / 100).toFixed(2),
      perDiem: (perDiem / 100).toFixed(2),
      overLimit: km > 300_000,
    };
  });

  // Rate totals helper for Übersicht
  function rateSum(rows: { count: number; net: string; vat: string; gross: string }[]) {
    let count = 0, net = 0, vat = 0, gross = 0;
    for (const r of rows) {
      count += r.count;
      net += Math.round(Number(r.net) * 100);
      vat += Math.round(Number(r.vat) * 100);
      gross += Math.round(Number(r.gross) * 100);
    }
    return { count, net: (net / 100).toFixed(2), vat: (vat / 100).toFixed(2), gross: (gross / 100).toFixed(2) };
  }

  // ---- Excel export ----
  async function exportXlsx(): Promise<void> {
    if (busy) return;
    busy = "xlsx"; error = "";
    try {
      const filename = `easyPrax-Finanzen-${year}.xlsx`;
      const args: Commands["finance_export_xlsx"]["args"] & { path?: string } = { year, filename };
      if (import.meta.env.VITE_CORE_BRIDGE) args.path = `${import.meta.env.VITE_CORE_BRIDGE_EXPORT_DIR ?? "."}/${filename}`;
      await core("finance_export_xlsx", args);
      toast(demo ? `Demo: Excel-Export (${filename}) im Browser simuliert.` : `Excel-Export ${year} gespeichert.`);
    } catch (e) {
      if (errorCode(e) !== "cancelled") error = errorText(e);
    } finally {
      busy = "";
    }
  }

  // ---- Bookings CRUD ----
  function openNewBooking(): void {
    bookingEditId = "";
    bKind = bookingKindFilter === "E" ? "E" : "A";
    bDate = year === Number(today().slice(0, 4)) ? today() : `${year}-01-01`;
    bAmount = "";
    bText = "";
    bCategoryId = "";
    bMethod = "U";
    bVat = "0";
    bNumber = "";
    bReceipt = null;
    bError = "";
    bookingDialogOpen = true;
  }

  function openEditBooking(b: Booking): void {
    bookingEditId = b.id;
    bKind = b.kind;
    bDate = b.date;
    bAmount = formatMoney(b.amount);
    bText = b.text;
    bCategoryId = b.category_id ?? "";
    bMethod = b.payment_method;
    bVat = formatTenths(b.vat_rate ?? 0);
    bNumber = b.number ? String(b.number) : "";
    bReceipt = b.receipt;
    bError = "";
    bookingDialogOpen = true;
  }

  async function fillNextIncomeNumber(): Promise<void> {
    if (busy) return;
    busy = "next-num"; bError = "";
    try {
      const y = Number(bDate.slice(0, 4)) || year;
      const res = await core("finance_next_income_number", { year: y });
      bNumber = String(res.number);
    } catch (e) {
      bError = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function uploadReceipt(input: HTMLInputElement): Promise<void> {
    const file = input.files?.[0];
    input.value = "";
    if (!file || busy) return;
    busy = "receipt-up"; bError = "";
    try {
      const up = await prepareUpload(file);
      if (up.size > MAX_RECEIPT) throw { code: "invalid", message: `„${file.name}“ ist größer als 20 MB.` };
      bReceipt = await core("blob_put", { name: up.name, mime: up.mime, data: up.data, purpose: "file" });
      toast("Beleg hochgeladen.");
    } catch (e) {
      bError = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function downloadReceipt(ref: BlobRef): Promise<void> {
    if (busy) return;
    busy = `rcpt-${ref.id}`; error = "";
    try {
      const b = await core("blob_get", { id: ref.id });
      const url = URL.createObjectURL(new Blob([base64ToBytes(b.data) as BlobPart], { type: b.mime || "application/octet-stream" }));
      const a = document.createElement("a");
      a.href = url;
      a.download = ref.name || b.name || "Beleg";
      document.body.append(a);
      a.click();
      a.remove();
      setTimeout(() => URL.revokeObjectURL(url), 10000);
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function saveBooking(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy) return;
    const m = parseMoney(bAmount);
    if (!bDate) { bError = "Bitte ein Datum eingeben."; return; }
    if (m === null || Number(m) <= 0) { bError = "Bitte einen Betrag ab 0,01 € eingeben."; return; }
    if (!bText.trim()) { bError = "Bitte einen Buchungstext eingeben."; return; }
    const vat = parseVat(bVat);
    if (vat === null) { bError = "USt-Satz: bitte 0 bis 99 % eingeben (höchstens eine Nachkommastelle)."; return; }
    let num: number | null = null;
    if (bKind === "E" && bNumber.trim()) {
      const parsed = Number(bNumber.trim());
      if (!Number.isInteger(parsed) || parsed <= 0) { bError = "Rechnungsnummer: bitte eine positive ganze Zahl eingeben."; return; }
      num = parsed;
    }
    busy = "save-booking"; bError = "";
    try {
      await save("booking", {
        kind: bKind,
        date: bDate,
        amount: m,
        text: bText.trim(),
        category_id: bCategoryId || null,
        payment_method: bMethod,
        vat_rate: vat,
        number: bKind === "E" ? num : null,
        receipt: bReceipt,
      }, bookingEditId || undefined);
      bookingDialogOpen = false;
      toast(bookingEditId ? "Buchung gespeichert." : "Buchung angelegt.");
      await loadAll(year);
    } catch (e) {
      bError = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function deleteBooking(b: Booking): Promise<void> {
    if (busy || !(await ask(`Buchung „${b.text}“ (${formatDate(b.date)}, ${euro(b.amount)}) löschen?`, "Löschen", true))) return;
    busy = `del-b-${b.id}`; error = "";
    try {
      await remove("booking", b.id);
      toast("Buchung gelöscht.");
      await loadAll(year);
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }

  // ---- Recurring bookings CRUD ----
  async function bookDueRecurring(): Promise<void> {
    if (busy) return;
    busy = "book-rec"; error = "";
    try {
      const res = await core("finance_book_recurring", {});
      toast(res.created === 0
        ? "Keine fälligen Daueraufträge zu buchen."
        : res.created === 1 ? "1 fällige Buchung erstellt." : `${res.created} fällige Buchungen erstellt.`);
      await loadAll(year);
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }

  function openNewRecurring(): void {
    recEditId = "";
    rKind = "A";
    rText = "";
    rAmount = "";
    rCategoryId = "";
    rMethod = "U";
    rVat = "0";
    rInterval = "M";
    rStart = today();
    rEnd = "";
    rError = "";
    recDialogOpen = true;
  }

  function openEditRecurring(r: RecurringBooking): void {
    recEditId = r.id;
    rKind = r.kind;
    rText = r.text;
    rAmount = formatMoney(r.amount);
    rCategoryId = r.category_id ?? "";
    rMethod = r.payment_method;
    rVat = formatTenths(r.vat_rate ?? 0);
    rInterval = r.interval;
    rStart = r.start;
    rEnd = r.end ?? "";
    rError = "";
    recDialogOpen = true;
  }

  async function saveRecurring(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy) return;
    const m = parseMoney(rAmount);
    if (!rText.trim()) { rError = "Bitte einen Text eingeben."; return; }
    if (m === null || Number(m) <= 0) { rError = "Bitte einen Betrag ab 0,01 € eingeben."; return; }
    const vat = parseVat(rVat);
    if (vat === null) { rError = "USt-Satz: bitte 0 bis 99 % eingeben (höchstens eine Nachkommastelle)."; return; }
    if (!rStart) { rError = "Bitte ein Startdatum eingeben."; return; }
    if (rEnd && rEnd < rStart) { rError = "Das Enddatum darf nicht vor dem Startdatum liegen."; return; }
    busy = "save-rec"; rError = "";
    try {
      await save("recurring_booking", {
        kind: rKind,
        amount: m,
        text: rText.trim(),
        category_id: rCategoryId || null,
        payment_method: rMethod,
        vat_rate: vat,
        interval: rInterval,
        start: rStart,
        end: rEnd || null,
      }, recEditId || undefined);
      recDialogOpen = false;
      toast(recEditId ? "Dauerauftrag gespeichert." : "Dauerauftrag angelegt.");
      await loadAll(year);
    } catch (e) {
      rError = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function deleteRecurring(r: RecurringBooking): Promise<void> {
    if (busy || !(await ask(`Dauerauftrag „${r.text}“ löschen? Bereits erstellte Buchungen bleiben erhalten.`, "Löschen", true))) return;
    busy = `del-r-${r.id}`; error = "";
    try {
      await remove("recurring_booking", r.id);
      toast("Dauerauftrag gelöscht.");
      await loadAll(year);
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }

  // ---- Fahrtenbuch (Trips) CRUD & PDF ----
  function openNewTrip(): void {
    tripEditId = "";
    tDate = year === Number(today().slice(0, 4)) ? today() : `${year}-01-01`;
    tStartTime = "";
    tEndDate = "";
    tEndTime = "";
    tOrigin = "";
    tDestination = "";
    tPurpose = "";
    tKm = "";
    tClientId = "";
    tError = "";
    tripDialogOpen = true;
  }

  function openEditTrip(t: Trip): void {
    tripEditId = t.id;
    tDate = t.date;
    tStartTime = t.start_time ?? "";
    tEndDate = t.end_date ?? "";
    tEndTime = t.end_time ?? "";
    tOrigin = t.origin;
    tDestination = t.destination;
    tPurpose = t.purpose;
    tKm = formatKm(t.km);
    tClientId = t.client_id ?? "";
    tError = "";
    tripDialogOpen = true;
  }

  async function saveTrip(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy) return;
    if (!tDate) { tError = "Bitte ein Datum eingeben."; return; }
    if (!tOrigin.trim() || !tDestination.trim()) { tError = "Bitte Abfahrtsort („Von“) und Zielort („Nach“) angeben."; return; }
    if (!tPurpose.trim()) { tError = "Bitte den Zweck der Fahrt angeben."; return; }
    const km = parseKmTenths(tKm);
    if (km === null) { tError = "Kilometer: bitte eine Zahl ab 0 mit höchstens einer Nachkommastelle eingeben (z. B. 12,5)."; return; }
    if (!!tStartTime.trim() !== !!tEndTime.trim()) { tError = "Für das Taggeld bitte Abfahrts- und Rückkehrzeit angeben (oder beide leer lassen)."; return; }
    busy = "save-trip"; tError = "";
    try {
      await save("trip", {
        date: tDate,
        start_time: tStartTime.trim() || null,
        end_date: tEndDate.trim() && tEndDate !== tDate ? tEndDate.trim() : null,
        end_time: tEndTime.trim() || null,
        origin: tOrigin.trim(),
        destination: tDestination.trim(),
        purpose: tPurpose.trim(),
        km,
        client_id: tClientId || null,
      }, tripEditId || undefined);
      tripDialogOpen = false;
      toast(tripEditId ? "Fahrt gespeichert." : "Fahrt angelegt.");
      await loadAll(year);
    } catch (e) {
      tError = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function deleteTrip(t: Trip): Promise<void> {
    if (busy || !(await ask(`Fahrt vom ${formatDate(t.date)} (${t.origin} – ${t.destination}) löschen?`, "Löschen", true))) return;
    busy = `del-t-${t.id}`; error = "";
    try {
      await remove("trip", t.id);
      toast("Fahrt gelöscht.");
      await loadAll(year);
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function openTripsPdf(): Promise<void> {
    if (busy) return;
    busy = "trips-pdf"; error = "";
    try {
      const res = await core("finance_trips_pdf", { year });
      tripsPdfData = res.pdf;
      tripsPdfFilename = res.filename;
      tripsPdfOpen = true;
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function printTripsPdf(): Promise<void> {
    if (busy || !tripsPdfData) return;
    busy = "trips-print";
    try { await printPdf(tripsPdfData); } catch { error = "Das Drucken hat nicht geklappt."; } finally { busy = ""; }
  }

  async function exportTripsPdf(): Promise<void> {
    if (busy) return;
    busy = "trips-export"; error = "";
    try {
      const filename = tripsPdfFilename || `Fahrtenbuch-${year}.pdf`;
      if (demo) {
        await core("finance_trips_export", { year, filename });
        if (tripsPdfData) downloadPdf(tripsPdfData, filename);
        toast("Demo: Fahrtenbuch-PDF wird als Download angeboten.");
      } else {
        const args: Commands["finance_trips_export"]["args"] & { path?: string } = { year, filename };
        if (import.meta.env.VITE_CORE_BRIDGE) args.path = `${import.meta.env.VITE_CORE_BRIDGE_EXPORT_DIR ?? "."}/${filename}`;
        await core("finance_trips_export", args);
        toast("Fahrtenbuch-PDF gespeichert.");
      }
    } catch (e) {
      if (errorCode(e) !== "cancelled") error = errorText(e);
    } finally {
      busy = "";
    }
  }

  function tripTimeRange(t: Trip): string {
    if (!t.start_time || !t.end_time) return "–";
    if (t.end_date && t.end_date !== t.date) return `${t.start_time} – ${formatDate(t.end_date)} ${t.end_time}`;
    return `${t.start_time} – ${t.end_time}`;
  }

  // ---- Bank import ----
  const bankVisibleRows = $derived(bankPreview ? (bankShowAll ? bankPreview.rows : bankPreview.rows.slice(0, BANK_SHOW)) : []);
  const bankSelectedRows = $derived(bankPreview ? bankPreview.rows.filter((r) => r.importable && bankChecked[r.line]) : []);
  const bankBad = $derived(bankSelectedRows.some((r) => !bankDates[r.line] || !bankTexts[r.line]?.trim() || parseVat(bankVats[r.line] ?? "0") === null));

  async function runBankPreview(keepCols = false): Promise<void> {
    if (!bankText.trim()) { error = "Bitte Zeilen aus dem Bankexport einfügen oder eine CSV-Datei wählen."; bankPreview = null; return; }
    busy = "bank-prev"; error = ""; bankShowAll = false;
    if (!keepCols) bankCol = {};
    try {
      const p = await core("finance_bank_preview", {
        text: bankText,
        text_column: bankCol.text,
        amount_column: bankCol.amount,
        date_column: bankCol.date,
        partner_column: bankCol.partner,
      });
      bankPreview = p;
      bankChecked = {}; bankKinds = {}; bankDates = {}; bankTexts = {}; bankCats = {}; bankVats = {};
      for (const r of p.rows) {
        bankChecked[r.line] = r.checked;
        bankKinds[r.line] = r.kind;
        bankDates[r.line] = r.date;
        bankTexts[r.line] = r.text;
        bankCats[r.line] = r.category_id ?? "";
        bankVats[r.line] = "0";
      }
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }

  function pickBankCol(which: "text" | "partner" | "amount" | "date", value: string): void {
    if (!bankPreview) return;
    bankCol = {
      text: bankPreview.text_column,
      partner: bankPreview.partner_column,
      amount: bankPreview.amount_column,
      date: bankPreview.date_column,
      [which]: Number(value),
    };
    void runBankPreview(true);
  }

  async function readBankFile(input: HTMLInputElement): Promise<void> {
    const file = input.files?.[0];
    input.value = "";
    if (!file) return;
    if (file.size > 10 * 1024 * 1024) { error = "Die Datei ist größer als 10 MB."; return; }
    const bytes = await file.arrayBuffer();
    try { bankText = new TextDecoder("utf-8", { fatal: true }).decode(bytes); } catch { bankText = new TextDecoder("windows-1252").decode(bytes); }
    bankFileName = file.name;
    await runBankPreview();
  }

  function toggleAllBank(checked: boolean): void {
    if (!bankPreview) return;
    const next = { ...bankChecked };
    for (const r of bankPreview.rows) if (r.importable) next[r.line] = checked;
    bankChecked = next;
  }

  async function runBankImport(): Promise<void> {
    if (!bankSelectedRows.length || bankBad || busy) return;
    const rows: BankImportRow[] = bankSelectedRows.map((r) => ({
      kind: bankKinds[r.line] ?? r.kind,
      date: bankDates[r.line],
      amount: r.amount,
      text: bankTexts[r.line].trim(),
      category_id: bankCats[r.line] || null,
      payment_method: "U",
      vat_rate: parseVat(bankVats[r.line] ?? "0") ?? 0,
    }));
    const dups = bankSelectedRows.filter((r) => r.duplicate).length;
    const invs = bankSelectedRows.filter((r) => r.invoice_match != null).length;
    const lines = [
      `${rows.length} Buchung(en) werden angelegt.`,
      dups ? `${dups} davon als mögliches Duplikat markiert.` : "",
      invs ? `${invs} davon enthalten eine Rechnungsnummer (Honorare sonst über Zahlungsimport buchen).` : "",
    ].filter(Boolean);
    if (!(await ask("Ausgewählte Buchungen übernehmen?", "Buchungen anlegen", false, lines))) return;
    busy = "bank-imp"; error = "";
    try {
      const res = await core("finance_bank_import", { rows });
      toast(`${res.imported} Buchung(en) angelegt.`);
      bankPreview = null;
      bankText = "";
      bankFileName = "";
      await loadAll(year);
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }
</script>

<div class="row fin-head">
  <h1>Finanzen</h1>
  <div class="acts">
    <label class="year-pick">
      <span class="sr-only">Jahr</span>
      <select aria-label="Jahr" value={String(year)} onchange={(e) => void changeYear(Number(e.currentTarget.value))}>
        {#each yearChoices as y (y)}<option value={String(y)}>{y}</option>{/each}
      </select>
    </label>
    <button type="button" class="btn" class:busy={busy === "xlsx"} disabled={!!busy} onclick={exportXlsx}>Excel-Export (.xlsx)</button>
    <a class="iconbtn" href={href("/einstellungen/finanzen")} title="Einstellungen" aria-label="Finanzen: Einstellungen"><Icon name="gear" size={22} /></a>
  </div>
</div>

<div class="tabs fin-tabs" role="tablist" aria-label="Bereiche Finanzen">
  {#each TABS as [key, label] (key)}
    <button type="button" role="tab" aria-selected={activeTab === key} class="tabbtn" class:active={activeTab === key} onclick={() => (activeTab = key)}>{label}</button>
  {/each}
</div>

{#if error}<p class="msg error" role="alert">{error}</p>{/if}

{#if loading}
  <p class="muted busy">Wird geladen</p>
{:else if activeTab === "uebersicht" && summary}
  <ul class="explain muted">
    <li>Einnahmen-Ausgaben-Übersicht nach Zahlungseingang (Zufluss-Abfluss-Prinzip), Bruttobeträge in Euro.</li>
    <li>Der Excel-Export (.xlsx) enthält 5 Tabellenblätter für die Steuerberatung und keine Namen von {term("Klient:innen")}.</li>
  </ul>

  {#if summary.trips.over_limit}
    <p class="msg warning" role="alert">
      <strong>Achtung 30.000-km-Grenze:</strong> Im Jahr {year} wurden {formatKm(summary.trips.km_tenths)} km erfasst. In Österreich ist das amtliche Kilometergeld auf 30.000 km pro Kalenderjahr begrenzt.
    </p>
  {/if}

  <div class="card scroll">
    <h2>Monatsübersicht {year}</h2>
    <table class="reflow">
      <thead><tr>
        <th>Monat</th>
        <th class="num">Honorare</th>
        <th class="num">Zusatzeinnahmen</th>
        <th class="num">Einnahmen</th>
        <th class="num">Ausgaben</th>
        <th class="num">Ergebnis</th>
      </tr></thead>
      <tbody>
        {#each summary.months as m (m.month)}
          <tr>
            <td data-label="Monat">{MONTH_NAMES[m.month - 1] ?? `Monat ${m.month}`}</td>
            <td class="num" data-label="Honorare">{euro(m.invoices)}</td>
            <td class="num" data-label="Zusatzeinnahmen">{euro(m.extra)}</td>
            <td class="num" data-label="Einnahmen">{euro(m.income)}</td>
            <td class="num" data-label="Ausgaben">{euro(m.expenses)}</td>
            <td class="num" data-label="Ergebnis">{euro(m.result)}</td>
          </tr>
        {/each}
        <tr class="total">
          <td data-label="Monat">Summe {year}</td>
          <td class="num" data-label="Honorare">{euro(summary.total.invoices)}</td>
          <td class="num" data-label="Zusatzeinnahmen">{euro(summary.total.extra)}</td>
          <td class="num" data-label="Einnahmen">{euro(summary.total.income)}</td>
          <td class="num" data-label="Ausgaben">{euro(summary.total.expenses)}</td>
          <td class="num" data-label="Ergebnis">{euro(summary.total.result)}</td>
        </tr>
      </tbody>
    </table>
  </div>

  <div class="card">
    <h2>Fahrtenbuch {year}</h2>
    <p class="muted">Kilometergeld und Taggeld sind nicht in den Ausgaben oben enthalten.</p>
    <dl class="wide">
      <dt>Fahrten</dt><dd class="num-val">{summary.trips.count}</dd>
      <dt>Kilometer</dt><dd class="num-val">{formatKm(summary.trips.km_tenths)} km</dd>
      <dt>Kilometergeld</dt><dd class="num-val">{euro(summary.trips.km_money)}</dd>
      <dt>Taggeld</dt><dd class="num-val">{euro(summary.trips.per_diem)}</dd>
      <dt>Ergebnis nach Fahrtenbuch</dt><dd class="num-val"><strong>{euro(summary.trips.after_trips)}</strong></dd>
    </dl>
  </div>

  <div class="grid">
    <div class="card scroll">
      <h2>Einnahmen nach USt-Satz ({year})</h2>
      {#if summary.income_rates.length}
        {@const sumInc = rateSum(summary.income_rates)}
        <table class="reflow">
          <thead><tr>
            <th>USt-Satz</th>
            <th class="num">Belege</th>
            <th class="num">Netto</th>
            <th class="num">USt</th>
            <th class="num">Brutto</th>
          </tr></thead>
          <tbody>
            {#each summary.income_rates as r (r.rate)}
              <tr>
                <td data-label="USt-Satz">{rateLabel(r.rate)}</td>
                <td class="num" data-label="Belege">{r.count}</td>
                <td class="num" data-label="Netto">{euro(r.net)}</td>
                <td class="num" data-label="USt">{euro(r.vat)}</td>
                <td class="num" data-label="Brutto">{euro(r.gross)}</td>
              </tr>
            {/each}
            <tr class="total">
              <td data-label="USt-Satz">Summe</td>
              <td class="num" data-label="Belege">{sumInc.count}</td>
              <td class="num" data-label="Netto">{euro(sumInc.net)}</td>
              <td class="num" data-label="USt">{euro(sumInc.vat)}</td>
              <td class="num" data-label="Brutto">{euro(sumInc.gross)}</td>
            </tr>
          </tbody>
        </table>
      {:else}
        <p class="muted">Keine Einnahmen in {year}.</p>
      {/if}
    </div>

    <div class="card scroll">
      <h2>Ausgaben nach USt-Satz ({year})</h2>
      {#if summary.expense_rates.length}
        {@const sumExp = rateSum(summary.expense_rates)}
        <table class="reflow">
          <thead><tr>
            <th>USt-Satz</th>
            <th class="num">Belege</th>
            <th class="num">Netto</th>
            <th class="num">USt</th>
            <th class="num">Brutto</th>
          </tr></thead>
          <tbody>
            {#each summary.expense_rates as r (r.rate)}
              <tr>
                <td data-label="USt-Satz">{rateLabel(r.rate)}</td>
                <td class="num" data-label="Belege">{r.count}</td>
                <td class="num" data-label="Netto">{euro(r.net)}</td>
                <td class="num" data-label="USt">{euro(r.vat)}</td>
                <td class="num" data-label="Brutto">{euro(r.gross)}</td>
              </tr>
            {/each}
            <tr class="total">
              <td data-label="USt-Satz">Summe</td>
              <td class="num" data-label="Belege">{sumExp.count}</td>
              <td class="num" data-label="Netto">{euro(sumExp.net)}</td>
              <td class="num" data-label="USt">{euro(sumExp.vat)}</td>
              <td class="num" data-label="Brutto">{euro(sumExp.gross)}</td>
            </tr>
          </tbody>
        </table>
      {:else}
        <p class="muted">Keine Ausgaben in {year}.</p>
      {/if}
    </div>
  </div>

{:else if activeTab === "buchungen"}
  <div class="row toolbar">
    <div class="segmented" role="group" aria-label="Art filtern">
      <button type="button" class:on={bookingKindFilter === "all"} aria-pressed={bookingKindFilter === "all"} onclick={() => (bookingKindFilter = "all")}>Alle</button>
      <button type="button" class:on={bookingKindFilter === "A"} aria-pressed={bookingKindFilter === "A"} onclick={() => (bookingKindFilter = "A")}>Ausgaben</button>
      <button type="button" class:on={bookingKindFilter === "E"} aria-pressed={bookingKindFilter === "E"} onclick={() => (bookingKindFilter = "E")}>Zusatzeinnahmen</button>
    </div>
    <button type="button" class="btn" disabled={!!busy} onclick={openNewBooking}>+ Neue Buchung</button>
  </div>

  <div class="card scroll">
    <table class="reflow">
      <thead><tr>
        <th class="num">Datum</th>
        <th>Art</th>
        <th>Text</th>
        <th>Kategorie</th>
        <th>Zahlungsart</th>
        <th class="num">USt</th>
        <th class="num">Betrag</th>
        <th>Beleg</th>
        <th class="rowacts">Aktionen</th>
      </tr></thead>
      <tbody>
        {#each filteredBookings as b (b.id)}
          <tr>
            <td class="num" data-label="Datum">{formatDate(b.date)}</td>
            <td data-label="Art">
              <span class="tag" class:ok={b.kind === "E"}>{b.kind === "E" ? "Zusatzeinnahme" : "Ausgabe"}</span>
              {#if b.number}<span class="muted"> Nr. {b.number}</span>{/if}
            </td>
            <td class="wrap" data-label="Text">{b.text}</td>
            <td data-label="Kategorie">{b.category_name || "–"}</td>
            <td data-label="Zahlungsart">{PAYMENT_METHODS[b.payment_method] ?? ""}</td>
            <td class="num" data-label="USt">{(b.vat_rate ?? 0) > 0 ? `${formatTenths(b.vat_rate)} %` : "–"}</td>
            <td class="num" data-label="Betrag">{b.kind === "A" ? `-${euro(b.amount)}` : euro(b.amount)}</td>
            <td data-label="Beleg">
              {#if b.receipt}
                <button type="button" class="link" disabled={!!busy} onclick={() => downloadReceipt(b.receipt!)}>
                  <Icon name="file" size={15} /> {b.receipt.name}
                </button>
              {:else}–{/if}
            </td>
            <td class="rowacts" data-label="Aktionen">
              <button type="button" class="act" disabled={!!busy} title="Bearbeiten" aria-label="Buchung {b.text} bearbeiten" onclick={() => openEditBooking(b)}><Icon name="edit" /></button>
              <button type="button" class="act" class:busy={busy === `del-b-${b.id}`} disabled={!!busy} title="Löschen" aria-label="Buchung {b.text} löschen" onclick={() => deleteBooking(b)}><Icon name="trash" /></button>
            </td>
          </tr>
        {:else}
          <tr><td colspan="9" class="muted">Keine Buchungen im Jahr {year}.</td></tr>
        {/each}
        {#if filteredBookings.length}
          <tr class="total">
            <td colspan="6" data-label="Summe">Saldo ({filteredBookings.length} Buchungen)</td>
            <td class="num" data-label="Betrag">{euro(bookingsSum)}</td>
            <td colspan="2"></td>
          </tr>
        {/if}
      </tbody>
    </table>
  </div>

{:else if activeTab === "wiederkehrend"}
  <ul class="explain muted">
    <li>Daueraufträge erzeugen beim Klick auf „Fällige jetzt buchen“ automatisch alle fälligen Buchungen bis heute.</li>
    <li>Manuell gelöschte Einzelbuchungen eines Dauerauftrags werden nicht erneut angelegt.</li>
  </ul>

  {#if dueRecurringCount > 0}
    <p class="msg warning" role="status">
      {dueRecurringCount === 1 ? "1 Dauerauftrag ist fällig." : `${dueRecurringCount} Daueraufträge sind fällig.`}
      <button type="button" class="btn small" class:busy={busy === "book-rec"} disabled={!!busy} onclick={bookDueRecurring}>Fällige jetzt buchen</button>
    </p>
  {/if}

  <div class="row toolbar">
    <button type="button" class="btn secondary" class:busy={busy === "book-rec"} disabled={!!busy} onclick={bookDueRecurring}>Fällige jetzt buchen</button>
    <button type="button" class="btn" disabled={!!busy} onclick={openNewRecurring}>+ Neuer Dauerauftrag</button>
  </div>

  <div class="card scroll">
    <table class="reflow">
      <thead><tr>
        <th>Art</th>
        <th>Text</th>
        <th>Kategorie</th>
        <th>Rhythmus</th>
        <th class="num">Betrag</th>
        <th class="num">Start</th>
        <th class="num">Ende</th>
        <th class="num">Nächste Fälligkeit</th>
        <th class="num">Gebucht bis</th>
        <th class="rowacts">Aktionen</th>
      </tr></thead>
      <tbody>
        {#each recurring as r (r.id)}
          <tr>
            <td data-label="Art"><span class="tag" class:ok={r.kind === "E"}>{r.kind === "E" ? "Zusatzeinnahme" : "Ausgabe"}</span></td>
            <td class="wrap" data-label="Text">{r.text}</td>
            <td data-label="Kategorie">{r.category_name || "–"}</td>
            <td data-label="Rhythmus">{INTERVAL_LABELS[r.interval]}</td>
            <td class="num" data-label="Betrag">{euro(r.amount)}</td>
            <td class="num" data-label="Start">{formatDate(r.start)}</td>
            <td class="num" data-label="Ende">{r.end ? formatDate(r.end) : "unbefristet"}</td>
            <td class="num" data-label="Nächste Fälligkeit">
              {#if r.next_due}
                {formatDate(r.next_due)}
                {#if r.next_due <= today()} <span class="tag warn">fällig</span>{/if}
              {:else}–{/if}
            </td>
            <td class="num" data-label="Gebucht bis">{r.booked_until ? formatDate(r.booked_until) : "–"}</td>
            <td class="rowacts" data-label="Aktionen">
              <button type="button" class="act" disabled={!!busy} title="Bearbeiten" aria-label="Dauerauftrag {r.text} bearbeiten" onclick={() => openEditRecurring(r)}><Icon name="edit" /></button>
              <button type="button" class="act" class:busy={busy === `del-r-${r.id}`} disabled={!!busy} title="Löschen" aria-label="Dauerauftrag {r.text} löschen" onclick={() => deleteRecurring(r)}><Icon name="trash" /></button>
            </td>
          </tr>
        {:else}
          <tr><td colspan="10" class="muted">Noch keine wiederkehrenden Buchungen angelegt.</td></tr>
        {/each}
      </tbody>
    </table>
  </div>

{:else if activeTab === "fahrtenbuch"}
  <ul class="explain muted">
    <li>Dokumentiert berufliche Fahrten mit automatischer Berechnung von Kilometergeld und österreichischem Taggeld.</li>
    <li>Im Feld „Zweck“ bitte keine Namen von {term("Klient:innen")} eintragen — das Feld wird im PDF und Excel-Export ausgegeben.</li>
  </ul>

  {#if yearTripsTotals.overLimit || summary?.trips.over_limit}
    <p class="msg warning" role="alert">
      <strong>Achtung 30.000-km-Grenze:</strong> Im Jahr {year} wurden {formatKm(yearTripsTotals.km)} km erfasst (gesetzliche Obergrenze für amtliches Kilometergeld: 30.000 km/Jahr).
    </p>
  {/if}

  <div class="row toolbar">
    <div class="acts">
      <button type="button" class="btn secondary" class:busy={busy === "trips-pdf"} disabled={!!busy} onclick={openTripsPdf}>Fahrtenbuch PDF</button>
      <button type="button" class="btn secondary" class:busy={busy === "trips-export"} disabled={!!busy} onclick={exportTripsPdf}>PDF speichern unter …</button>
    </div>
    <button type="button" class="btn" disabled={!!busy} onclick={openNewTrip}>+ Neue Fahrt</button>
  </div>

  <div class="card scroll">
    <table class="reflow">
      <thead><tr>
        <th class="num">Datum</th>
        <th>Zeit</th>
        <th>Strecke</th>
        <th>Zweck</th>
        <th class="num">km</th>
        <th class="num">Satz</th>
        <th class="num">Kilometergeld</th>
        <th class="num">Stunden</th>
        <th class="num">Taggeld</th>
        <th class="rowacts">Aktionen</th>
      </tr></thead>
      <tbody>
        {#each yearTrips as t (t.id)}
          <tr>
            <td class="num" data-label="Datum">{formatDate(t.date)}</td>
            <td data-label="Zeit">{tripTimeRange(t)}</td>
            <td class="wrap" data-label="Strecke">{t.origin} – {t.destination}</td>
            <td class="wrap" data-label="Zweck">
              {t.purpose}
              {#if t.client_name}<br><small class="muted">intern: {t.client_name}</small>{/if}
            </td>
            <td class="num" data-label="km">{formatKm(t.km)}</td>
            <td class="num" data-label="Satz">{euro(t.rate)}</td>
            <td class="num" data-label="Kilometergeld">{euro(t.km_money)}</td>
            <td class="num" data-label="Stunden">{t.hours != null ? t.hours.toFixed(2).replace(".", ",") : "–"}</td>
            <td class="num" data-label="Taggeld">{euro(t.per_diem)}</td>
            <td class="rowacts" data-label="Aktionen">
              <button type="button" class="act" disabled={!!busy} title="Bearbeiten" aria-label="Fahrt vom {formatDate(t.date)} bearbeiten" onclick={() => openEditTrip(t)}><Icon name="edit" /></button>
              <button type="button" class="act" class:busy={busy === `del-t-${t.id}`} disabled={!!busy} title="Löschen" aria-label="Fahrt vom {formatDate(t.date)} löschen" onclick={() => deleteTrip(t)}><Icon name="trash" /></button>
            </td>
          </tr>
        {:else}
          <tr><td colspan="10" class="muted">Keine Fahrten im Jahr {year}.</td></tr>
        {/each}
        {#if yearTrips.length}
          <tr class="total">
            <td colspan="4" data-label="Summe">Summe {year} ({yearTrips.length} Fahrten)</td>
            <td class="num" data-label="km">{formatKm(yearTripsTotals.km)}</td>
            <td data-label="Satz"></td>
            <td class="num" data-label="Kilometergeld">{euro(yearTripsTotals.kmMoney)}</td>
            <td data-label="Stunden"></td>
            <td class="num" data-label="Taggeld">{euro(yearTripsTotals.perDiem)}</td>
            <td></td>
          </tr>
        {/if}
      </tbody>
    </table>
  </div>

{:else if activeTab === "ust"}
  <div class="row toolbar">
    <div class="segmented" role="group" aria-label="Besteuerungsart">
      <button type="button" class:on={vatByPayment} aria-pressed={vatByPayment} onclick={() => { vatByPayment = true; void loadVat(year, true); }}>Ist-Besteuerung (Zahlungseingang)</button>
      <button type="button" class:on={!vatByPayment} aria-pressed={!vatByPayment} onclick={() => { vatByPayment = false; void loadVat(year, false); }}>Soll-Besteuerung (Rechnungsdatum)</button>
    </div>
  </div>

  <Hint><ul>
    <li>Ist-Besteuerung ordnet Honorare nach Zahlungseingang (bzw. Datum bei Bar/Karte), Soll-Besteuerung nach Rechnungsdatum.</li>
    <li>Vorsteuer aus Ausgaben wird jeweils von der Umsatzsteuer abgezogen (Zahllast / Gutschrift).</li>
  </ul></Hint>

  {#if vatLoading || !vatData}
    <p class="muted busy">Wird geladen</p>
  {:else}
    <div class="card scroll">
      <h2>Quartalsübersicht {year} ({vatData.by_payment ? "Ist-Besteuerung" : "Soll-Besteuerung"})</h2>
      <table class="reflow">
        <thead><tr>
          <th>Zeitraum</th>
          <th>USt-Satz</th>
          <th class="num">Netto</th>
          <th class="num">USt</th>
          <th class="num">Brutto</th>
          <th class="num">Vorsteuer (Ausgaben)</th>
          <th class="num">Zahllast</th>
        </tr></thead>
        <tbody>
          {#each vatData.quarters as q (q.quarter)}
            {#if q.rates.length}
              {#each q.rates as r, idx (r.rate)}
                <tr>
                  <td data-label="Zeitraum">{idx === 0 ? `Q${q.quarter} ${year}` : ""}</td>
                  <td data-label="USt-Satz">{rateLabel(r.rate)}</td>
                  <td class="num" data-label="Netto">{euro(r.net)}</td>
                  <td class="num" data-label="USt">{euro(r.vat)}</td>
                  <td class="num" data-label="Brutto">{euro(r.gross)}</td>
                  <td class="num" data-label="Vorsteuer (Ausgaben)">{idx === 0 ? euro(q.expense_vat_sum) : ""}</td>
                  <td class="num" data-label="Zahllast">{idx === 0 ? euro(q.payable_vat) : ""}</td>
                </tr>
              {/each}
              {#if q.rates.length > 1}
                <tr class="subtotal">
                  <td data-label="Zeitraum">Summe Q{q.quarter}</td>
                  <td data-label="USt-Satz"></td>
                  <td class="num" data-label="Netto">{euro(q.net_sum)}</td>
                  <td class="num" data-label="USt">{euro(q.vat_sum)}</td>
                  <td class="num" data-label="Brutto">{euro(q.gross_sum)}</td>
                  <td class="num" data-label="Vorsteuer (Ausgaben)">{euro(q.expense_vat_sum)}</td>
                  <td class="num" data-label="Zahllast">{euro(q.payable_vat)}</td>
                </tr>
              {/if}
            {:else}
              <tr>
                <td data-label="Zeitraum">Q{q.quarter} {year}</td>
                <td class="muted" data-label="USt-Satz">keine Einnahmen</td>
                <td class="num" data-label="Netto">{euro(q.net_sum)}</td>
                <td class="num" data-label="USt">{euro(q.vat_sum)}</td>
                <td class="num" data-label="Brutto">{euro(q.gross_sum)}</td>
                <td class="num" data-label="Vorsteuer (Ausgaben)">{euro(q.expense_vat_sum)}</td>
                <td class="num" data-label="Zahllast">{euro(q.payable_vat)}</td>
              </tr>
            {/if}
          {/each}

          {#each vatData.rates as r, idx (r.rate)}
            <tr class="year-rate">
              <td data-label="Zeitraum">{idx === 0 ? `Jahr ${year} gesamt` : ""}</td>
              <td data-label="USt-Satz">{rateLabel(r.rate)}</td>
              <td class="num" data-label="Netto">{euro(r.net)}</td>
              <td class="num" data-label="USt">{euro(r.vat)}</td>
              <td class="num" data-label="Brutto">{euro(r.gross)}</td>
              <td class="num" data-label="Vorsteuer (Ausgaben)"></td>
              <td class="num" data-label="Zahllast"></td>
            </tr>
          {/each}
          <tr class="total">
            <td colspan="2" data-label="Zeitraum">Gesamt {year}</td>
            <td class="num" data-label="Netto">{euro(vatData.net_sum)}</td>
            <td class="num" data-label="USt">{euro(vatData.vat_sum)}</td>
            <td class="num" data-label="Brutto">{euro(vatData.gross_sum)}</td>
            <td class="num" data-label="Vorsteuer (Ausgaben)">{euro(vatData.expense_vat_sum)}</td>
            <td class="num" data-label="Zahllast">{euro(vatData.payable_vat)}</td>
          </tr>
        </tbody>
      </table>
    </div>

    <div class="card scroll">
      <h2>Vorsteuer aus Ausgaben ({year})</h2>
      {#if vatData.expense_rates.length}
        <table class="reflow">
          <thead><tr>
            <th>USt-Satz</th>
            <th class="num">Belege</th>
            <th class="num">Netto</th>
            <th class="num">Vorsteuer</th>
            <th class="num">Brutto</th>
          </tr></thead>
          <tbody>
            {#each vatData.expense_rates as r (r.rate)}
              <tr>
                <td data-label="USt-Satz">{rateLabel(r.rate)}</td>
                <td class="num" data-label="Belege">{r.count}</td>
                <td class="num" data-label="Netto">{euro(r.net)}</td>
                <td class="num" data-label="Vorsteuer">{euro(r.vat)}</td>
                <td class="num" data-label="Brutto">{euro(r.gross)}</td>
              </tr>
            {/each}
            <tr class="total">
              <td colspan="2" data-label="USt-Satz">Summe Ausgaben {year}</td>
              <td class="num" data-label="Netto">{euro(vatData.expense_net_sum)}</td>
              <td class="num" data-label="Vorsteuer">{euro(vatData.expense_vat_sum)}</td>
              <td class="num" data-label="Brutto">{euro(vatData.expense_gross_sum)}</td>
            </tr>
          </tbody>
        </table>
      {:else}
        <p class="muted">Keine Ausgaben mit Vorsteuer im Jahr {year}.</p>
      {/if}
    </div>
  {/if}

{:else if activeTab === "bankimport"}
  <ul class="explain muted">
    <li>CSV- oder TSV-Zeilen aus dem Bankexport einfügen (oder Datei wählen) und mit „Vorschau“ prüfen.</li>
    <li>Negative Beträge werden als Ausgaben vorangehakt; positive Gutschriften und mögliche Duplikate bleiben abgewählt.</li>
    <li>Einnahmen mit Rechnungsnummer bitte über Rechnungen → Zahlungsimport verbuchen, nicht doppelt als Zusatzeinnahme.</li>
    <li>Der eingefügte Text wird nicht gespeichert; nur die ausgewählten Buchungen werden angelegt.</li>
  </ul>

  <div class="card form wide">
    <div class="field">
      <label for="bank-text">Bankexport einfügen (CSV / TSV)</label>
      <textarea id="bank-text" rows="7" bind:value={bankText} placeholder="Buchungsdatum;Partnername;Verwendungszweck;Betrag&#10;15.01.2026;Hausverwaltung;Miete Jänner;-650,00" spellcheck="false"></textarea>
    </div>
    <div class="field">
      <label for="bank-file">oder CSV-Datei wählen</label>
      <input id="bank-file" type="file" accept=".csv,.txt,.tsv,text/csv,text/plain" onchange={(e) => readBankFile(e.currentTarget)}>
      {#if bankFileName}<small>Gelesen: {bankFileName}</small>{/if}
    </div>
    <div class="actions">
      <button type="button" class="btn secondary" class:busy={busy === "bank-prev"} disabled={!!busy} onclick={() => runBankPreview()}>Vorschau</button>
    </div>
  </div>

  {#if bankPreview}
    {#each bankPreview.problems as p (p)}<p class="msg error" role="alert">{p}</p>{/each}
    {#if bankPreview.header.length > 1}
      <div class="card form wide">
        <div class="inline-fields">
          <div class="field"><label for="bc-text">Verwendungszweck / Text</label>
            <select id="bc-text" value={String(bankPreview.text_column)} disabled={!!busy} onchange={(e) => pickBankCol("text", e.currentTarget.value)}>
              <option value="-1">– keine –</option>
              {#each bankPreview.header as h, i (i)}<option value={String(i)}>{h || `Spalte ${i + 1}`}</option>{/each}
            </select></div>
          <div class="field"><label for="bc-partner">Partner / Empfänger</label>
            <select id="bc-partner" value={String(bankPreview.partner_column)} disabled={!!busy} onchange={(e) => pickBankCol("partner", e.currentTarget.value)}>
              <option value="-1">– keine –</option>
              {#each bankPreview.header as h, i (i)}<option value={String(i)}>{h || `Spalte ${i + 1}`}</option>{/each}
            </select></div>
          <div class="field"><label for="bc-amount">Betrag</label>
            <select id="bc-amount" value={String(bankPreview.amount_column)} disabled={!!busy} onchange={(e) => pickBankCol("amount", e.currentTarget.value)}>
              <option value="-1">– keine –</option>
              {#each bankPreview.header as h, i (i)}<option value={String(i)}>{h || `Spalte ${i + 1}`}</option>{/each}
            </select></div>
          <div class="field"><label for="bc-date">Datum</label>
            <select id="bc-date" value={String(bankPreview.date_column)} disabled={!!busy} onchange={(e) => pickBankCol("date", e.currentTarget.value)}>
              <option value="-1">– keine –</option>
              {#each bankPreview.header as h, i (i)}<option value={String(i)}>{h || `Spalte ${i + 1}`}</option>{/each}
            </select></div>
        </div>
      </div>
    {/if}

    {#if bankPreview.rows.length}
      <div class="row">
        <h2>Vorschau ({bankSelectedRows.length} von {bankPreview.rows.length} ausgewählt)</h2>
        <div class="acts">
          <button type="button" class="btn small secondary" onclick={() => toggleAllBank(true)}>Alle auswählen</button>
          <button type="button" class="btn small secondary" onclick={() => toggleAllBank(false)}>Keine</button>
        </div>
      </div>

      <div class="card scroll">
        <table class="reflow import-preview">
          <thead><tr>
            <th><span class="sr-only">Übernehmen</span></th>
            <th>Art</th>
            <th>Datum</th>
            <th class="num">Betrag</th>
            <th>Text</th>
            <th>Kategorie</th>
            <th class="num">USt (%)</th>
            <th>Hinweis</th>
          </tr></thead>
          <tbody>
            {#each bankVisibleRows as r (r.line)}
              <tr class:bad={!r.importable}>
                <td data-label="Übernehmen">
                  <input type="checkbox" aria-label="Zeile {r.line} übernehmen" disabled={!r.importable || !!busy} bind:checked={bankChecked[r.line]}>
                </td>
                <td data-label="Art">
                  {#if r.importable}
                    <select class="cell-sel" aria-label="Art Zeile {r.line}" bind:value={bankKinds[r.line]}>
                      <option value="A">Ausgabe</option>
                      <option value="E">Einnahme</option>
                    </select>
                  {:else}–{/if}
                </td>
                <td data-label="Datum">
                  {#if r.importable}
                    <DateInput id="bank-date-{r.line}" bind:value={bankDates[r.line]} />
                  {:else}{formatDate(r.date)}{/if}
                </td>
                <td class="num" data-label="Betrag">{r.importable ? euro(r.amount) : "–"}</td>
                <td class="wrap" data-label="Text">
                  {#if r.importable}
                    <input type="text" class="cell-in" aria-label="Text Zeile {r.line}" bind:value={bankTexts[r.line]} maxlength="300">
                  {:else}{r.text}{/if}
                </td>
                <td data-label="Kategorie">
                  {#if r.importable}
                    <select class="cell-sel" aria-label="Kategorie Zeile {r.line}" bind:value={bankCats[r.line]}>
                      <option value="">– keine –</option>
                      {#each categories as c (c.id)}<option value={c.id}>{c.name}</option>{/each}
                    </select>
                  {/if}
                </td>
                <td class="num" data-label="USt (%)">
                  {#if r.importable}
                    <input type="text" class="num cell-vat" inputmode="decimal" aria-label="USt-Satz Zeile {r.line}" bind:value={bankVats[r.line]} maxlength="5">
                  {/if}
                </td>
                <td class="wrap" data-label="Hinweis">
                  {#if r.duplicate}<span class="tag warn">Duplikat</span>{/if}
                  {#if r.invoice_match}<span class="tag open">Rechnung {r.invoice_match}</span>{/if}
                  {#if r.message}<span class="muted">{r.message}</span>{/if}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
        {#if bankPreview.rows.length > BANK_SHOW && !bankShowAll}
          <p class="muted">Die ersten {BANK_SHOW} von {bankPreview.rows.length} Zeilen werden gezeigt.
            <button type="button" class="btn secondary small" onclick={() => (bankShowAll = true)}>Alle anzeigen</button></p>
        {/if}
      </div>

      <div class="actions gap">
        <button type="button" class="btn" class:busy={busy === "bank-imp"} disabled={!bankSelectedRows.length || bankBad || !!busy} onclick={runBankImport}>
          Ausgewählte buchen ({bankSelectedRows.length})
        </button>
        {#if !bankSelectedRows.length}<span class="muted">Keine Zeile ausgewählt.</span>
        {:else if bankBad}<span class="muted">Bitte Datum, Text und USt-Satz bei allen ausgewählten Zeilen prüfen.</span>{/if}
      </div>
    {/if}
  {/if}
{/if}

<!-- Booking create / edit dialog (forms inside Dialog do NOT use class="form") -->
<Dialog bind:open={bookingDialogOpen} title={bookingEditId ? "Buchung bearbeiten" : "Neue Buchung"}>
  <form onsubmit={saveBooking}>
    {#if bError}<p class="msg error" role="alert">{bError}</p>{/if}
    <div class="inline-fields">
      <div class="field">
        <label for="bk-kind">Art</label>
        <select id="bk-kind" bind:value={bKind}>
          <option value="A">Ausgabe</option>
          <option value="E">Zusatzeinnahme</option>
        </select>
      </div>
      <div class="field">
        <label for="bk-date">Datum</label>
        <input id="bk-date" type="date" bind:value={bDate} required>
      </div>
    </div>
    <div class="inline-fields">
      <div class="field">
        <label for="bk-amount">Betrag (€, brutto)</label>
        <input id="bk-amount" class="num" type="text" inputmode="decimal" bind:value={bAmount} autocomplete="off" required
          onblur={() => { const m = parseMoney(bAmount); if (m) bAmount = formatMoney(m); }}>
      </div>
      <div class="field">
        <label for="bk-vat">USt-Satz (%)</label>
        <input id="bk-vat" class="num" type="text" inputmode="decimal" bind:value={bVat} maxlength="5" autocomplete="off"
          onblur={() => { const v = parseVat(bVat); if (v !== null) bVat = formatTenths(v); }}>
      </div>
    </div>
    {#if bookingVatPreview}
      <p class="muted vat-line">Netto <strong>{euro(bookingVatPreview.net)}</strong> · USt ({formatTenths(bookingVatPreview.rate)} %) <strong>{euro(bookingVatPreview.vat)}</strong> · Brutto <strong>{euro(bookingVatPreview.gross)}</strong></p>
    {/if}
    <div class="field">
      <label for="bk-text">Text</label>
      <input id="bk-text" type="text" bind:value={bText} maxlength="300" autocomplete="off" required>
    </div>
    <div class="inline-fields">
      <div class="field">
        <label for="bk-cat">Kategorie</label>
        <select id="bk-cat" bind:value={bCategoryId}>
          <option value="">– keine –</option>
          {#each categories as c (c.id)}<option value={c.id}>{c.name}</option>{/each}
        </select>
      </div>
      <div class="field">
        <label for="bk-method">Zahlungsart</label>
        <select id="bk-method" bind:value={bMethod}>
          {#each Object.entries(PAYMENT_METHODS) as [k, label] (k)}<option value={k}>{label}</option>{/each}
        </select>
      </div>
    </div>
    {#if bKind === "E"}
      <div class="field">
        <label for="bk-num">Rechnungsnummer (optional)</label>
        <div class="num-row">
          <input id="bk-num" class="num" type="text" inputmode="numeric" bind:value={bNumber} autocomplete="off" placeholder="z. B. 2026001">
          <button type="button" class="btn small secondary" class:busy={busy === "next-num"} disabled={!!busy} onclick={fillNextIncomeNumber}>Nächste freie Nr.</button>
        </div>
      </div>
    {/if}
    <div class="field">
      <label for="bk-receipt">Beleg (optional, max. 20 MB)</label>
      {#if bReceipt}
        <div class="receipt-bar">
          <button type="button" class="link" disabled={!!busy} onclick={() => downloadReceipt(bReceipt!)}>{bReceipt.name} ({fileSize(bReceipt.size)})</button>
          <button type="button" class="link quiet" disabled={!!busy} onclick={() => (bReceipt = null)}>entfernen</button>
        </div>
      {/if}
      <input id="bk-receipt" type="file" disabled={!!busy} onchange={(e) => uploadReceipt(e.currentTarget)}>
    </div>
    <div class="actions">
      <button class="btn" class:busy={busy === "save-booking"} disabled={!!busy}>Speichern</button>
      <button type="button" class="btn secondary" onclick={() => (bookingDialogOpen = false)}>Abbrechen</button>
    </div>
  </form>
</Dialog>

<!-- Recurring booking create / edit dialog -->
<Dialog bind:open={recDialogOpen} title={recEditId ? "Dauerauftrag bearbeiten" : "Neuer Dauerauftrag"}>
  <form onsubmit={saveRecurring}>
    {#if rError}<p class="msg error" role="alert">{rError}</p>{/if}
    <div class="inline-fields">
      <div class="field">
        <label for="rc-kind">Art</label>
        <select id="rc-kind" bind:value={rKind}>
          <option value="A">Ausgabe</option>
          <option value="E">Zusatzeinnahme</option>
        </select>
      </div>
      <div class="field">
        <label for="rc-interval">Rhythmus</label>
        <select id="rc-interval" bind:value={rInterval}>
          <option value="M">monatlich</option>
          <option value="Q">vierteljährlich</option>
          <option value="J">jährlich</option>
        </select>
      </div>
    </div>
    <div class="field">
      <label for="rc-text">Text</label>
      <input id="rc-text" type="text" bind:value={rText} maxlength="300" autocomplete="off" required>
    </div>
    <div class="inline-fields">
      <div class="field">
        <label for="rc-amount">Betrag (€, brutto)</label>
        <input id="rc-amount" class="num" type="text" inputmode="decimal" bind:value={rAmount} autocomplete="off" required
          onblur={() => { const m = parseMoney(rAmount); if (m) rAmount = formatMoney(m); }}>
      </div>
      <div class="field">
        <label for="rc-vat">USt-Satz (%)</label>
        <input id="rc-vat" class="num" type="text" inputmode="decimal" bind:value={rVat} maxlength="5" autocomplete="off"
          onblur={() => { const v = parseVat(rVat); if (v !== null) rVat = formatTenths(v); }}>
      </div>
    </div>
    <div class="inline-fields">
      <div class="field">
        <label for="rc-cat">Kategorie</label>
        <select id="rc-cat" bind:value={rCategoryId}>
          <option value="">– keine –</option>
          {#each categories as c (c.id)}<option value={c.id}>{c.name}</option>{/each}
        </select>
      </div>
      <div class="field">
        <label for="rc-method">Zahlungsart</label>
        <select id="rc-method" bind:value={rMethod}>
          {#each Object.entries(PAYMENT_METHODS) as [k, label] (k)}<option value={k}>{label}</option>{/each}
        </select>
      </div>
    </div>
    <div class="inline-fields">
      <div class="field">
        <label for="rc-start">Erste Buchung am</label>
        <input id="rc-start" type="date" bind:value={rStart} required>
      </div>
      <div class="field">
        <label for="rc-end">Letzte Buchung bis (optional)</label>
        <input id="rc-end" type="date" bind:value={rEnd}>
      </div>
    </div>
    <div class="actions">
      <button class="btn" class:busy={busy === "save-rec"} disabled={!!busy}>Speichern</button>
      <button type="button" class="btn secondary" onclick={() => (recDialogOpen = false)}>Abbrechen</button>
    </div>
  </form>
</Dialog>

<!-- Trip create / edit dialog -->
<Dialog bind:open={tripDialogOpen} title={tripEditId ? "Fahrt bearbeiten" : "Neue Fahrt"}>
  <form onsubmit={saveTrip}>
    {#if tError}<p class="msg error" role="alert">{tError}</p>{/if}
    <div class="inline-fields">
      <div class="field">
        <label for="tr-date">Datum</label>
        <input id="tr-date" type="date" bind:value={tDate} required>
      </div>
      <div class="field">
        <label for="tr-start">Abfahrt (optional)</label>
        <input id="tr-start" type="time" bind:value={tStartTime}>
      </div>
    </div>
    <div class="inline-fields">
      <div class="field">
        <label for="tr-end-date">Rückkehr-Datum (falls anderer Tag)</label>
        <input id="tr-end-date" type="date" bind:value={tEndDate}>
      </div>
      <div class="field">
        <label for="tr-end">Rückkehr (optional)</label>
        <input id="tr-end" type="time" bind:value={tEndTime}>
      </div>
    </div>
    <div class="inline-fields">
      <div class="field">
        <label for="tr-origin">Von</label>
        <input id="tr-origin" type="text" bind:value={tOrigin} maxlength="200" autocomplete="off" required>
      </div>
      <div class="field">
        <label for="tr-dest">Nach</label>
        <input id="tr-dest" type="text" bind:value={tDestination} maxlength="200" autocomplete="off" required>
      </div>
    </div>
    <div class="field">
      <label for="tr-purpose">Zweck</label>
      <input id="tr-purpose" type="text" bind:value={tPurpose} maxlength="300" autocomplete="off" required>
      <small class="fhelp">{term("Keine Klient:innennamen — wird exportiert")}</small>
    </div>
    <div class="inline-fields">
      <div class="field">
        <label for="tr-km">Kilometer (z. B. 12,5)</label>
        <input id="tr-km" class="num" type="text" inputmode="decimal" bind:value={tKm} autocomplete="off"
          onblur={() => { const k = parseKmTenths(tKm); if (k !== null) tKm = formatKm(k); }}>
        <small class="fhelp">0 erlaubt (z. B. Dienstreise ohne eigenes Auto für Taggeld).</small>
      </div>
      <div class="field">
        <label for="tr-client">{term("Klient:in")} (optional, nur intern)</label>
        <ClientSelect id="tr-client" bind:value={tClientId} {clients} />
        {#if tClientId}<button type="button" class="link quiet clear-client" onclick={() => (tClientId = "")}>Verknüpfung entfernen</button>{/if}
        <small class="fhelp">{term("Nur intern verknüpft — erscheint nie im Excel- oder PDF-Export.")}</small>
      </div>
    </div>
    <div class="actions">
      <button class="btn" class:busy={busy === "save-trip"} disabled={!!busy}>Speichern</button>
      <button type="button" class="btn secondary" onclick={() => (tripDialogOpen = false)}>Abbrechen</button>
    </div>
  </form>
</Dialog>

<!-- Fahrtenbuch PDF preview dialog -->
<Dialog bind:open={tripsPdfOpen} title="Fahrtenbuch {year}" big>
  <div class="acts pdf-bar">
    <button type="button" class="btn secondary" class:busy={busy === "trips-print"} disabled={!!busy || !tripsPdfData} onclick={printTripsPdf}>Drucken</button>
    <button type="button" class="btn secondary" class:busy={busy === "trips-export"} disabled={!!busy} onclick={exportTripsPdf}>PDF speichern unter …</button>
    <button type="button" class="btn" onclick={() => (tripsPdfOpen = false)}>Schließen</button>
  </div>
  {#if tripsPdfData}<PdfViewer data={tripsPdfData} />{/if}
</Dialog>

<style>
  .fin-head { margin-bottom: 8px; }
  .year-pick select { font: inherit; padding: 6px 10px; border: 2px solid var(--line); border-radius: 8px; background: var(--card); color: var(--text); font-weight: 600; }
  .fin-tabs { margin-bottom: 14px; }
  .tabbtn { padding: 6px 12px; border-radius: 6px; border: 1px solid var(--line); background: var(--card); color: var(--text); cursor: pointer; font: inherit; }
  .tabbtn:hover { border-color: var(--accent); color: var(--accent); }
  .tabbtn.active { background: var(--accent); color: var(--on-accent); border-color: var(--accent); font-weight: 600; }
  .toolbar { margin-bottom: 12px; }
  .num-val { text-align: right; font-variant-numeric: tabular-nums; }
  .vat-line { margin: -4px 0 10px; font-size: .9rem; font-variant-numeric: tabular-nums; }
  .num-row { display: flex; gap: 8px; align-items: center; }
  .num-row input { flex: 1; min-width: 0; }
  .receipt-bar { display: flex; align-items: center; gap: 8px; margin-bottom: 6px; }
  .clear-client { align-self: flex-start; margin: 4px 0 0; }
  .pdf-bar { margin-bottom: 12px; }
  tr.subtotal td { font-weight: 600; border-top: 1px solid var(--line); }
  tr.year-rate td { border-top: 1px solid var(--line); }
  .cell-in, .cell-sel, .cell-vat { font: inherit; padding: 4px 6px; border: 1px solid var(--line); border-radius: 6px; background: var(--card); color: var(--text); }
  .cell-in { min-width: 180px; width: 100%; }
  .cell-sel { min-width: 110px; }
  .cell-vat { width: 4.5em; }
</style>
