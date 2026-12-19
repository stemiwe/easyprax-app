<script lang="ts">
  // Shows a PDF (base64) from memory, one canvas per page.
  import { onDestroy } from "svelte";
  import { openPdf, renderPage, type PdfDocument } from "../pdf";

  let { data }: { data: string } = $props();
  let box: HTMLDivElement | undefined = $state();
  let pages = $state(0);
  let error = $state("");
  let doc: PdfDocument | null = null;
  let run = 0;

  $effect(() => {
    const pdf = data;
    const target = box;
    if (!pdf || !target) return;
    const mine = ++run;
    error = "";
    (async () => {
      try {
        const next = await openPdf(pdf);
        if (mine !== run) { void next.destroy(); return; }
        void doc?.destroy();
        doc = next;
        pages = next.numPages;
        target.replaceChildren();
        const width = Math.min(794, Math.max(280, target.clientWidth - 20));
        for (let n = 1; n <= next.numPages; n++) {
          const canvas = document.createElement("canvas");
          canvas.setAttribute("role", "img");
          canvas.setAttribute("aria-label", `Seite ${n} von ${next.numPages}`);
          target.append(canvas);
          await renderPage(next, n, canvas, width);
          if (mine !== run) return;
        }
      } catch {
        if (mine === run) error = "Das PDF lässt sich nicht anzeigen.";
      }
    })();
  });

  onDestroy(() => { run++; void doc?.destroy(); doc = null; });
</script>

{#if error}<p class="msg error" role="alert">{error}</p>{/if}
<div class="pdf" bind:this={box} data-pages={pages}></div>
