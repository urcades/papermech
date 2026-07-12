// Tab equipment overlay. The left panel renders the player's LIVE paperdoll
// document as a 2D diagram using paperdoll's own deriveLayout — vessels at
// their derived figure positions, port connections as lines, per-vessel HP
// and contained elements. The right panel lists salvage in range with legal
// equip targets (computed against the same body).

import type { Body } from "paperdoll";

import { bodyDiagramSvg } from "./diagram";
import type { NearbyPart } from "./salvage";
import { legalTargets } from "./salvage";

export class Inventory {
  private root: HTMLElement;
  visible = false;
  onEquip: (partId: number, target: string) => void = () => {};

  constructor(root: HTMLElement) {
    this.root = root;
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
    this.root.innerHTML = `
      <div class="inv-panel">
        <div class="inv-left">
          <h1>EQUIPMENT</h1>
          <p class="inv-sub">live paperdoll — deriveLayout()</p>
          ${bodyDiagramSvg(body, partsHp)}
        </div>
        <div class="inv-right">
          <h1>SALVAGE IN RANGE</h1>
          ${this.salvageList(body, nearby)}
          <p class="inv-hint">TAB to close</p>
        </div>
      </div>`;
    this.root.querySelectorAll<HTMLButtonElement>("[data-equip]").forEach((b) => {
      b.onclick = () => {
        const [id, target] = b.dataset.equip!.split("@");
        this.onEquip(Number(id), target);
      };
    });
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
