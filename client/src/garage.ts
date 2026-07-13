// Garage overlay: pick chassis, weapons, armor within budget. Deploy is
// gated on papermold `deployable` + the numeric budget check.

import type { Body } from "paperdoll";

import {
  ARMOR_MAX_PER_VESSEL,
  CHASSIS_COST,
  FUEL_TANK_COST,
  POWER_MODULE_COST,
  SHIELD_GEN_COST,
  POWER_MODULE_MAX,
  WEAPON_BLURB,
  WEAPON_COST,
  armorableVessels,
  buildCost,
  buildMech,
  type ChassisKind,
  type GarageConfig,
  type WeaponKind,
} from "./mech";
import { MechPreview } from "./preview";
import { bodyDiagramSvg } from "./diagram";
import { isDeployable } from "./profiles";
import { BUDGET } from "./protocol";
import { lifeReport, lifeStates, stepCaption, type LastLife } from "./report";

type CareerRow = { name: string; kills: number; deaths: number; damage_dealt: number; parts_lost: number; nemesis: string | null };

const CHASSIS_BLURB: Record<ChassisKind, string> = {
  biped: "fast · strafe · boost-dash · 2 legs",
  quad: "stable · degrades gracefully · 4 legs",
  tracked: "slow · heavy · binary treads",
};

export class Garage {
  private root: HTMLElement;
  private cfg: GarageConfig = { chassis: "biped", weapons: ["cannon", null], armor: {}, modules: 0 };
  private preview = new MechPreview();
  private career: CareerRow[] | null = null;
  private lastLife: LastLife | null = null;
  onDeploy: (body: Body, cfg: GarageConfig) => void = () => {};

  constructor(root: HTMLElement) {
    this.root = root;
    this.render();
  }

  show(note = ""): void {
    this.root.style.display = "flex";
    this.render(note);
    void this.loadCareer();
  }

  /** Top-5 all-time pilots from the server's durable /career view. */
  private async loadCareer(): Promise<void> {
    if (this.career === null) {
      try {
        const server = new URLSearchParams(location.search).get("server");
        const base = server
          ? `http://${location.hostname}:${server}`
          : location.port === "5173"
            ? `http://${location.hostname}:3000`
            : "";
        const res = await fetch(`${base}/career`);
        if (!res.ok) return; // fail silently — career is garnish
        this.career = (await res.json()) as CareerRow[];
      } catch {
        return;
      }
    }
    this.fillCareer();
  }

  private fillCareer(): void {
    const host = this.root.querySelector("#career");
    if (!host || !this.career || this.career.length === 0) return;
    const rows = this.career
      .slice(0, 5)
      .map((r) => `<tr><td>${r.name}</td><td>${r.kills}</td><td>${r.deaths}</td><td>${r.damage_dealt}</td><td>${r.nemesis ?? "—"}</td></tr>`)
      .join("");
    host.innerHTML = `<h2>career · all-time</h2>
      <table><tr><th>pilot</th><th>K</th><th>D</th><th>dmg</th><th>nemesis</th></tr>${rows}</table>`;
  }

  hide(): void {
    this.root.style.display = "none";
  }

  get config(): GarageConfig {
    return this.cfg;
  }

  /** The just-ended life's initial body + patch history; null clears it. */
  setLastLife(life: LastLife | null): void {
    this.lastLife = life;
  }

  /** DEATH REPORT + KILLCAM SCRUBBER: the composed life shown as a value. */
  private lastLifeSection(): string {
    if (!this.lastLife) return "";
    try {
      const lines = lifeReport(this.lastLife.initial, this.lastLife.history);
      lines.push(this.lastLife.pilotLost ? "pilot lost" : "pilot ejected");
      const states = lifeStates(this.lastLife.initial, this.lastLife.history);
      const last = states.length - 1;
      return `
        <div class="lastlife">
          <h2>last life — death report</h2>
          <div class="lastlife-lines">${lines.map((l) => `<div>${l}</div>`).join("")}</div>
          <div class="lastlife-cam" id="killcam-svg">${bodyDiagramSvg(states[last])}</div>
          <input type="range" id="killcam-scrub" min="0" max="${last}" step="1" value="${last}" />
          <p class="lastlife-caption" id="killcam-caption">${this.killcamCaption(last)}</p>
        </div>`;
    } catch {
      return ""; // a broken report must never block redeploying
    }
  }

  private killcamCaption(step: number): string {
    if (!this.lastLife) return "";
    if (step === 0) return `step 0/${this.lastLife.history.length} — deployed`;
    return `step ${step}/${this.lastLife.history.length} — ${stepCaption(this.lastLife.history[step - 1])}`;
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
          const label =
            w === "none"
              ? "none"
              : `${w} ${WEAPON_COST[w as WeaponKind]}pt <small>${WEAPON_BLURB[w as WeaponKind]}</small>`;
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
        ${this.lastLifeSection()}
        <div id="preview"></div>
        <h2>chassis</h2><div class="row">${chassisButtons}</div>
        <h2>weapon · left arm</h2><div class="row">${weaponRow(0)}</div>
        <h2>weapon · right arm</h2><div class="row">${weaponRow(1)}</div>
        <h2>armor plates (+50 HP, 50pt, max ${ARMOR_MAX_PER_VESSEL})</h2>${armorRows}
        <h2>power modules (+50 max energy, −0.5 speed, ${POWER_MODULE_COST}pt, max ${POWER_MODULE_MAX})</h2>
        <div class="armor-row"><span>core</span>
          <button data-module="-1">−</button><b>${this.cfg.modules ?? 0}</b><button data-module="+1">+</button></div>
        <h2>subsystems (pack-mounted, max 1 each)</h2>
        <div class="row">
          <button data-part="shield" class="${this.cfg.shieldGen ? "sel" : ""}">
            shield generator ${SHIELD_GEN_COST}pt <small>100 overshield · regens after 4s quiet</small></button>
          <button data-part="fuel" class="${this.cfg.fuelTank ? "sel" : ""}">
            fuel tank ${FUEL_TANK_COST}pt <small>jets ×0.6 drain · leaks + detonates when holed</small></button>
        </div>
        <p class="budget ${okBudget ? "" : "over"}">${cost} / ${BUDGET} pts</p>
        <button id="deploy" ${okBudget && okProfile ? "" : "disabled"}>DEPLOY</button>
        <div id="career" class="career"></div>
        <p class="hint">WASD move · mouse aim · click fire (hold to charge lasers) · 1/2 weapons · space jump · 2×space jets · shift dash · hold X eject</p>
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
    this.root.querySelectorAll<HTMLButtonElement>("[data-part]").forEach((b) => {
      b.onclick = () => {
        if (b.dataset.part === "shield") this.cfg.shieldGen = !this.cfg.shieldGen;
        if (b.dataset.part === "fuel") this.cfg.fuelTank = !this.cfg.fuelTank;
        this.render();
      };
    });
    this.root.querySelectorAll<HTMLButtonElement>("[data-module]").forEach((b) => {
      b.onclick = () => {
        const next = (this.cfg.modules ?? 0) + Number(b.dataset.module);
        this.cfg.modules = Math.max(0, Math.min(POWER_MODULE_MAX, next));
        this.render();
      };
    });
    const scrub = this.root.querySelector<HTMLInputElement>("#killcam-scrub");
    if (scrub && this.lastLife) {
      const states = lifeStates(this.lastLife.initial, this.lastLife.history);
      const svgHost = this.root.querySelector("#killcam-svg")!;
      const caption = this.root.querySelector("#killcam-caption")!;
      scrub.oninput = () => {
        const i = Number(scrub.value);
        svgHost.innerHTML = bodyDiagramSvg(states[i]);
        caption.textContent = this.killcamCaption(i);
      };
    }
    const deploy = this.root.querySelector<HTMLButtonElement>("#deploy")!;
    deploy.onclick = () => {
      this.lastLife = null; // the report served its purpose
      this.onDeploy(buildMech(this.cfg), this.cfg);
    };
    // the preview canvas survives re-renders; re-attach and show this build
    this.root.querySelector("#preview")!.appendChild(this.preview.canvas);
    this.preview.setBody(body, this.cfg.chassis);
    this.fillCareer(); // re-renders wipe the career table; repaint from cache
  }
}
