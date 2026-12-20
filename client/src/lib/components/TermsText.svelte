<script lang="ts">
  // The Nutzungsbedingungen as text (lib/terms.ts): on the acceptance screen and in Hilfe.
  import { TERMS, TERMS_VERSION } from "../terms";
  import { formatDate } from "../format";
</script>

<div class="terms">
  <p class="muted">Fassung vom {formatDate(TERMS_VERSION)}</p>
  {#each TERMS as s (s.title)}
    <h3>{s.title}</h3>
    <ul>{#each s.points as p (p)}<li>{p}</li>{/each}</ul>
  {/each}
</div>
