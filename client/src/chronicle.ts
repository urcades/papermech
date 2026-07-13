// Match chronicle: the durable fact log rendered as scrubbable structural
// history. This is NOT a 3D replay — facts alone don't carry original
// garage builds, so each spawn starts a fresh default biped body and the
// same MechMirror/factToPatch relay the live game uses replays every
// structural consequence (severed arms, salvage regrowth, death) on top.

import type { Body } from "paperdoll";

import { MechMirror } from "./damage";
import { bodyDiagramSvg } from "./diagram";
import { buildMech } from "./mech";
import { isCrewed } from "./profiles";
import type { Fact } from "./protocol";

/** The stand-in body for chronicle reconstruction: a default armed biped. */
export function defaultChronicleBody(): Body {
  return buildMech({ chassis: "biped", weapons: ["mg", "mg"], armor: {}, modules: 0 });
}

export type PilotState = {
  slot: string;
  name: string; // last NameBound for the slot, or the slot id itself
  alive: boolean;
  present: boolean; // false after despawn
  mirror: MechMirror | null; // null until first spawn
};

/** Human line for the kill-feed style event list. */
export function describeFact(f: Fact, nameOf: (slot: string) => string = (s) => s): string {
  if ("name_bound" in f) return `${f.name_bound.player} is now piloted by ${f.name_bound.name}`;
  if ("spawn" in f) return `${nameOf(f.spawn.player)} deployed`;
  if ("despawn" in f) return `${nameOf(f.despawn.player)} left the arena`;
  if ("kill" in f) return `${nameOf(f.kill.killer)} destroyed ${nameOf(f.kill.victim)}`;
  if ("part_destroyed" in f)
    return `${nameOf(f.part_destroyed.by)} blew ${nameOf(f.part_destroyed.victim)}'s ${f.part_destroyed.vessel} off`;
  if ("terrain_destroyed" in f)
    return `${nameOf(f.terrain_destroyed.by)} blasted a hole in ${f.terrain_destroyed.structure}`;
  if ("salvaged" in f) return `${nameOf(f.salvaged.player)} salvaged a ${f.salvaged.kind}`;
  if ("ejected" in f) return `${nameOf(f.ejected.player)} punched out — pilot on foot`;
  if ("damage" in f)
    return `${nameOf(f.damage.shooter)} hit ${nameOf(f.damage.victim)}'s ${f.damage.vessel} for ${f.damage.amount}`;
  return JSON.stringify(f);
}

/**
 * Replay the first `cursor` facts into per-slot structural state.
 * Pure: same facts + cursor always yield the same map.
 */
export function chronicleState(facts: Fact[], cursor: number): Map<string, PilotState> {
  const pilots = new Map<string, PilotState>();
  const at = (slot: string): PilotState => {
    let p = pilots.get(slot);
    if (!p) {
      p = { slot, name: slot, alive: false, present: false, mirror: null };
      pilots.set(slot, p);
    }
    return p;
  };
  const applySafe = (p: PilotState, f: Fact) => {
    // facts may not be lawful against the approximate default body
    // (e.g. quad legs on a biped stand-in) — structural best effort only
    try {
      p.mirror?.applyFact(f);
    } catch {
      /* unlawful against the stand-in body: skip */
    }
  };
  for (const f of facts.slice(0, Math.max(0, Math.min(cursor, facts.length)))) {
    if ("name_bound" in f) {
      at(f.name_bound.player).name = f.name_bound.name;
    } else if ("spawn" in f) {
      const p = at(f.spawn.player);
      p.mirror = new MechMirror(defaultChronicleBody());
      p.alive = true;
      p.present = true;
    } else if ("despawn" in f) {
      // leaving is not dying: keep alive as-is so DESTROYED only means killed
      at(f.despawn.player).present = false;
    } else if ("kill" in f) {
      const p = at(f.kill.victim);
      applySafe(p, f);
      p.alive = false;
    } else if ("part_destroyed" in f) {
      applySafe(at(f.part_destroyed.victim), f);
    } else if ("salvaged" in f) {
      applySafe(at(f.salvaged.player), f);
    } else if ("ejected" in f) {
      // the crew element leaves the core: the mech reads UNCREWED, but the
      // PLAYER is alive on foot — departed-mech, not a death
      applySafe(at(f.ejected.player), f);
    }
  }
  return pilots;
}

const FEED_WINDOW = 9;

/** Scrubbable chronicle UI over a fetched fact log. */
export class Chronicle {
  private facts: Fact[] = [];
  private cursor = 0;

  constructor(private root: HTMLElement) {
    this.root.innerHTML = `<div class="chron-panel"><h1>MATCH CHRONICLE</h1><p class="chron-sub">loading the fact log…</p></div>`;
    void this.load();
  }

  private async load(): Promise<void> {
    const params = new URLSearchParams(location.search);
    const server = params.get("server");
    const base = server
      ? `http://${location.hostname}:${server}`
      : location.port === "5173"
        ? `http://${location.hostname}:3000`
        : "";
    try {
      const res = await fetch(`${base}/replay`);
      if (!res.ok) throw new Error(`${res.status}`);
      this.facts = (await res.json()) as Fact[];
      this.cursor = this.facts.length;
      this.render();
    } catch {
      this.root.innerHTML = `<div class="chron-panel"><h1>MATCH CHRONICLE</h1>
        <p class="chron-sub">could not fetch /replay from the server — is it running?</p></div>`;
    }
  }

  private render(): void {
    this.root.innerHTML = `
      <div class="chron-panel">
        <h1>MATCH CHRONICLE</h1>
        <p class="chron-sub">structural history replayed from the durable fact log — not a 3D replay.
          Bodies are reconstructed on a default biped stand-in per spawn.</p>
        <div class="chron-scrub">
          <input id="chron-slider" type="range" min="0" max="${this.facts.length}" value="${this.cursor}" />
          <span id="chron-count"></span>
        </div>
        <div id="chron-feed" class="chron-feed"></div>
        <div id="chron-mechs" class="chron-mechs"></div>
      </div>`;
    const slider = this.root.querySelector<HTMLInputElement>("#chron-slider")!;
    slider.oninput = () => {
      this.cursor = Number(slider.value);
      this.update();
    };
    this.update();
  }

  /** Refresh feed + mech diagrams without rebuilding the slider mid-drag. */
  private update(): void {
    const pilots = chronicleState(this.facts, this.cursor);
    const nameOf = (slot: string) => pilots.get(slot)?.name ?? slot;
    const lo = Math.max(0, this.cursor - FEED_WINDOW);
    const feed = this.facts
      .slice(lo, this.cursor)
      .map((f, i) => {
        const last = lo + i === this.cursor - 1;
        return `<div class="chron-line ${last ? "now" : ""}">#${lo + i + 1} · ${describeFact(f, nameOf)}</div>`;
      })
      .join("");
    const mechs = [...pilots.values()]
      .filter((p) => p.mirror)
      .map(
        (p) => `<div class="chron-mech ${p.present ? "" : "gone"}">
          <h2>${p.name} <small>${p.slot}${p.alive ? "" : " · DESTROYED"}${p.alive && !isCrewed(p.mirror!.body) ? " · UNCREWED" : ""}${p.present ? "" : " · departed"}</small></h2>
          ${bodyDiagramSvg(p.mirror!.body, {}, "inv-svg chron-svg")}
        </div>`,
      )
      .join("");
    this.root.querySelector("#chron-count")!.textContent = `${this.cursor} / ${this.facts.length} facts`;
    this.root.querySelector("#chron-feed")!.innerHTML =
      feed || `<div class="chron-line">— scrub right to begin —</div>`;
    this.root.querySelector("#chron-mechs")!.innerHTML = mechs;
  }
}
