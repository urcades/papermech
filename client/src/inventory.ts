// Tab equipment overlay. The left panel renders the player's LIVE paperdoll
// document as a 2D diagram using paperdoll's own deriveLayout — vessels at
// their derived figure positions, port connections as lines, per-vessel HP
// and contained elements. The right panel lists salvage in range with legal
// equip targets (computed against the same body).

import type { Body } from "paperdoll";
import { deriveLayout } from "paperdoll";

import type { SensorHit } from "./protocol";
import type { NearbyPart } from "./salvage";
import { legalTargets } from "./salvage";

const CELL_W = 108;
const CELL_H = 84;
const PAD = 30;

export class Inventory {
  private root: HTMLElement;
  /** Rebuilt on every refresh (paperdoll + salvage). */
  private grid: HTMLElement;
  /** Persistent, so the sensor input keeps focus/value across refreshes. */
  private sensor: HTMLElement;
  private sensorResults: HTMLElement;
  visible = false;
  onEquip: (partId: number, target: string) => void = () => {};
  onSensor: (query: string) => void = () => {};

  constructor(root: HTMLElement) {
    this.root = root;
    const wrap = document.createElement("div");
    wrap.className = "inv-wrap";
    this.grid = document.createElement("div");
    this.sensor = document.createElement("div");
    this.sensor.className = "inv-sensor";
    this.sensor.innerHTML = `
      <h1>SENSOR</h1>
      <p class="inv-sub">semantic battle log — ese embeddings + anny hnsw</p>
      <form class="inv-sensor-form">
        <input type="text" placeholder="who lost a leg?" maxlength="200" />
        <button type="submit">QUERY</button>
      </form>
      <div class="inv-sensor-results"><p class="inv-empty">ask the battle log anything</p></div>`;
    this.sensorResults = this.sensor.querySelector(".inv-sensor-results")!;
    const form = this.sensor.querySelector<HTMLFormElement>(".inv-sensor-form")!;
    const input = form.querySelector<HTMLInputElement>("input")!;
    // keep WASD/space/tab from leaking into movement while typing
    input.addEventListener("keydown", (e) => e.stopPropagation());
    input.addEventListener("keyup", (e) => e.stopPropagation());
    form.onsubmit = (e) => {
      e.preventDefault();
      const q = input.value.trim();
      if (q) this.onSensor(q);
    };
    wrap.append(this.grid, this.sensor);
    root.appendChild(wrap);
  }

  /** Render results of the last sensor query (server-ranked, best first). */
  setSensorResults(hits: SensorHit[]): void {
    if (hits.length === 0) {
      this.sensorResults.innerHTML = `<p class="inv-empty">no matching battle events</p>`;
      return;
    }
    const mmss = (ms: number) => {
      const s = Math.floor(ms / 1000);
      return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
    };
    this.sensorResults.innerHTML = hits
      .map(
        (h) =>
          `<div class="inv-hit"><span class="inv-hit-t">${mmss(h.at_ms)}</span>` +
          `<span class="inv-hit-line">${escapeHtml(h.line)}</span>` +
          `<span class="inv-hit-score">${h.score.toFixed(2)}</span></div>`,
      )
      .join("");
  }

  toggle(): boolean {
    this.visible = !this.visible;
    this.root.style.display = this.visible ? "flex" : "none";
    return this.visible;
  }

  hide(): void {
    this.visible = false;
    this.root.style.display = "none";
  }

  refresh(body: Body, partsHp: Record<string, number>, nearby: NearbyPart[]): void {
    if (!this.visible) return;
    this.grid.innerHTML = `
      <div class="inv-panel">
        <div class="inv-left">
          <h1>EQUIPMENT</h1>
          <p class="inv-sub">live paperdoll — deriveLayout()</p>
          ${this.diagram(body, partsHp)}
        </div>
        <div class="inv-right">
          <h1>SALVAGE IN RANGE</h1>
          ${this.salvageList(body, nearby)}
          <p class="inv-hint">TAB to close</p>
        </div>
      </div>`;
    this.grid.querySelectorAll<HTMLButtonElement>("[data-equip]").forEach((b) => {
      b.onclick = () => {
        const [id, target] = b.dataset.equip!.split("@");
        this.onEquip(Number(id), target);
      };
    });
  }

  /** SVG of the body: one box per vessel at its deriveLayout position. */
  private diagram(body: Body, partsHp: Record<string, number>): string {
    const layout = deriveLayout(body);
    const cells: Record<string, { x: number; y: number }> = { ...layout.figure };
    for (const name of layout.free) cells[name] = { x: 2, y: -1 };
    const xs = Object.values(cells).map((c) => c.x);
    const ys = Object.values(cells).map((c) => c.y);
    const minX = Math.min(...xs, 0);
    const minY = Math.min(...ys, 0);
    const w = (Math.max(...xs) - minX + 1) * CELL_W + PAD * 2;
    const h = (Math.max(...ys) - minY + 1) * CELL_H + PAD * 2;
    const px = (c: { x: number; y: number }) => ({
      x: (c.x - minX) * CELL_W + PAD,
      y: (c.y - minY) * CELL_H + PAD,
    });

    const lines = layout.connections
      .map((conn) => {
        const a = cells[conn.from.vessel];
        const b = cells[conn.to.vessel];
        if (!a || !b) return "";
        const pa = px(a);
        const pb = px(b);
        return `<line x1="${pa.x + CELL_W / 2 - 10}" y1="${pa.y + CELL_H / 2 - 8}"
                      x2="${pb.x + CELL_W / 2 - 10}" y2="${pb.y + CELL_H / 2 - 8}"
                      stroke="#5a4a6a" stroke-width="2"/>`;
      })
      .join("");

    const boxes = Object.entries(cells)
      .map(([name, cell]) => {
        const p = px(cell);
        const vessel = body.vessels[name];
        const hp = partsHp[name];
        const contents = (vessel?.contains ?? [])
          .map((e) => `<tspan x="${p.x + 6}" dy="11" fill="${e.kind === "status" ? "#ff5544" : "#c8b8dd"}">· ${e.type ?? e.kind}</tspan>`)
          .join("");
        const hub = name === "hips" || name === "rear";
        return `
          <rect x="${p.x}" y="${p.y}" width="${CELL_W - 20}" height="${CELL_H - 16}" rx="3"
                fill="${hub ? "#241d30" : "#2a2236"}" stroke="${hub ? "#3a3142" : "#7a6a8a"}" stroke-width="1.5"/>
          <text x="${p.x + 6}" y="${p.y + 14}" fill="#e8e0f0" font-size="12" font-weight="bold">${name}</text>
          ${hp !== undefined ? `<text x="${p.x + CELL_W - 26}" y="${p.y + 14}" fill="#ffdd66" font-size="11" text-anchor="end">${hp}</text>` : ""}
          <text font-size="10">${contents}</text>`;
      })
      .join("");

    return `<svg class="inv-svg" viewBox="0 0 ${w} ${h}" width="${w}" height="${h}">${lines}${boxes}</svg>`;
  }

  private salvageList(body: Body, nearby: NearbyPart[]): string {
    if (nearby.length === 0) return `<p class="inv-empty">nothing in your 3×3 zone — go blow an arm off something</p>`;
    return nearby
      .map((p) => {
        const targets = legalTargets(p.kind, body);
        const buttons =
          targets.length === 0
            ? `<span class="inv-empty">no legal mount</span>`
            : targets
                .map((t) => `<button data-equip="${p.id}@${t}">→ ${t}</button>`)
                .join("");
        return `<div class="inv-part"><b>${p.kind}</b>${buttons}</div>`;
      })
      .join("");
  }
}

function escapeHtml(s: string): string {
  return s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
}
