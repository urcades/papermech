// Shared paperdoll body diagram: vessels at their deriveLayout figure
// positions, port connections as lines, per-vessel HP and contained
// elements. Used by the Tab equipment overlay AND the match chronicle —
// both render the same structural truth from the same helper.

import type { Body } from "paperdoll";
import { deriveLayout } from "paperdoll";

const CELL_W = 108;
const CELL_H = 84;
const PAD = 30;

/** SVG of the body: one box per vessel at its deriveLayout position. */
export function bodyDiagramSvg(body: Body, partsHp: Record<string, number> = {}, cssClass = "inv-svg"): string {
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

  return `<svg class="${cssClass}" viewBox="0 0 ${w} ${h}" width="${w}" height="${h}">${lines}${boxes}</svg>`;
}
