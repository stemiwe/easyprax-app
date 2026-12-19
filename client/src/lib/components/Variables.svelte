<script lang="ts">
  import { VARIABLES } from "../texts";
  import Hint from "./Hint.svelte";
  let { variables = VARIABLES, intro = "" }: { variables?: [string, string, string][]; intro?: string } = $props();
</script>

<details class="vars">
  <summary>Variablen und Formatierung</summary>
  {#if intro}<Hint>{intro}</Hint>{:else}
    <ul class="explain muted">
      <li>Variablen werden beim Erstellen durch den Wert der Rechnung ersetzt.</li>
      <li>Sie funktionieren in E-Mail-Vorlagen, in den Zahlungstexten, im USt-Hinweis und im Zusatztext der Rechnung.</li>
      <li>In den Texten auf der Rechnung gehen außerdem <code>&lt;b&gt;fett&lt;/b&gt;</code>, <code>&lt;i&gt;kursiv&lt;/i&gt;</code> und <code>&lt;u&gt;unterstrichen&lt;/u&gt;</code>; alles andere wird als Text gedruckt.</li>
    </ul>{/if}
  <div class="scroll">
    <table>
      <thead><tr><th>Variable</th><th>Bedeutung</th><th>Beispiel</th></tr></thead>
      <tbody>
        {#each variables as [name, meaning, example] (name)}
          <tr><td><code>{"${" + name + "}"}</code></td><td class="wrap">{meaning}</td><td>{example}</td></tr>
        {/each}
      </tbody>
    </table>
  </div>
</details>
