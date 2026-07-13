// Death report: a whole life's structural change, folded into one value.
//
// The MechMirror already records every patch a life produced. Here paperfold
// composePatches folds that list into ONE net patch document — "change as a
// value" — which we summarize into humane lines for the death screen, and
// applyPatch replays step by step for the killcam scrubber.

import type { Body, ContainedElement } from "paperdoll";
import type { PaperfoldDocument, PatchEntry } from "paperfold";
import { PAPERFOLD_PROTOCOL, applyPatch, composePatches } from "paperfold";

/** Everything the death screen needs, captured at the moment of death. */
export type LastLife = {
  initial: Body;
  history: PaperfoldDocument[];
  /** true when the killing blow was >= 80 in one hit: the pilot died too. */
  pilotLost?: boolean;
};

/** Fold a life's patch list into one net patch document. */
export function composeHistory(history: PaperfoldDocument[]): PaperfoldDocument {
  const empty: PaperfoldDocument = { protocol: PAPERFOLD_PROTOCOL, patch: [] };
  return history.reduce((acc, p) => {
    try {
      return composePatches(acc, p);
    } catch {
      // an entry composePatches refuses (malformed/unknown op) still deserves
      // a line in the report — concatenate raw and let the summarizer cope
      return { protocol: PAPERFOLD_PROTOCOL, patch: [...acc.patch, ...(p?.patch ?? [])] };
    }
  }, empty);
}

const weaponIn = (contains: readonly ContainedElement[] | undefined): string | null => {
  const w = (contains ?? []).find((e) => e.kind === "weapon");
  return w ? (w.type ?? "weapon") : null;
};

/**
 * Summarize a life into humane lines by inspecting the composed patch and
 * the initial body. Resilient by design: unknown ops become a generic line,
 * and nothing in here throws over odd input.
 */
export function lifeReport(initialBody: Body, history: PaperfoldDocument[]): string[] {
  const composed = composeHistory(history);
  if (composed.patch.length === 0) return ["unscathed — no structural change"];

  const lost: string[] = [];
  const grafted: string[] = [];
  const armor: Record<string, number> = {};
  const modules: string[] = [];
  const other: string[] = [];
  let destroyed = false;

  for (const entry of composed.patch as PatchEntry[]) {
    try {
      switch (entry.op) {
        case "deleteVessel": {
          const w = weaponIn(entry.vessel?.contains ?? initialBody.vessels[entry.vesselId]?.contains);
          lost.push(w ? `${entry.vesselId} (${w})` : entry.vesselId);
          break;
        }
        case "insertVessel": {
          const w = weaponIn(entry.vessel?.contains);
          grafted.push(w ? `${w} onto ${entry.vesselId} (salvage)` : `${entry.vesselId} (salvage)`);
          break;
        }
        case "insertElement": {
          const e = entry.element;
          if (e?.kind === "status" && e.type === "dead") destroyed = true;
          else if (e?.kind === "armor") armor[entry.vesselId] = (armor[entry.vesselId] ?? 0) + 1;
          else if (e?.kind === "module") modules.push(`${e.type ?? "module"} installed in ${entry.vesselId}`);
          else other.push(`gained ${e?.type ?? e?.kind ?? "element"} in ${entry.vesselId}`);
          break;
        }
        case "removeElement": {
          const e = entry.element;
          other.push(`lost ${e?.type ?? e?.kind ?? "element"} from ${entry.vesselId}`);
          break;
        }
        case "connect":
        case "disconnect":
          // structural rewiring rides along with vessel entries; not newsworthy
          break;
        default:
          other.push(`structural change: ${(entry as { op?: string }).op ?? "unknown op"}`);
      }
    } catch {
      other.push("structural change: unreadable entry");
    }
  }

  const lines: string[] = [];
  if (lost.length) lines.push(`lost: ${lost.join(", ")}`);
  if (grafted.length) lines.push(`grafted: ${grafted.join(", ")}`);
  for (const [vessel, n] of Object.entries(armor))
    lines.push(`armor gained: +${n} plate${n > 1 ? "s" : ""} on ${vessel}`);
  lines.push(...modules, ...other);
  if (destroyed) lines.push("status: DESTROYED");
  if (lines.length === 0) lines.push("structure shuffled — no net loss");
  return lines;
}

/**
 * The array of intermediate bodies [initial, after patch 1, ..., final].
 * Every step must be lawful — applyPatch refusing here is a bug upstream.
 */
export function lifeStates(initialBody: Body, history: PaperfoldDocument[]): Body[] {
  const states: Body[] = [structuredClone(initialBody) as Body];
  let body = states[0];
  for (const patch of history) {
    const r = applyPatch(body, patch);
    if (!r.ok) throw new Error(`killcam replay refused: ${r.errors.map((e) => e.message).join("; ")}`);
    body = r.value;
    states.push(body);
  }
  return states;
}

/** One-line caption for a single step's patch, for the scrubber. */
export function stepCaption(patch: PaperfoldDocument): string {
  const entry = patch.patch.find(
    (e) => e.op === "deleteVessel" || e.op === "insertVessel" || e.op === "insertElement",
  ) as PatchEntry | undefined;
  if (!entry) return "structural change";
  switch (entry.op) {
    case "deleteVessel":
      return `${entry.vesselId} severed`;
    case "insertVessel": {
      const w = weaponIn(entry.vessel?.contains);
      return w ? `${w} grafted onto ${entry.vesselId}` : `${entry.vesselId} grafted`;
    }
    case "insertElement": {
      const e = entry.element;
      if (e?.kind === "status" && e.type === "dead") return "core destroyed";
      if (e?.kind === "armor") return `plate bolted onto ${entry.vesselId}`;
      if (e?.kind === "module") return `${e.type ?? "module"} installed`;
      return `${e?.type ?? e?.kind ?? "element"} added to ${entry.vesselId}`;
    }
    default:
      return "structural change";
  }
}
