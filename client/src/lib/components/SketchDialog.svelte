<script lang="ts">
  // Interactive HTML5 canvas drawing dialog (800×600) with optional neutral front/back body silhouette,
  // pen colors, highlighter, eraser, stroke width, undo, clear, and PNG export to `blob_put`.
  import type { BlobRef } from "../api";
  import { core, errorText, toast } from "../state.svelte";
  import Dialog from "./Dialog.svelte";
  import Field from "./Field.svelte";

  let { open = $bindable(false), onSaved }: { open?: boolean; onSaved: (ref: BlobRef) => void } = $props();

  const W = 800;
  const H = 600;

  type Tool = "pen" | "highlighter" | "eraser";
  interface Stroke {
    tool: Tool;
    color: string;
    width: number;
    points: [number, number][];
  }

  const COLORS: { value: string; label: string }[] = [
    { value: "#1f2315", label: "Schwarz" },
    { value: "#c62828", label: "Rot" },
    { value: "#1565c0", label: "Blau" },
    { value: "#2e7d32", label: "Grün" },
  ];
  const WIDTHS = [2, 4, 8] as const;

  let canvas = $state<HTMLCanvasElement | undefined>();
  let tool = $state<Tool>("pen");
  let color = $state("#1f2315");
  let width = $state<number>(4);
  let showBody = $state(false);
  let filename = $state("Skizze.png");
  let strokes = $state<Stroke[]>([]);
  let activeStroke: Stroke | null = null;
  let drawing = false;
  let busy = $state(false);
  let error = $state("");

  // Reset state whenever the dialog opens fresh
  $effect(() => {
    if (open) {
      strokes = [];
      activeStroke = null;
      drawing = false;
      filename = "Skizze.png";
      error = "";
      queueMicrotask(() => redraw());
    }
  });

  $effect(() => {
    void showBody;
    void strokes;
    if (open && canvas) redraw();
  });

  function drawSilhouetteFigure(ctx: CanvasRenderingContext2D, cx: number, caption: string, isBack: boolean): void {
    ctx.save();
    ctx.strokeStyle = "#8a917a";
    ctx.fillStyle = "#f4f6ee";
    ctx.lineWidth = 2;
    ctx.lineJoin = "round";
    ctx.lineCap = "round";

    // Head
    ctx.beginPath();
    ctx.ellipse(cx, 78, 25, 32, 0, 0, Math.PI * 2);
    ctx.fill();
    ctx.stroke();

    // Body silhouette (neck, shoulders, arms, torso, hips, legs, feet)
    ctx.beginPath();
    // Neck left -> shoulder left -> outer left arm -> left hand -> inner left arm
    ctx.moveTo(cx - 11, 108);
    ctx.lineTo(cx - 13, 124);
    ctx.quadraticCurveTo(cx - 48, 128, cx - 58, 146);
    ctx.lineTo(cx - 76, 232);
    ctx.lineTo(cx - 84, 306);
    ctx.quadraticCurveTo(cx - 85, 324, cx - 72, 324);
    ctx.quadraticCurveTo(cx - 62, 322, cx - 60, 304);
    ctx.lineTo(cx - 48, 234);
    ctx.lineTo(cx - 42, 178);
    // Left torso -> waist -> hip -> outer left leg -> left foot -> inner left leg
    ctx.lineTo(cx - 38, 252);
    ctx.quadraticCurveTo(cx - 46, 286, cx - 44, 316);
    ctx.lineTo(cx - 38, 434);
    ctx.lineTo(cx - 36, 522);
    ctx.quadraticCurveTo(cx - 38, 542, cx - 22, 542);
    ctx.quadraticCurveTo(cx - 10, 542, cx - 12, 520);
    ctx.lineTo(cx - 10, 428);
    ctx.lineTo(cx - 4, 336);
    // Crotch -> inner right leg -> right foot -> outer right leg
    ctx.quadraticCurveTo(cx, 330, cx + 4, 336);
    ctx.lineTo(cx + 10, 428);
    ctx.lineTo(cx + 12, 520);
    ctx.quadraticCurveTo(cx + 10, 542, cx + 22, 542);
    ctx.quadraticCurveTo(cx + 38, 542, cx + 36, 522);
    ctx.lineTo(cx + 38, 434);
    ctx.lineTo(cx + 44, 316);
    ctx.quadraticCurveTo(cx + 46, 286, cx + 38, 252);
    // Right torso -> inner right arm -> right hand -> outer right arm -> shoulder right -> neck right
    ctx.lineTo(cx + 42, 178);
    ctx.lineTo(cx + 48, 234);
    ctx.lineTo(cx + 60, 304);
    ctx.quadraticCurveTo(cx + 62, 322, cx + 72, 324);
    ctx.quadraticCurveTo(cx + 85, 324, cx + 84, 306);
    ctx.lineTo(cx + 76, 232);
    ctx.lineTo(cx + 58, 146);
    ctx.quadraticCurveTo(cx + 48, 128, cx + 13, 124);
    ctx.lineTo(cx + 11, 108);
    ctx.closePath();
    ctx.fill();
    ctx.stroke();

    // Subtle anatomical orientation lines
    ctx.strokeStyle = "#bcc2ad";
    ctx.lineWidth = 1.2;
    if (isBack) {
      // Spine + shoulder blades hint
      ctx.beginPath();
      ctx.moveTo(cx, 124);
      ctx.lineTo(cx, 296);
      ctx.moveTo(cx - 26, 156);
      ctx.quadraticCurveTo(cx - 18, 186, cx - 10, 198);
      ctx.moveTo(cx + 26, 156);
      ctx.quadraticCurveTo(cx + 18, 186, cx + 10, 198);
      ctx.stroke();
    } else {
      // Collarbone + sternum + navel hint
      ctx.beginPath();
      ctx.moveTo(cx - 32, 142);
      ctx.quadraticCurveTo(cx, 150, cx + 32, 142);
      ctx.moveTo(cx, 148);
      ctx.lineTo(cx, 212);
      ctx.stroke();
      ctx.beginPath();
      ctx.arc(cx, 266, 2.2, 0, Math.PI * 2);
      ctx.fillStyle = "#9aa18a";
      ctx.fill();
    }

    // Caption below figure
    ctx.fillStyle = "#5f6650";
    ctx.font = "600 15px system-ui, -apple-system, sans-serif";
    ctx.textAlign = "center";
    ctx.fillText(caption, cx, 574);
    ctx.restore();
  }

  function renderStroke(ctx: CanvasRenderingContext2D, s: Stroke): void {
    if (!s.points.length) return;
    ctx.save();
    ctx.lineCap = "round";
    ctx.lineJoin = "round";
    if (s.tool === "eraser") {
      ctx.globalCompositeOperation = "destination-out";
      ctx.strokeStyle = "#000";
      ctx.lineWidth = s.width * 3;
    } else if (s.tool === "highlighter") {
      ctx.globalAlpha = 0.35;
      ctx.strokeStyle = "#ffd600";
      ctx.lineWidth = s.width * 3.5;
    } else {
      ctx.strokeStyle = s.color;
      ctx.lineWidth = s.width;
    }
    ctx.beginPath();
    const [x0, y0] = s.points[0];
    ctx.moveTo(x0, y0);
    if (s.points.length === 1) {
      ctx.lineTo(x0 + 0.1, y0 + 0.1);
    } else {
      for (let i = 1; i < s.points.length; i++) {
        ctx.lineTo(s.points[i][0], s.points[i][1]);
      }
    }
    ctx.stroke();
    ctx.restore();
  }

  function redraw(): void {
    if (!canvas) return;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;

    // 1. White background + optional silhouette
    ctx.fillStyle = "#ffffff";
    ctx.fillRect(0, 0, W, H);
    if (showBody) {
      drawSilhouetteFigure(ctx, 220, "Vorderseite", false);
      drawSilhouetteFigure(ctx, 580, "Rückseite", true);
    }

    // 2. Render ink strokes on transparent offscreen layer so eraser never erases the silhouette
    const ink = document.createElement("canvas");
    ink.width = W;
    ink.height = H;
    const ictx = ink.getContext("2d");
    if (!ictx) return;
    for (const s of strokes) renderStroke(ictx, s);
    if (activeStroke) renderStroke(ictx, activeStroke);
    ctx.drawImage(ink, 0, 0);
  }

  function pointOf(ev: PointerEvent): [number, number] {
    const rect = canvas!.getBoundingClientRect();
    const x = ((ev.clientX - rect.left) / rect.width) * W;
    const y = ((ev.clientY - rect.top) / rect.height) * H;
    return [x, y];
  }

  function onPointerDown(ev: PointerEvent): void {
    if (!canvas || (ev.button !== 0 && ev.pointerType === "mouse")) return;
    canvas.setPointerCapture(ev.pointerId);
    drawing = true;
    activeStroke = { tool, color, width, points: [pointOf(ev)] };
    redraw();
  }

  function onPointerMove(ev: PointerEvent): void {
    if (!drawing || !activeStroke) return;
    activeStroke.points.push(pointOf(ev));
    redraw();
  }

  function finishStroke(ev: PointerEvent): void {
    if (!drawing || !activeStroke) return;
    drawing = false;
    if (canvas?.hasPointerCapture(ev.pointerId)) {
      canvas.releasePointerCapture(ev.pointerId);
    }
    strokes = [...strokes, activeStroke];
    activeStroke = null;
    redraw();
  }

  function undo(): void {
    if (!strokes.length) return;
    strokes = strokes.slice(0, -1);
  }

  function clearAll(): void {
    strokes = [];
    activeStroke = null;
    redraw();
  }

  async function saveSketch(): Promise<void> {
    if (!canvas || busy) return;
    busy = true;
    error = "";
    try {
      redraw();
      const dataUrl = canvas.toDataURL("image/png");
      const base64 = dataUrl.replace(/^data:image\/png;base64,/, "");
      let name = filename.trim() || "Skizze.png";
      if (!name.toLowerCase().endsWith(".png")) name += ".png";
      const ref = await core("blob_put", { name, mime: "image/png", data: base64, purpose: "file" });
      toast("Skizze als Datei gespeichert.");
      onSaved(ref);
      open = false;
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }
</script>

<Dialog bind:open big title="Skizze erstellen">
  {#if error}<p class="msg error" role="alert">{error}</p>{/if}

  <div class="sketch-bar">
    <div class="sketch-group" role="group" aria-label="Werkzeug">
      <button type="button" class="btn small" class:secondary={tool !== "pen"} onclick={() => (tool = "pen")}>Stift</button>
      <button type="button" class="btn small" class:secondary={tool !== "highlighter"} onclick={() => (tool = "highlighter")}>Textmarker</button>
      <button type="button" class="btn small" class:secondary={tool !== "eraser"} onclick={() => (tool = "eraser")}>Radierer</button>
    </div>

    {#if tool === "pen"}
      <div class="sketch-group" role="group" aria-label="Farbe">
        {#each COLORS as c (c.value)}
          <button
            type="button"
            class="swatch"
            style:background={c.value}
            aria-label={c.label}
            title={c.label}
            aria-pressed={color === c.value}
            onclick={() => (color = c.value)}
          ></button>
        {/each}
      </div>
    {/if}

    <div class="sketch-group" role="group" aria-label="Strichstärke">
      {#each WIDTHS as w (w)}
        <button type="button" class="btn small" class:secondary={width !== w} onclick={() => (width = w)}>{w} px</button>
      {/each}
    </div>

    <label class="body-toggle">
      <input type="checkbox" bind:checked={showBody}>
      <span>Körperumriss einblenden</span>
    </label>

    <div class="sketch-group sketch-right">
      <button type="button" class="btn small secondary" disabled={!strokes.length || busy} onclick={undo}>Rückgängig</button>
      <button type="button" class="btn small secondary" disabled={!strokes.length || busy} onclick={clearAll}>Leeren</button>
    </div>
  </div>

  <div class="sketch-stage">
    <canvas
      bind:this={canvas}
      width={W}
      height={H}
      aria-label="Zeichenfläche"
      onpointerdown={onPointerDown}
      onpointermove={onPointerMove}
      onpointerup={finishStroke}
      onpointercancel={finishStroke}
    ></canvas>
  </div>

  <div class="sketch-footer">
    <Field label="Dateiname" id="sk-name">
      <input id="sk-name" type="text" bind:value={filename} maxlength="120" autocomplete="off">
    </Field>
    <div class="actions">
      <button type="button" class="btn" class:busy disabled={busy} onclick={saveSketch}>Als Datei speichern</button>
      <button type="button" class="btn secondary" disabled={busy} onclick={() => (open = false)}>Abbrechen</button>
    </div>
  </div>
</Dialog>

<style>
  .sketch-bar { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px; margin-bottom: 10px; padding: 8px 10px; background: var(--soft); border: 1px solid var(--line); border-radius: 8px; }
  .sketch-group { display: inline-flex; align-items: center; gap: 4px; }
  .sketch-right { margin-left: auto; }
  .swatch { width: 26px; height: 26px; border-radius: 50%; border: 2px solid var(--line); cursor: pointer; padding: 0; }
  .swatch[aria-pressed="true"] { outline: 3px solid var(--accent); outline-offset: 2px; }
  .body-toggle { display: inline-flex; align-items: center; gap: 6px; font-weight: 600; font-size: .9rem; cursor: pointer; }
  .sketch-stage { border: 2px solid var(--line); border-radius: 8px; overflow: hidden; background: #fff; margin-bottom: 12px; }
  .sketch-stage canvas { display: block; width: 100%; height: auto; aspect-ratio: 4 / 3; touch-action: none; cursor: crosshair; }
  .sketch-footer { display: flex; flex-wrap: wrap; align-items: flex-end; justify-content: space-between; gap: 12px; }
  .sketch-footer :global(.field) { flex: 1 1 220px; margin-bottom: 0; }
</style>
