<script lang="ts">
  // Nutzungsbedingungen before anything else (Stefan 2026-12-20): App.svelte shows this screen until this device has
  // accepted the current version (lib/terms.ts). Declining closes nothing; the app just stays here.
  import logo from "../assets/logo.svg";
  import { accept } from "../lib/terms";
  import Field from "../lib/components/Field.svelte";
  import TermsText from "../lib/components/TermsText.svelte";

  let { onaccept }: { onaccept: () => void } = $props();
  let agreed = $state(false);

  function submit(e: SubmitEvent): void {
    e.preventDefault();
    if (!agreed) return;
    accept();
    onaccept();
  }
</script>

<main>
  <div class="card login wide">
    <p class="brand-login"><img src={logo} alt="" width="56" height="56"><br>easyPrax</p>
    <h1>Nutzungsbedingungen</h1>
    <p>Bitte lesen Sie die Bedingungen. easyPrax lässt sich erst nach Ihrer Zustimmung verwenden.</p>
    <!-- svelte-ignore a11y_no_noninteractive_tabindex (scrollable text must be reachable by keyboard) -->
    <div class="termsbox" tabindex="0" role="region" aria-label="Text der Nutzungsbedingungen"><TermsText /></div>
    <form onsubmit={submit}>
      <Field label="Ich habe die Nutzungsbedingungen gelesen und stimme ihnen zu." check>
        <input type="checkbox" bind:checked={agreed}>
      </Field>
      <div class="actions">
        <button class="btn" disabled={!agreed}>Zustimmen und weiter</button>
      </div>
    </form>
  </div>
</main>
