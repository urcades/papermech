// Garage overlay: pick chassis, weapons, armor within budget. Deploy is
// gated on papermold `deployable` + the numeric budget check.

import type { Body } from "paperdoll";

import {
  ARMOR_MAX_PER_VESSEL,
  CHASSIS_COST,
  WEAPON_COST,
  armorableVessels,
  buildCost,
  buildMech,
  type ChassisKind,
  type GarageConfig,
  type WeaponKind,
} from "./mech";
import { MechPreview } from "./preview";
import { isDeployable } from "./profiles";
import { BUDGET } from "./protocol";

const CHASSIS_BLURB: Record<ChassisKind, string> = {
  biped: "fast · strafe · boost-dash · 2 legs",
  quad: "stable · degrades gracefully · 4 legs",
  tracked: "slow · heavy · binary treads",
};

export class Garage {
  private root: HTMLElement;
  private cfg: GarageConfig = { chassis: "biped", weapons: ["cannon", null], armor: {} };
  private preview = new MechPreview();
  onDeploy: (body: Body, cfg: GarageConfig) => void = () => {};

  constructor(root: HTMLElement) {
    this.root = root;
    this.render();
  }

  show(note = ""): void {
    this.root.style.display = "flex";
    this.render(note);
  }

  hide(): void {
    this.root.style.display = "none";
  }

  get config(): GarageConfig {
    return this.cfg;
  }

  private render(note = ""): void {
    const cost = buildCost(this.cfg);
    const body = buildMech(this.cfg);
    const okBudget = cost <= BUDGET;
    const okProfile = isDeployable(body);
    const chassisButtons = (Object.keys(CHASSIS_COST) as ChassisKind[])
      .map(
        (c) =>
          `<button data-chassis="${c}" class="${this.cfg.chassis === c ? "sel" : ""}">
            ${c} <small>${CHASSIS_COST[c]}pt — ${CHASSIS_BLURB[c]}</small></button>`,
      )
      .join("");
    const weaponRow = (slot: 0 | 1) =>
      ["none", ...Object.keys(WEAPON_COST)]
        .map((w) => {
          const sel = (this.cfg.weapons[slot] ?? "none") === w;
          const label = w === "none" ? "none" : `${w} ${WEAPON_COST[w as WeaponKind]}pt`;
          return `<button data-weapon="${slot}:${w}" class="${sel ? "sel" : ""}">${label}</button>`;
        })
        .join("");
    const armorRows = armorableVessels(this.cfg.chassis)
      .map((v) => {
        const n = this.cfg.armor[v] ?? 0;
        return `<div class="armor-row"><span>${v}</span>
          <button data-armor="${v}:-1">−</button><b>${n}</b><button data-armor="${v}:+1">+</button></div>`;
      })
      .join("");

    this.root.innerHTML = `
      <div class="garage-panel">
        <h1>GARAGE</h1>
        ${note ? `<p class="note">${note}</p>` : ""}
        <div id="preview"></div>
        <h2>chassis</h2><div class="row">${chassisButtons}</div>
        <h2>weapon · left arm</h2><div class="row">${weaponRow(0)}</div>
        <h2>weapon · right arm</h2><div class="row">${weaponRow(1)}</div>
        <h2>armor plates (+50 HP, 50pt, max ${ARMOR_MAX_PER_VESSEL})</h2>${armorRows}
        <p class="budget ${okBudget ? "" : "over"}">${cost} / ${BUDGET} pts</p>
        <button id="deploy" ${okBudget && okProfile ? "" : "disabled"}>DEPLOY</button>
        <p class="hint">WASD move · mouse aim · L/R click fire · shift dash · click to lock pointer</p>
      </div>`;

    this.root.querySelectorAll<HTMLButtonElement>("[data-chassis]").forEach((b) => {
      b.onclick = () => {
        this.cfg.chassis = b.dataset.chassis as ChassisKind;
        this.cfg.armor = {}; // armorable vessels changed
        this.render();
      };
    });
    this.root.querySelectorAll<HTMLButtonElement>("[data-weapon]").forEach((b) => {
      b.onclick = () => {
        const [slot, w] = b.dataset.weapon!.split(":");
        this.cfg.weapons[Number(slot) as 0 | 1] = w === "none" ? null : (w as WeaponKind);
        this.render();
      };
    });
    this.root.querySelectorAll<HTMLButtonElement>("[data-armor]").forEach((b) => {
      b.onclick = () => {
        const [v, d] = b.dataset.armor!.split(":");
        const next = (this.cfg.armor[v] ?? 0) + Number(d);
        this.cfg.armor[v] = Math.max(0, Math.min(ARMOR_MAX_PER_VESSEL, next));
        this.render();
      };
    });
    const deploy = this.root.querySelector<HTMLButtonElement>("#deploy")!;
    deploy.onclick = () => this.onDeploy(buildMech(this.cfg), this.cfg);
    // the preview canvas survives re-renders; re-attach and show this build
    this.root.querySelector("#preview")!.appendChild(this.preview.canvas);
    this.preview.setBody(body, this.cfg.chassis);
  }
}
