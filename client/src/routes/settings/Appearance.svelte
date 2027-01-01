<script lang="ts">
  // Einstellungen → Oberfläche: one base colour, dark mode and help texts, plus the practice-wide rows per page of the lists. Stored per device (lib/theme.ts), applied live.
  import { DEFAULT_COLOR, PRESETS, loadLook, saveLook, type Look } from "../../lib/theme";
  import Hint from "../../lib/components/Hint.svelte";
  import PageSize from "../../lib/components/PageSize.svelte";

  let look = $state<Look>(loadLook());
  function change(patch: Partial<Look>): void {
    look = { ...look, ...patch };
    saveLook(look);
  }
</script>

<Hint><ul>
  <li>Farbe, Darkmode, Hilfetexte, Rechtschreibprüfung und Autokorrektur gelten nur für dieses Gerät und werden nicht synchronisiert.</li>
  <li>Die Zeilen pro Seite gelten für die ganze Praxis und alle Geräte.</li>
</ul></Hint>
<div class="card form">
  <fieldset><legend>Farbe</legend>
    <p class="muted">Aus der gewählten Farbe werden alle anderen Farben der Anwendung abgeleitet.</p>
    <div class="colorrow">
      <input type="color" aria-label="Farbe wählen" value={look.color} oninput={(e) => change({ color: e.currentTarget.value.toLowerCase() })}>
      <span>{look.color}</span>
      <button type="button" class="btn small secondary" disabled={look.color === DEFAULT_COLOR} onclick={() => change({ color: DEFAULT_COLOR })}>Standard</button>
    </div>
    <div class="swatches" role="group" aria-label="Farbvorschläge">
      {#each PRESETS as [name, c] (c)}
        <button type="button" style:background={c} title={name} aria-label={name} aria-pressed={look.color === c} onclick={() => change({ color: c })}></button>
      {/each}
    </div>
  </fieldset>
  <fieldset><legend>Darstellung</legend>
    <div class="field check"><label><input type="checkbox" checked={look.dark} onchange={(e) => change({ dark: e.currentTarget.checked })}> Darkmode</label></div>
    <div class="field check"><label><input type="checkbox" checked={look.help} onchange={(e) => change({ help: e.currentTarget.checked })}> Hilfetexte anzeigen</label>
      <small class="fhelp">Die Kästen mit dem „?“ und die kleinen Hinweise unter den Feldern.</small></div>
    <div class="field check"><label><input type="checkbox" checked={look.spellcheck} onchange={(e) => change({ spellcheck: e.currentTarget.checked })}> Rechtschreibprüfung (Deutsch)</label>
      <small class="fhelp">Markiert Tippfehler in Textfeldern direkt auf diesem Gerät (Standard: ein).</small></div>
    <div class="field check"><label><input type="checkbox" checked={look.autocorrect} onchange={(e) => change({ autocorrect: e.currentTarget.checked })}> Automatische Korrektur (Deutsch)</label>
      <small class="fhelp">Korrigiert eindeutige Tippfehler und doppelte Großbuchstaben beim Tippen (z. B. „udn“ → „und“, „THerapie“ → „Therapie“; Rücktaste macht die Korrektur rückgängig).</small></div>
  </fieldset>
</div>
<PageSize />
