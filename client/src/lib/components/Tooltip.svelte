<script lang="ts">
  // Hover texts that show at once (Stefan 2026-12-08: no delay on icons). Any element with a `title` or a
  // `data-tip` gets this box instead of the browser's slow tooltip: on first hover its title moves to data-tip
  // (and to aria-label when the element has no text of its own, so screen readers still hear it).
  import { onMount } from "svelte";

  let text = $state("");
  let x = $state(0);
  let y = $state(0);
  let box = $state<HTMLDivElement | null>(null);
  let current: HTMLElement | null = null;

  function place(el: HTMLElement): void {
    const r = el.getBoundingClientRect();
    x = r.left + r.width / 2;
    y = -9999; // measured first, then put above the element (Stefan 2026-12-08: the pointer must not cover it)
    queueMicrotask(() => {
      if (!box) return;
      const b = box.getBoundingClientRect();
      x = Math.min(Math.max(8, r.left + r.width / 2 - b.width / 2), window.innerWidth - b.width - 8);
      // below only when there is no room above (and not outside the window either way)
      y = r.top - b.height - 6 >= 4 ? r.top - b.height - 6 : Math.min(r.bottom + 6, Math.max(4, window.innerHeight - b.height - 4));
    });
  }

  onMount(() => {
    const over = (ev: Event) => {
      const t = ev.target as Element | null;
      const el = t?.closest?.("[title], [data-tip]") as HTMLElement | null;
      if (!el) return hide();
      const title = el.getAttribute("title");
      if (title) {
        el.setAttribute("data-tip", title);
        el.removeAttribute("title");
        if (!el.getAttribute("aria-label") && !el.textContent?.trim()) el.setAttribute("aria-label", title);
      }
      const tip = el.getAttribute("data-tip") ?? "";
      if (!tip) return hide();
      if (el === current) return;
      current = el;
      text = tip;
      place(el);
    };
    const out = (ev: Event) => {
      if (!current) return;
      const to = (ev as MouseEvent).relatedTarget as Node | null;
      if (to && current.contains(to)) return;
      hide();
    };
    const hide = () => { current = null; text = ""; };
    // Focus events can fire in the middle of a render (an element focused or removed while Svelte updates the page);
    // state may not change then, so every handler runs a moment later.
    const later = (fn: (ev: Event) => void) => (ev: Event) => queueMicrotask(() => fn(ev));
    const handlers: [EventTarget, string, (ev: Event) => void, boolean][] = [
      [document, "mouseover", later(over), false], [document, "mouseout", later(out), false],
      [document, "focusin", later(over), false], [document, "focusout", later(hide), false],
      [window, "scroll", later(hide), true], [document, "pointerdown", later(hide), false],
    ];
    for (const [t, name, fn, capture] of handlers) t.addEventListener(name, fn, capture);
    return () => { for (const [t, name, fn, capture] of handlers) t.removeEventListener(name, fn, capture); };
  });
</script>

{#if text}<div class="tip" bind:this={box} style:left="{x}px" style:top="{y}px" role="tooltip">{text}</div>{/if}
