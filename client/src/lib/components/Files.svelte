<script lang="ts">
  // Attached files of a client or a session (Stefan 2026-12-07): add (several at once, up to 20 MB each), save
  // a copy where the user chooses, remove. Stored encrypted like every record; the list saves right away.
  import type { BlobRef } from "../api";
  import { ask } from "../confirm.svelte";
  import { demo } from "../env";
  import { base64ToBytes } from "../format";
  import { core, errorCode, errorText, save, toast } from "../state.svelte";
  import { prepareUpload } from "../upload";
  import Icon from "./Icon.svelte";

  // field: which list of the record ("medical_files" = legacy).
  // Without an id (a new/edited form) nothing is saved immediately: the list is edited in place and goes with "Speichern".
  let {
    type, id, files = $bindable([]), field = "files", addLabel = "Dateien hinzufügen",
    labeled = false, suggestions = [], onchanged,
  }: {
    type: "client" | "session" | "training"; id: string; files: BlobRef[]; field?: "files" | "medical_files";
    addLabel?: string; labeled?: boolean; suggestions?: string[]; onchanged?: () => unknown;
  } = $props();

  const MAX = 20 * 1024 * 1024;
  const listId = `file-labels-${Math.random().toString(36).slice(2, 9)}`;
  let busy = $state("");
  let error = $state("");
  let input: HTMLInputElement | undefined = $state();

  function size(n: number): string {
    if (n < 1024) return `${n} B`;
    if (n < 1024 * 1024) return `${Math.round(n / 1024)} KB`;
    return `${(n / 1024 / 1024).toFixed(1).replace(".", ",")} MB`;
  }

  async function store(next: BlobRef[]): Promise<void> {
    if (!id) { files = next; return; }
    const saved = (await save(type, { [field]: next }, id)) as unknown as Record<string, BlobRef[]>;
    files = saved[field];
    await onchanged?.();
  }

  async function setLabel(f: BlobRef, raw: string): Promise<void> {
    const label = raw.trim().slice(0, 120);
    if (label === (f.label ?? "").trim()) return;
    const next = files.map((x) => {
      if (x.id !== f.id) return x;
      const base: BlobRef = { id: x.id, size: x.size, mime: x.mime, name: x.name };
      return label ? { ...base, label } : base;
    });
    if (!id) { files = next; return; }
    if (busy) return;
    busy = f.id; error = "";
    try {
      await store(next);
      toast("Label gespeichert.");
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function add(list: FileList | null | undefined): Promise<void> {
    if (!list?.length || busy) return;
    busy = "add"; error = "";
    try {
      const added: BlobRef[] = [];
      for (const file of Array.from(list)) {
        // Photos above 500 KB are shrunk first; the 20 MB limit applies to what is uploaded.
        const up = await prepareUpload(file);
        if (up.size > MAX) throw { code: "invalid", message: `„${file.name}“ ist größer als 20 MB.` };
        added.push(await core("blob_put", { name: up.name, mime: up.mime, data: up.data, purpose: "file" }));
      }
      await store([...files, ...added]);
      toast(added.length === 1 ? "Datei hinzugefügt." : `${added.length} Dateien hinzugefügt.`);
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
      if (input) input.value = "";
    }
  }

  async function saveAs(f: BlobRef): Promise<void> {
    if (busy) return;
    busy = f.id; error = "";
    try {
      if (demo) {
        const b = await core("blob_get", { id: f.id });
        const url = URL.createObjectURL(new Blob([base64ToBytes(b.data) as BlobPart], { type: b.mime || "application/octet-stream" }));
        const a = document.createElement("a");
        a.href = url; a.download = f.name || "Datei";
        document.body.append(a); a.click(); a.remove();
        setTimeout(() => URL.revokeObjectURL(url), 10000);
      } else {
        // In the app the shell asks where to save; the page never names a path.
        const args: { id: string; filename: string; path?: string } = { id: f.id, filename: f.name || "Datei" };
        if (import.meta.env.VITE_CORE_BRIDGE) args.path = `${import.meta.env.VITE_CORE_BRIDGE_EXPORT_DIR ?? "."}/${f.name || "Datei"}`;
        await core("file_export", args);
        toast("Datei gespeichert (unverschlüsselt).");
      }
    } catch (e) {
      if (errorCode(e) !== "cancelled") error = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function drop(f: BlobRef): Promise<void> {
    if (busy || !(await ask(`Datei „${f.name}“ entfernen?`, "Entfernen", true))) return;
    busy = f.id; error = "";
    try {
      await store(files.filter((x) => x.id !== f.id));
      toast("Datei entfernt.");
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }
</script>

<div class="card files">
  {#if error}<p class="msg error" role="alert">{error}</p>{/if}
  {#if labeled && suggestions.length}
    <datalist id={listId}>{#each suggestions as s (s)}<option value={s}></option>{/each}</datalist>
  {/if}
  {#if files.length}
    <ul class="filelist">
      {#each files as f (f.id)}
        <li>
          <Icon name="file" size={16} />
          <span class="fname">{f.name || "Datei"}</span>
          {#if labeled}
            <input class="flabel" type="text" maxlength="120" list={suggestions.length ? listId : undefined}
              placeholder="Label (z. B. Ärztliche Bestätigung)" aria-label="Label für {f.name || 'Datei'}"
              value={f.label ?? ""} disabled={!!busy} onchange={(e) => setLabel(f, e.currentTarget.value)}
              onkeydown={(e) => { if (e.key === "Enter") { e.preventDefault(); e.currentTarget.blur(); } }}>
          {/if}
          <span class="fsize">{size(f.size)}</span>
          <span class="rowacts">
            <button type="button" class="act" class:busy={busy === f.id} disabled={!!busy} title="Speichern unter …" aria-label="{f.name} speichern unter" onclick={() => saveAs(f)}><Icon name="download" /></button>
            <button type="button" class="act" disabled={!!busy} title="Entfernen" aria-label="{f.name} entfernen" onclick={() => drop(f)}><Icon name="trash" /></button>
          </span></li>
      {/each}
    </ul>
  {:else}<p class="muted">Noch keine Dateien.</p>{/if}
  <label class="btn small secondary" class:busy={busy === "add"}><Icon name="plus" size={15} /> {addLabel.replace(/^\+\s*/, "")}
    <input bind:this={input} type="file" multiple class="sr-only" disabled={!!busy} onchange={(e) => add(e.currentTarget.files)}></label>
  <small class="muted fhelp"><ul>
    {#if labeled}<li>Mit dem Label „Ärztliche Bestätigung“ wird diese automatisch als hochgeladen erkannt.</li>{/if}
    <li>Höchstens 20 MB pro Datei; verschlüsselt gespeichert und mit den anderen Geräten abgeglichen.</li>
    <li>Fotos (JPEG, PNG, WebP) über 500 KB werden verkleinert: höchstens 2400 Pixel, als JPEG. PDF und andere Dateien bleiben unverändert.</li>
  </ul></small>
</div>

<style>
  .files small { display: block; margin-top: 6px; }
  .files small ul { margin: 0; padding-left: 1.2em; }
</style>
