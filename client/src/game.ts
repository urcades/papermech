// Render loop, input, interpolation, HUD. Glue only — every rule lives
// server-side or in the pure modules (mech/profiles/damage/mesh).

import * as THREE from "three";
import type { Body } from "paperdoll";

import { distanceGain, sfx } from "./audio";
import { MechMirror } from "./damage";
import { Fx } from "./fx";
import { Garage } from "./garage";
import { type ChassisKind, type GarageConfig } from "./mech";
import { CORE_HEIGHT, compileMesh, vesselBox } from "./mesh";
import { Inventory } from "./inventory";
import { Net } from "./net";
import { salvageableIds } from "./salvage";
import { statusLines } from "./profiles";
import { CASCADE_FEED_MIN, TerrainMirror, cellSize, groupTerrainFacts, isDestructible, structureDims, voxelCenter, voxelId, type CityTuple } from "./terrain";
import type { Fact, GameStateView, InputState, MechView, PilotView, Snapshot, TerrainStructView } from "./protocol";

import { DEPOTS, DEPOT_RADIUS } from "./protocol";

const ARENA_HALF = 60;
/** Hold X this long to punch out. */
const EJECT_HOLD_MS = 500;
/** Garage pad centers — mirrors SPAWN_POINTS in engine.rs. */
const PADS: [number, number][] = [
  [-48, -48],
  [48, 48],
  [-48, 48],
  [48, -48],
];
const INTERP_DELAY_MS = 70;
const PIXELATE = 0.35; // render-target scale: the PS1 crunch
const TINTS = [0xff8844, 0x44aaff, 0x66dd66, 0xdd66dd];

// mirrors sim.rs CITY verbatim: (x, y-center, z, hx, hy, hz)
const CITY: [number, number, number, number, number, number][] = [
  [14, 11.0, 14, 5, 11.0, 5],
  [-14, 14.0, 14, 5, 14.0, 5],
  [14, 9.0, -14, 5, 9.0, 5],
  [-14, 12.0, -14, 5, 12.0, 5],
  [0, 27.0, 34, 8, 27.0, 6],
  [18, 6.0, 32, 4, 6.0, 4],
  [30, 16.0, 40, 6, 16.0, 5],
  [-18, 4.0, 32, 4, 4.0, 4],
  [-32, 20.0, 38, 6, 20.0, 5],
  [0, 24.0, -34, 8, 24.0, 6],
  [22, 8.0, -34, 5, 8.0, 5],
  [-22, 13.0, -36, 5, 13.0, 4],
  [38, 18.0, -40, 4, 18.0, 4],
  [-36, 5.0, -40, 5, 5.0, 5],
  [36, 22.0, 0, 6, 22.0, 8],
  [34, 7.0, 18, 4, 7.0, 4],
  [44, 10.0, -16, 4, 10.0, 4],
  [-36, 25.0, 0, 6, 25.0, 8],
  [-34, 9.0, 18, 4, 9.0, 4],
  [-44, 6.0, -16, 4, 6.0, 4],
  [8, 4.0, 26, 3, 4.0, 3],
  [24, 11.0, 26, 3, 11.0, 3],
  [-26, 10.0, 28, 3, 10.0, 3],
  [28, 6.0, -24, 3, 6.0, 3],
  [-28, 9.0, -26, 3, 9.0, 3],
  [44, 5.0, 34, 3, 5.0, 3],
  [-44, 7.0, 36, 3, 7.0, 3],
  [46, 8.0, -30, 3, 8.0, 3],
  [14, 20.5, 0, 2, 0.5, 10],
  [-14, 23.5, 0, 2, 0.5, 10],
  [0, 30.5, 0, 12, 0.5, 2],
];

type TimedSnapshot = { at: number; snap: Snapshot };

class RemoteMech {
  group: THREE.Group;
  private vesselKey = "";
  private bubble: THREE.Mesh | null = null;
  private osBubble: THREE.Mesh | null = null;
  // combat tells — all overlays live on `group` and survive rebuilds
  private chargeGlow: THREE.Mesh | null = null;
  private chargeMat: THREE.MeshBasicMaterial | null = null;
  private lockFlare: THREE.Mesh | null = null;
  private lockMat: THREE.MeshBasicMaterial | null = null;
  private plate: THREE.Sprite | null = null;
  private plateName = "";

  constructor(private scene: THREE.Scene, private tint: number) {
    this.group = new THREE.Group();
    scene.add(this.group);
  }

  setShield(on: boolean): void {
    if (on && !this.bubble) {
      this.bubble = new THREE.Mesh(
        new THREE.SphereGeometry(3.6, 10, 8),
        new THREE.MeshBasicMaterial({ color: 0x66ccff, transparent: true, opacity: 0.22 }),
      );
      this.bubble.position.y = 2.4;
      this.group.add(this.bubble);
    } else if (!on && this.bubble) {
      this.group.remove(this.bubble);
      this.bubble = null;
    }
  }

  /**
   * Overshield shimmer: same bubble mesh idea as aegis but deliberately
   * distinct — paler blue-white, fainter, slightly tighter. Shown while the
   * pool is healthy (> 30%).
   */
  setOvershield(on: boolean): void {
    if (on && !this.osBubble) {
      this.osBubble = new THREE.Mesh(
        new THREE.SphereGeometry(3.1, 10, 8),
        new THREE.MeshBasicMaterial({ color: 0xcfe9ff, transparent: true, opacity: 0.1, wireframe: true }),
      );
      this.osBubble.position.y = 2.4;
      this.group.add(this.osBubble);
    } else if (!on && this.osBubble) {
      this.group.remove(this.osBubble);
      this.osBubble = null;
    }
  }

  /** Rebuild geometry only when the vessel set changes (i.e. a part fell off). */
  sync(view: MechView): void {
    const key = `${view.chassis}:${Object.keys(view.parts).sort().join(",")}:${view.alive}`;
    if (key !== this.vesselKey) {
      this.vesselKey = key;
      this.scene.remove(this.group);
      const pseudoBody = pseudoBodyFrom(view);
      this.group = compileMesh(pseudoBody, view.chassis as ChassisKind, view.alive ? this.tint : 0x333333);
      this.scene.add(this.group);
      // bubbles lived on the old group; let set*() re-attach them
      this.bubble = null;
      this.osBubble = null;
      // carry the tell overlays over onto the fresh group
      for (const o of [this.chargeGlow, this.lockFlare, this.plate]) {
        if (o) this.group.add(o);
      }
    }
  }

  /** Per-frame combat tells: charge glow, jet-lock flare, nameplate. */
  tick(view: MechView, camDist: number, now: number): void {
    const chassis = view.chassis as ChassisKind;
    // laser charge: a glow on the laser arm, growing + reddening toward 1
    if (view.charge > 0 && view.alive) {
      if (!this.chargeGlow) {
        this.chargeMat = new THREE.MeshBasicMaterial({ color: 0xffaa44, transparent: true, opacity: 0.85 });
        this.chargeGlow = new THREE.Mesh(new THREE.SphereGeometry(0.3, 8, 6), this.chargeMat);
        this.group.add(this.chargeGlow);
      }
      const arm = "arm-l" in view.parts ? "arm-l" : "arm-r" in view.parts ? "arm-r" : "core";
      const b = vesselBox(arm, chassis);
      this.chargeGlow.position.set(b.x, b.y, b.z + 1.0);
      this.chargeGlow.scale.setScalar(0.6 + view.charge * 2.2);
      this.chargeMat!.color.setRGB(1, 0.65 - 0.55 * view.charge, 0.25 - 0.2 * view.charge);
      this.chargeMat!.opacity = 0.55 + 0.4 * view.charge;
    } else if (this.chargeGlow) {
      this.group.remove(this.chargeGlow);
      this.chargeGlow = null;
      this.chargeMat = null;
    }
    // jet burnout: red flicker over the thruster pack — a grounded target
    if (view.jet_locked && view.alive) {
      if (!this.lockFlare) {
        this.lockMat = new THREE.MeshBasicMaterial({ color: 0xff3322, transparent: true, opacity: 0.6 });
        this.lockFlare = new THREE.Mesh(new THREE.BoxGeometry(1.4, 1.1, 0.8), this.lockMat);
        this.group.add(this.lockFlare);
      }
      const b = vesselBox("pack", chassis);
      this.lockFlare.position.set(b.x, b.y, b.z);
      this.lockMat!.opacity = 0.25 + 0.35 * Math.abs(Math.sin(now / 70));
    } else if (this.lockFlare) {
      this.group.remove(this.lockFlare);
      this.lockFlare = null;
      this.lockMat = null;
    }
    // nameplate: dim camera-facing text, hidden when far
    if (view.name !== this.plateName) {
      if (this.plate) this.group.remove(this.plate);
      this.plate = makeNameplate(view.name);
      this.plateName = view.name;
      this.group.add(this.plate);
    }
    if (this.plate) {
      this.plate.position.y = (CORE_HEIGHT[chassis] ?? 3) + 2.6;
      this.plate.visible = view.alive && camDist < 60;
    }
  }

  dispose(): void {
    this.scene.remove(this.group);
  }
}

/** Small canvas-texture name sprite: monospace, dimmed, no border. */
function makeNameplate(name: string): THREE.Sprite {
  const canvas = document.createElement("canvas");
  canvas.width = 256;
  canvas.height = 48;
  const g = canvas.getContext("2d")!;
  g.font = "24px 'Courier New', monospace";
  g.textAlign = "center";
  g.textBaseline = "middle";
  g.fillStyle = "rgba(0,0,0,0.45)";
  const w = Math.min(250, g.measureText(name).width + 16);
  g.fillRect(128 - w / 2, 6, w, 36);
  g.fillStyle = "rgba(232,224,240,0.75)";
  g.fillText(name, 128, 25);
  const tex = new THREE.CanvasTexture(canvas);
  tex.minFilter = THREE.NearestFilter;
  tex.magFilter = THREE.NearestFilter;
  const sprite = new THREE.Sprite(
    new THREE.SpriteMaterial({ map: tex, transparent: true, opacity: 0.8, depthWrite: false }),
  );
  sprite.scale.set(4.2, 0.8, 1);
  return sprite;
}

/**
 * A tiny on-foot pilot: a 0.4u box body + head dot built from a couple of
 * boxes at ~1/8 mech scale — the scale gag against 4u mechs is the point.
 */
function makePilotFigure(): THREE.Group {
  const g = new THREE.Group();
  const lambert = (color: number) => new THREE.MeshLambertMaterial({ color, flatShading: true });
  const suit = lambert(0xffcc55); // high-vis flight suit
  const dark = lambert(0x241f2b);
  const body = new THREE.Mesh(new THREE.BoxGeometry(0.4, 0.7, 0.22), suit);
  body.position.y = 0.55;
  const head = new THREE.Mesh(new THREE.BoxGeometry(0.2, 0.2, 0.2), dark);
  head.position.y = 1.0;
  const visor = new THREE.Mesh(new THREE.BoxGeometry(0.16, 0.06, 0.04), new THREE.MeshBasicMaterial({ color: 0x66ffee }));
  visor.position.set(0, 1.02, 0.11);
  const legL = new THREE.Mesh(new THREE.BoxGeometry(0.13, 0.4, 0.16), dark);
  legL.position.set(-0.1, 0.2, 0);
  const legR = legL.clone();
  legR.position.x = 0.1;
  g.add(body, head, visor, legL, legR);
  return g;
}

/** Remote mechs ship as vessel-HP maps; rebuild a render-only pseudo-body. */
function pseudoBodyFrom(view: MechView): Body {
  const vessels: Record<string, { contains?: { kind: string; type: string; id: string }[] }> = {};
  for (const v of Object.keys(view.parts)) {
    // arm vessels only exist while their weapon is mounted, so a barrel is right
    vessels[v] = v.startsWith("arm-")
      ? { contains: [{ kind: "weapon", type: "mounted", id: `${v}-w` }] }
      : {};
  }
  if (view.chassis === "biped" || view.chassis === "quad") vessels["hips"] = {};
  if (view.chassis === "quad") vessels["rear"] = {};
  return { root: "core", vessels } as Body;
}

export class Game {
  private scene = new THREE.Scene();
  private camera = new THREE.PerspectiveCamera(75, 1, 0.1, 500);
  private renderer: THREE.WebGLRenderer;
  private target: THREE.WebGLRenderTarget;
  private screenScene = new THREE.Scene();
  private screenCamera = new THREE.OrthographicCamera(-1, 1, 1, -1, 0, 1);

  private net!: Net;
  private garage: Garage;
  private playerId: string | null = null;
  private myBody: Body | null = null;
  private myChassis: ChassisKind = "biped";
  private mirror: MechMirror | null = null;
  private dead = false;
  /** true after our own eject: the camera and inputs belong to the pilot */
  private onFoot = false;
  /** hold-X eject: when the hold began, and whether we already sent it */
  private ejectStart: number | null = null;
  private ejectSent = false;

  private snapshots: TimedSnapshot[] = [];
  private remotes = new Map<string, RemoteMech>();
  private yaw = 0;
  private pitch = 0;
  private serverYaw = 0;
  private needYawSync = false;
  private keys = new Set<string>();
  private fire: [boolean, boolean] = [false, false];
  private mouseFire = false;
  private jumpQueued = false;
  private jetHeld = false;
  private lastSpaceDown = 0;
  private activeSlot: 0 | 1 = 0;
  private myWeapons: [string | null, string | null] = [null, null];
  private dash = false;
  /** hyper-burst edge, queued by a WASD double-tap until the next input packet */
  private burstQueued = false;
  private lastMoveTap = new Map<string, number>();
  private lastRampage = 0;
  private lastObituary: { by_name: string; times: number } | null = null;

  private hud: HTMLElement;
  private feed: HTMLElement;
  private board: HTMLElement;
  private inventory!: Inventory;
  private salvageToast!: HTMLElement;
  private nearbyIds: number[] = [];

  constructor(private container: HTMLElement) {
    this.renderer = new THREE.WebGLRenderer({ antialias: false });
    this.renderer.setSize(window.innerWidth, window.innerHeight);
    container.appendChild(this.renderer.domElement);
    this.target = new THREE.WebGLRenderTarget(
      Math.floor(window.innerWidth * PIXELATE),
      Math.floor(window.innerHeight * PIXELATE),
    );
    this.target.texture.minFilter = THREE.NearestFilter;
    this.target.texture.magFilter = THREE.NearestFilter;
    const quad = new THREE.Mesh(
      new THREE.PlaneGeometry(2, 2),
      new THREE.MeshBasicMaterial({ map: this.target.texture }),
    );
    this.screenScene.add(quad);

    this.buildArena();
    this.hud = document.getElementById("hud")!;
    this.feed = document.getElementById("feed")!;
    this.board = document.getElementById("board")!;
    this.garage = new Garage(document.getElementById("garage")!);
    this.garage.onDeploy = (body, cfg) => this.deploy(body, cfg.chassis, cfg);
    this.inventory = new Inventory(document.getElementById("inventory")!);
    this.inventory.onEquip = (partId, target) => this.net.salvage(partId, target);
    this.inventory.onSensor = (query) => this.net.sensor(query);
    this.salvageToast = document.getElementById("salvagetoast")!;
    this.buildSoundControl();
    this.bindInput();
    this.connect();
    (window as unknown as Record<string, unknown>).__mech = this; // debug/bot access

    this.loop();
    setInterval(() => this.pushInput(), 16); // 60 Hz: twitch inputs land next tick
    window.addEventListener("resize", () => this.onResize());
  }

  private connect(): void {
    const server = new URLSearchParams(location.search).get("server");
    const url = server
      ? `ws://${location.hostname}:${server}/ws`
      : location.port === "5173"
        ? `ws://${location.hostname}:3000/ws`
        : `${location.protocol === "https:" ? "wss" : "ws"}://${location.host}/ws`;
    this.net = new Net(url);
    this.net.onMessage = (msg) => {
      switch (msg.type) {
        case "welcome":
          this.playerId = msg.player_id;
          this.garage.hide();
          break;
        case "reject":
          this.garage.show(`server: ${msg.reason}`);
          break;
        case "snapshot": {
          this.snapshots.push({ at: performance.now(), snap: msg });
          if (this.snapshots.length > 40) this.snapshots.shift();
          for (const t of msg.tracers ?? []) this.spawnTracer(t);
          // a projectile that vanished without a successor nearby detonated
          for (const prev of this.prevProjectiles) {
            const survived = (msg.projectiles ?? []).some(
              (p) => Math.hypot(p.pos.x - prev.x, p.pos.y - prev.y, p.pos.z - prev.z) < 4,
            );
            if (!survived) {
              this.fx.explosion(new THREE.Vector3(prev.x, prev.y, prev.z), 2);
              sfx.explosion(prev, 2);
            }
          }
          // a projectile with no predecessor nearby just left a launcher
          for (const p of msg.projectiles ?? []) {
            const isNew = !this.prevProjectiles.some(
              (q) => Math.hypot(p.pos.x - q.x, p.pos.y - q.y, p.pos.z - q.z) < 4,
            );
            if (isNew) sfx.rocketLaunch(p.pos);
          }
          this.prevProjectiles = (msg.projectiles ?? []).map((p) => ({ ...p.pos }));
          const me = this.playerId ? msg.mechs.find((m) => m.id === this.playerId) : undefined;
          if (me) {
            this.nearbyIds = this.mirror
              ? salvageableIds(this.playerId!, this.mirror.body, me.pos, msg)
              : [];
            this.salvageToast.style.display =
              this.nearbyIds.length > 0 && !this.inventory.visible && me.alive ? "block" : "none";
            if (this.inventory.visible) this.refreshInventory();
            this.serverYaw = me.yaw;
            if (this.needYawSync) {
              // adopt the server's spawn orientation so camera-forward and
              // movement-forward agree from the first frame
              this.yaw = me.yaw;
              this.pitch = me.pitch;
              this.needYawSync = false;
            }
            this.updateOwnSounds(me);
          }
          // on foot: yaw self-corrects against the PILOT, not the husk
          const myPilot = this.playerId
            ? (msg.pilots ?? []).find((p) => p.player === this.playerId)
            : undefined;
          if (myPilot) this.serverYaw = myPilot.yaw;
          break;
        }
        case "terrain":
          this.applyTerrainSummary(msg.structures);
          break;
        case "event": {
          // terrain facts arriving in a burst for one structure = a collapse
          // cascade: render those voxels as falling debris + a feed line
          this.cascades = groupTerrainFacts(msg.facts);
          for (const [sid, voxels] of this.cascades) {
            if (voxels.length >= CASCADE_FEED_MIN) this.flashFeed(`part of ${sid} collapsed`);
          }
          for (const f of msg.facts) this.onFact(f);
          this.cascades = null;
          break;
        }
        case "gamestate":
          this.renderGamestate(msg);
          break;
        case "sensor":
          if (this.inventory.visible) this.inventory.setSensorResults(msg.results);
          break;
        case "obituary":
          this.lastObituary = { by_name: msg.by_name, times: msg.times };
          break;
        case "pilot_docked":
          // reached a garage pad on foot: re-mech via the garage
          document.exitPointerLock();
          this.garage.show("PILOT RECOVERED — rebuild and redeploy");
          break;
        case "repaired":
          // a Damage fact was RETRACTED server-side; the snapshot already
          // carries the restored HP — this is purely the sparkle + chime
          this.repairFx(msg.player);
          break;
      }
    };
    this.net.onClose = () => this.garage.show("connection lost — refresh to rejoin");
  }

  private deploy(body: Body, chassis: ChassisKind, cfg?: GarageConfig): void {
    this.myBody = body;
    this.myChassis = chassis;
    this.mirror = new MechMirror(body);
    if (this.playerId === null) {
      const name = `pilot-${Math.floor(Math.random() * 1000)}`;
      this.net.join(name, body);
    } else {
      this.net.respawn(body);
    }
    this.dead = false;
    this.onFoot = false;
    this.ejectStart = null;
    this.ejectSent = false;
    this.needYawSync = true;
    this.myWeapons = cfg ? [cfg.weapons[0], cfg.weapons[1]] : [null, null];
    this.activeSlot = this.myWeapons[0] ? 0 : 1;
    this.mouseFire = false;
    this.fire = [false, false];
    this.dash = false;
    this.burstQueued = false;
    this.keys.clear();
    this.garage.hide();
    this.renderer.domElement.requestPointerLock();
  }

  /** Last single-hit damage per victim — decides the pilot's fate on a kill. */
  private lastDamage = new Map<string, number>();
  private prevMyY = 0;
  private prevMyVy = 0;
  private prevShielded = new Map<string, boolean>();

  /** Own-mech audio derived from the authoritative snapshot. */
  private updateOwnSounds(me: MechView): void {
    // laser-charge whine keyed to our own charge value
    sfx.charge("self", me.alive ? me.charge : 0, 1);
    // jet rumble while our thrusters can actually be lit
    const airborne = me.pos.y > 0.15;
    const jetting = me.alive && this.jetHeld && airborne && !me.jet_locked && me.energy > 1;
    sfx.jets(jetting ? 0.5 + 0.5 * (me.energy / Math.max(1, me.energy_max)) : 0);
    // landing thud scaled by the vertical speed we carried into the ground
    if (this.prevMyY > 0.25 && me.pos.y <= 0.25 && this.prevMyVy < -4) {
      sfx.land(-this.prevMyVy);
    }
    this.prevMyY = me.pos.y;
    this.prevMyVy = me.vel.y;
    // own aegis deploy (remote deploys are handled in renderWorld)
    if (me.shielded && !this.prevShielded.get("self")) sfx.aegis();
    this.prevShielded.set("self", me.shielded);
  }

  private onFact(fact: Fact): void {
    if ("damage" in fact) {
      this.lastDamage.set(fact.damage.victim, fact.damage.amount);
    }
    // terrain facts touch the arena, not any mech mirror
    if ("terrain_destroyed" in fact) {
      this.removeTerrainVoxel(fact.terrain_destroyed.structure, fact.terrain_destroyed.voxel, true);
      return;
    }
    if (!this.playerId || !this.mirror) return;
    if ("ejected" in fact) {
      // the relay again: the fact becomes a removeElement patch that pulls
      // the crew element from the core; papermold "crewed" flips false
      if (fact.ejected.player === this.playerId) {
        this.mirror.applyFact(fact);
        this.onFoot = true;
        this.ejectStart = null;
        this.ejectSent = false;
      }
      this.flashFeed(`${fact.ejected.player} punched out — pilot on foot`);
      return;
    }
    // limb regrowth: the recorded destruction patch runs in reverse
    // (paperfold invertPatch) and papermold re-judges — SENSORS OFFLINE
    // un-flips when the head regrows
    if ("part_restored" in fact) {
      const { player, vessel } = fact.part_restored;
      if (player === this.playerId) {
        this.mirror.applyFact(fact);
        // a regrown arm returns with its original weapon — read it back
        // off the inverted patch's own result, never guessed
        const el = this.mirror.body.vessels[vessel]?.contains?.find((e) => e.kind === "weapon");
        if (el && (vessel === "arm-l" || vessel === "arm-r")) {
          this.myWeapons[vessel === "arm-l" ? 0 : 1] = el.type ?? null;
        }
        if (this.inventory.visible) this.refreshInventory();
        this.flashFeed(`${vessel} restored`);
      } else {
        this.flashFeed(`${player} regrew a ${vessel}`);
      }
      this.repairFx(player);
      return;
    }
    // own mech: run the full relay — patch, re-judge, HUD flips
    if ("salvaged" in fact) {
      if (fact.salvaged.player === this.playerId) {
        this.mirror.applyFact(fact);
        if (fact.salvaged.kind !== "plate") {
          const slot = fact.salvaged.vessel === "arm-l" ? 0 : 1;
          this.myWeapons[slot] = fact.salvaged.kind;
          this.activeSlot = slot as 0 | 1;
        }
        if (this.inventory.visible) this.refreshInventory();
        sfx.pickup();
      }
      this.flashFeed(`${fact.salvaged.player} salvaged a ${fact.salvaged.kind}`);
      return;
    }
    const victimOf = (f: Fact): string | null =>
      "part_destroyed" in f ? f.part_destroyed.victim : "kill" in f ? f.kill.victim : null;
    if (victimOf(fact) === this.playerId) {
      this.mirror.applyFact(fact);
      if ("kill" in fact) {
        this.dead = true;
        // snapshot the life for the death report BEFORE respawn resets the
        // mirror: initial body + the full patch history (kill included)
        if (this.myBody) {
          // pilot fate: a final blow of >= 80 in one hit kills the pilot
          // with the mech; anything softer leaves time to eject
          this.garage.setLastLife({
            initial: structuredClone(this.myBody) as Body,
            history: [...this.mirror.history],
            // an on-foot pilot shot down is always lost; in the mech a
            // final blow of >= 80 in one hit kills the pilot with it
            pilotLost: this.onFoot || (this.lastDamage.get(this.playerId) ?? 0) >= 80,
          });
        }
        this.onFoot = false;
        this.inventory.hide();
        document.exitPointerLock();
        setTimeout(() => {
          const ob = this.lastObituary;
          const by = ob ? ` by ${ob.by_name}${ob.times > 1 ? ` (${ob.times}× now)` : ""}` : "";
          this.lastObituary = null;
          this.garage.show(`MECH DESTROYED${by} — rebuild and redeploy`);
        }, 900);
      }
    }
    if ("kill" in fact) this.explodeAt(fact.kill.victim, 3);
    if ("part_destroyed" in fact) {
      // a fuel tank doesn't just fall off — it detonates
      const big = fact.part_destroyed.vessel === "fuel-tank";
      this.explodeAt(fact.part_destroyed.victim, big ? 3 : 1.2, fact.part_destroyed.vessel);
    }
    if ("kill" in fact) this.flashFeed(`${fact.kill.killer} destroyed ${fact.kill.victim}`);
    if ("part_destroyed" in fact)
      this.flashFeed(`${fact.part_destroyed.by} blew ${fact.part_destroyed.victim}'s ${fact.part_destroyed.vessel} off`);
  }

  /** Big center-screen HUD callout (DOUBLE KILL / RAMPAGE), briefly. */
  private flashCallout(text: string): void {
    const el = document.createElement("div");
    el.textContent = text;
    el.style.cssText =
      "position:fixed;top:22%;left:50%;transform:translateX(-50%);font:bold 34px monospace;" +
      "color:#ffd23f;text-shadow:0 0 12px #ff5416;letter-spacing:0.2em;pointer-events:none;z-index:30";
    document.body.appendChild(el);
    setTimeout(() => el.remove(), 2200);
  }

  private flashFeed(line: string): void {
    const el = document.createElement("div");
    el.textContent = line;
    this.feed.prepend(el);
    while (this.feed.children.length > 6) this.feed.lastChild?.remove();
    setTimeout(() => el.remove(), 6000);
  }

  private renderGamestate(gs: GameStateView): void {
    // rampage: kills within the server's 30s Retain window, per slot
    const mine = gs.rampage?.find(([p]) => p === this.playerId)?.[1] ?? 0;
    if (mine >= 2 && mine > this.lastRampage) {
      this.flashCallout(mine === 2 ? "DOUBLE KILL" : mine === 3 ? "TRIPLE KILL" : "RAMPAGE");
    }
    this.lastRampage = mine;
    const rows = gs.scoreboard
      .map((r) => `<tr><td>${r.player}</td><td>${r.kills}</td><td>${r.deaths}</td><td>${r.damage_dealt}</td><td>${r.parts_lost}</td></tr>`)
      .join("");
    this.board.innerHTML = `<table><tr><th>pilot</th><th>K</th><th>D</th><th>dmg</th><th>parts lost</th></tr>${rows}</table>`;
  }

  /** Tiny SND volume slider, bottom-right; persists via localStorage. */
  private buildSoundControl(): void {
    const box = document.createElement("div");
    box.id = "snd";
    const label = document.createElement("span");
    label.textContent = "SND";
    const slider = document.createElement("input");
    slider.type = "range";
    slider.min = "0";
    slider.max = "100";
    slider.value = String(Math.round(sfx.getVolume() * 100));
    slider.oninput = () => {
      sfx.unlock();
      sfx.setVolume(Number(slider.value) / 100);
    };
    // keep WASD/space from leaking into the slider once focused
    slider.onchange = () => slider.blur();
    box.append(label, slider);
    document.body.appendChild(box);
  }

  private bindInput(): void {
    const canvas = this.renderer.domElement;
    canvas.addEventListener("click", () => {
      sfx.unlock();
      if (this.playerId && !this.dead) canvas.requestPointerLock();
    });
    // any gesture unlocks audio; garage/inventory buttons tick quietly
    document.addEventListener("click", (e) => {
      sfx.unlock();
      if ((e.target as HTMLElement | null)?.closest("button")) sfx.uiTick();
    });
    document.addEventListener("mousemove", (e) => {
      if (document.pointerLockElement !== canvas) return;
      this.yaw -= e.movementX * 0.0025;
      this.pitch = Math.max(-1.3, Math.min(1.3, this.pitch - e.movementY * 0.0025));
    });
    document.addEventListener("keydown", (e) => {
      sfx.unlock();
      if (e.code === "Space" && !e.repeat) {
        e.preventDefault();
        const now = performance.now();
        const me = this.snapshots[this.snapshots.length - 1]?.snap.mechs.find(
          (m) => m.id === this.playerId,
        );
        const airborne = (me?.pos.y ?? 0) > 0.15;
        if (airborne || now - this.lastSpaceDown < 300) {
          // any tap while airborne (or a quick double-tap from the ground)
          // lights the thrusters for as long as space is held
          this.jetHeld = true;
        } else {
          this.jumpQueued = true;
          if (this.playerId && !this.dead) sfx.jump();
        }
        this.lastSpaceDown = now;
        return;
      }
      if (e.code === "Tab") {
        e.preventDefault();
        if (this.playerId && !this.dead) {
          if (this.inventory.toggle()) {
            document.exitPointerLock();
            this.refreshInventory();
          }
        }
        return;
      }
      this.keys.add(e.code);
      // double-tap a movement key (two real keydowns within 250ms; auto-repeat
      // doesn't count) -> hyper-burst edge, latched server-side like jump
      if (!e.repeat && (e.code === "KeyW" || e.code === "KeyA" || e.code === "KeyS" || e.code === "KeyD")) {
        const now = performance.now();
        if (now - (this.lastMoveTap.get(e.code) ?? -Infinity) < 250) this.burstQueued = true;
        this.lastMoveTap.set(e.code, now);
      }
      if (e.code === "ShiftLeft") this.dash = true;
      if (e.code === "Digit1" && this.myWeapons[0]) this.activeSlot = 0;
      if (e.code === "Digit2" && this.myWeapons[1]) this.activeSlot = 1;
    });
    document.addEventListener("keyup", (e) => {
      if (e.code === "Space") this.jetHeld = false;
      this.keys.delete(e.code);
    });
    document.addEventListener("mousedown", (e) => {
      if (document.pointerLockElement !== canvas) return;
      if (e.button === 0 || e.button === 2) this.mouseFire = true;
    });
    document.addEventListener("mouseup", () => {
      this.mouseFire = false;
    });
    document.addEventListener("contextmenu", (e) => e.preventDefault());
    const hint = document.getElementById("lockhint")!;
    const refreshHint = () => {
      const locked = document.pointerLockElement === canvas;
      hint.style.display = this.playerId && !this.dead && !locked ? "block" : "none";
    };
    document.addEventListener("pointerlockchange", refreshHint);
    document.addEventListener("pointerlockerror", refreshHint);
    setInterval(refreshHint, 500);
  }

  private pushInput(): void {
    if (!this.playerId || this.dead) return;
    // hold X for 0.5s to punch out (only meaningful while alive and mech'd)
    if (this.keys.has("KeyX") && !this.onFoot) {
      const now = performance.now();
      if (this.ejectStart === null) this.ejectStart = now;
      else if (!this.ejectSent && now - this.ejectStart >= EJECT_HOLD_MS) {
        this.ejectSent = true;
        this.net.eject();
      }
    } else {
      this.ejectStart = null;
      this.ejectSent = false;
    }
    // Q/E turn without the mouse (and as a pointer-lock fallback)
    if (this.keys.has("KeyQ")) this.yaw += 0.06;
    if (this.keys.has("KeyE")) this.yaw -= 0.06;
    const wrap = (a: number) => Math.atan2(Math.sin(a), Math.cos(a));
    const input: InputState = {
      throttle: (this.keys.has("KeyW") ? 1 : 0) + (this.keys.has("KeyS") ? -1 : 0),
      // screen-right is the negation of the server's right vector, so D is -1
      strafe: (this.keys.has("KeyA") ? 1 : 0) + (this.keys.has("KeyD") ? -1 : 0),
      // self-correcting: send the yaw error vs the server's last known yaw,
      // so clamped/dropped inputs can never accumulate drift
      turn: Math.max(-0.5, Math.min(0.5, wrap(this.yaw - this.serverYaw))),
      pitch: this.pitch,
      dash: this.dash,
      jump: this.jumpQueued,
      jet: this.jetHeld,
      burst: this.burstQueued,
      // on foot there is nothing to fire: mouseFire is ignored
      fire: this.onFoot
        ? [false, false]
        : [this.activeSlot === 0 && this.mouseFire, this.activeSlot === 1 && this.mouseFire],
    };
    this.dash = false;
    this.jumpQueued = false;
    this.burstQueued = false;
    this.net.sendInput(input);
  }

  private buildArena(): void {
    this.scene.background = new THREE.Color(0x1a1420);
    this.scene.fog = new THREE.Fog(0x1a1420, 50, 260);
    const sun = new THREE.DirectionalLight(0xfff2dd, 3.2);
    sun.position.set(30, 60, 20);
    this.scene.add(sun, new THREE.AmbientLight(0x9988bb, 2.4));

    const floor = new THREE.Mesh(
      new THREE.PlaneGeometry(ARENA_HALF * 2, ARENA_HALF * 2, 24, 24),
      new THREE.MeshLambertMaterial({ color: 0x4a4156, flatShading: true, wireframe: false }),
    );
    floor.rotation.x = -Math.PI / 2;
    this.scene.add(floor);
    const grid = new THREE.GridHelper(ARENA_HALF * 2, 24, 0x6a5a7a, 0x4a3f56);
    (grid.material as THREE.Material).opacity = 0.6;
    this.scene.add(grid);

    // building palette varies with height so the skyline reads at a glance
    const shades = [0x554a66, 0x6a5a7a, 0x8a7a9a, 0x4a4156].map(
      (color) => new THREE.MeshLambertMaterial({ color, flatShading: true }),
    );
    const deckMat = new THREE.MeshLambertMaterial({ color: 0x8a7a55, flatShading: true });
    CITY.forEach((tuple, idx) => {
      const [x, yc, z, hx, hy, hz] = tuple;
      const isDeck = hy <= 0.5;
      const mat = isDeck ? deckMat : shades[Math.min(3, Math.floor((hy * 2) / 18))];
      if (isDestructible(tuple)) {
        // lower/mid buildings + catwalks render per-voxel so holes are real
        this.buildDestructible(`bldg-${idx}`, tuple, mat);
        return;
      }
      const box = new THREE.Mesh(new THREE.BoxGeometry(hx * 2, hy * 2, hz * 2), mat);
      box.position.set(x, yc, z);
      this.scene.add(box);
      if (!isDeck) {
        // a lighter parapet slab makes rooftops readable from below
        const cap = new THREE.Mesh(new THREE.BoxGeometry(hx * 2 + 0.4, 0.5, hz * 2 + 0.4), deckMat);
        cap.position.set(x, yc + hy + 0.25, z);
        this.scene.add(cap);
      }
    });
    // garage pads: flat glowing discs at the four spawn corners — an
    // on-foot pilot who reaches one re-mechs
    const padMat = new THREE.MeshBasicMaterial({ color: 0x66ffcc, transparent: true, opacity: 0.28 });
    const rimMat = new THREE.MeshBasicMaterial({ color: 0x66ffcc, transparent: true, opacity: 0.6 });
    for (const [px, pz] of PADS) {
      const pad = new THREE.Mesh(new THREE.CylinderGeometry(4, 4, 0.08, 20), padMat);
      pad.position.set(px, 0.04, pz);
      const rim = new THREE.Mesh(new THREE.TorusGeometry(4, 0.09, 6, 20), rimMat);
      rim.rotation.x = -Math.PI / 2;
      rim.position.set(px, 0.1, pz);
      this.scene.add(pad, rim);
    }
    // repair depot pads: glowing green-cross landmarks (mirrors DEPOTS)
    const depotMat = new THREE.MeshLambertMaterial({ color: 0x123a24, emissive: 0x0c4a26, flatShading: true });
    const crossMat = new THREE.MeshBasicMaterial({ color: 0x5cff9b });
    for (const [dx, dz] of DEPOTS) {
      const pad = new THREE.Mesh(new THREE.BoxGeometry(DEPOT_RADIUS * 2, 0.3, DEPOT_RADIUS * 2), depotMat);
      pad.position.set(dx, 0.15, dz);
      this.scene.add(pad);
      for (const [w, d] of [
        [DEPOT_RADIUS * 1.4, 1.2],
        [1.2, DEPOT_RADIUS * 1.4],
      ]) {
        const bar = new THREE.Mesh(new THREE.BoxGeometry(w, 0.12, d), crossMat);
        bar.position.set(dx, 0.38, dz);
        this.scene.add(bar);
      }
    }
    this.scatterClutter();
    const wallMat = new THREE.MeshLambertMaterial({ color: 0x2a2233, flatShading: true });
    for (const [x, z, w, d] of [
      [0, -ARENA_HALF - 1, ARENA_HALF * 2 + 4, 2],
      [0, ARENA_HALF + 1, ARENA_HALF * 2 + 4, 2],
      [-ARENA_HALF - 1, 0, 2, ARENA_HALF * 2 + 4],
      [ARENA_HALF + 1, 0, 2, ARENA_HALF * 2 + 4],
    ]) {
      const wall = new THREE.Mesh(new THREE.BoxGeometry(w, 60, d), wallMat);
      wall.position.set(x, 30, z);
      this.scene.add(wall);
    }
  }

  /** structure id -> render + structural mirror for destructible terrain */
  private terrain = new Map<
    string,
    { mirror: TerrainMirror; mesh: THREE.InstancedMesh; slot: Map<string, number>; tuple: CityTuple }
  >();

  /** One InstancedMesh per destructible structure; one instance per voxel. */
  private buildDestructible(id: string, tuple: CityTuple, mat: THREE.Material): void {
    const [nx, ny, nz] = structureDims(tuple);
    const [cx, cy, cz] = cellSize(tuple);
    const mesh = new THREE.InstancedMesh(new THREE.BoxGeometry(cx, cy, cz), mat, nx * ny * nz);
    const slot = new Map<string, number>();
    const m = new THREE.Matrix4();
    let n = 0;
    for (let k = 0; k < nz; k++)
      for (let j = 0; j < ny; j++)
        for (let i = 0; i < nx; i++) {
          const c = voxelCenter(tuple, i, j, k);
          mesh.setMatrixAt(n, m.makeTranslation(c.x, c.y, c.z));
          slot.set(voxelId(i, j, k), n);
          n++;
        }
    mesh.instanceMatrix.needsUpdate = true;
    this.scene.add(mesh);
    this.terrain.set(id, { mirror: new TerrainMirror(id, tuple), mesh, slot, tuple });
  }

  /** Welcome-time voxel state: knock out everything already destroyed. */
  private applyTerrainSummary(structures: TerrainStructView[]): void {
    for (const s of structures) {
      for (const v of s.missing) this.removeTerrainVoxel(s.id, v, false);
    }
  }

  /**
   * The terrain relay: the same fact every other client got becomes the
   * same paperfold deleteVessel patch (TerrainMirror), the instance
   * disappears, and papermold re-judges "standing".
   */
  /** Terrain cascade grouping for the Event message being processed, if any. */
  private cascades: Map<string, string[]> | null = null;

  private removeTerrainVoxel(structureId: string, voxel: string, fx: boolean): void {
    const t = this.terrain.get(structureId);
    if (!t) return;
    const wasStanding = t.mirror.isStanding();
    if (!t.mirror.removeVoxel(voxel)) return; // already gone
    const n = t.slot.get(voxel);
    if (n !== undefined) {
      t.mesh.setMatrixAt(n, new THREE.Matrix4().makeScale(0, 0, 0));
      t.mesh.instanceMatrix.needsUpdate = true;
    }
    if (fx) {
      const m = voxel.match(/^vx-(\d+)-(\d+)-(\d+)$/);
      if (m) {
        const c = voxelCenter(t.tuple, +m[1], +m[2], +m[3]);
        const at = new THREE.Vector3(c.x, c.y, c.z);
        // multi-voxel bursts read as structural collapse: the voxels FALL
        // (brief gravity tween + ground smoke) instead of exploding in place
        const cascade = (this.cascades?.get(structureId)?.length ?? 0) >= 2;
        if (cascade) {
          this.fx.debrisFall(at, Math.min(cellSize(t.tuple)[0], 2) * 0.8);
        } else {
          this.fx.explosion(at, 0.8);
          this.fx.smokePuff(at, 0.6);
        }
      }
      if (wasStanding && !t.mirror.isStanding()) this.flashFeed(`${structureId} leveled`);
    }
  }

  /**
   * Street-level set dressing: cars, trees, lamps, kiosks. Purely cosmetic
   * (no hitboxes — a 6m war machine does not notice a hatchback), seeded so
   * every client scatters the identical city.
   */
  private scatterClutter(): void {
    // mulberry32: tiny deterministic PRNG
    let seed = 0x9e3779b9;
    const rand = () => {
      seed |= 0;
      seed = (seed + 0x6d2b79f5) | 0;
      let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
      t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
      return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
    };
    const insideBuilding = (x: number, z: number) =>
      CITY.some(([bx, yc, bz, hx, hy, hz]) => {
        if (yc - hy > 0.1) return false; // catwalks don't block the street
        return Math.abs(x - bx) < hx + 1.2 && Math.abs(z - bz) < hz + 1.2;
      });
    const nearSpawn = (x: number, z: number) =>
      [[-48, -48], [48, 48], [-48, 48], [48, -48]].some(([sx, sz]) => Math.abs(x - sx) < 5 && Math.abs(z - sz) < 5);
    const spot = (): [number, number] => {
      for (let tries = 0; tries < 40; tries++) {
        const x = (rand() * 2 - 1) * (ARENA_HALF - 3);
        const z = (rand() * 2 - 1) * (ARENA_HALF - 3);
        if (!insideBuilding(x, z) && !nearSpawn(x, z)) return [x, z];
      }
      return [0, -55];
    };
    const lambert = (color: number) => new THREE.MeshLambertMaterial({ color, flatShading: true });
    const clutter = new THREE.Group();

    const carColors = [0x8a4a4a, 0x4a6a8a, 0x8a8a6a, 0x5a5a5a, 0x6a4a7a].map(lambert);
    const glass = lambert(0x2a2233);
    for (let i = 0; i < 42; i++) {
      const [x, z] = spot();
      const car = new THREE.Group();
      const body = new THREE.Mesh(new THREE.BoxGeometry(1.1, 0.35, 2.3), carColors[i % carColors.length]);
      body.position.y = 0.28;
      const cabin = new THREE.Mesh(new THREE.BoxGeometry(0.95, 0.28, 1.1), glass);
      cabin.position.set(0, 0.58, -0.15);
      car.add(body, cabin);
      car.position.set(x, 0, z);
      car.rotation.y = Math.floor(rand() * 8) * (Math.PI / 4); // parked on the grid, mostly
      clutter.add(car);
    }

    const trunkMat = lambert(0x5a4634);
    const leafMats = [0x3a6a4a, 0x4a7a4a, 0x6a7a3a].map(lambert);
    for (let i = 0; i < 55; i++) {
      const [x, z] = spot();
      const h = 1.4 + rand() * 1.6;
      const tree = new THREE.Group();
      const trunk = new THREE.Mesh(new THREE.BoxGeometry(0.18, h, 0.18), trunkMat);
      trunk.position.y = h / 2;
      const canopy = new THREE.Mesh(
        new THREE.ConeGeometry(0.55 + rand() * 0.5, h * 0.9, 5),
        leafMats[i % leafMats.length],
      );
      canopy.position.y = h + h * 0.35;
      tree.add(trunk, canopy);
      tree.position.set(x, 0, z);
      clutter.add(tree);
    }

    const poleMat = lambert(0x3a3a44);
    const lampMat = new THREE.MeshBasicMaterial({ color: 0xffdd88 });
    for (let i = 0; i < 26; i++) {
      const [x, z] = spot();
      const pole = new THREE.Mesh(new THREE.BoxGeometry(0.12, 3.2, 0.12), poleMat);
      pole.position.set(x, 1.6, z);
      const head = new THREE.Mesh(new THREE.BoxGeometry(0.3, 0.18, 0.3), lampMat);
      head.position.set(x, 3.25, z);
      clutter.add(pole, head);
    }

    const kioskMats = [0x6a5a4a, 0x4a5a6a].map(lambert);
    for (let i = 0; i < 12; i++) {
      const [x, z] = spot();
      const kiosk = new THREE.Mesh(new THREE.BoxGeometry(1.6, 1.1, 1.2), kioskMats[i % 2]);
      kiosk.position.set(x, 0.55, z);
      kiosk.rotation.y = Math.floor(rand() * 4) * (Math.PI / 2);
      const roof = new THREE.Mesh(new THREE.BoxGeometry(1.9, 0.12, 1.5), lambert(0x8a7a55));
      roof.position.set(x, 1.16, z);
      roof.rotation.y = kiosk.rotation.y;
      clutter.add(kiosk, roof);
    }

    this.scene.add(clutter);
  }

  /** Interpolated view of the world INTERP_DELAY_MS in the past. */
  private interpolated(): Snapshot | null {
    if (this.snapshots.length === 0) return null;
    const t = performance.now() - INTERP_DELAY_MS;
    let a = this.snapshots[0];
    let b = this.snapshots[this.snapshots.length - 1];
    for (let i = 0; i < this.snapshots.length - 1; i++) {
      if (this.snapshots[i].at <= t && this.snapshots[i + 1].at >= t) {
        a = this.snapshots[i];
        b = this.snapshots[i + 1];
        break;
      }
    }
    if (a === b || b.at === a.at) return b.snap;
    const f = Math.max(0, Math.min(1, (t - a.at) / (b.at - a.at)));
    const lerp = (x: number, y: number) => x + (y - x) * f;
    const mechs: MechView[] = b.snap.mechs.map((mb) => {
      const ma = a.snap.mechs.find((m) => m.id === mb.id);
      if (!ma) return mb;
      return {
        ...mb,
        pos: { x: lerp(ma.pos.x, mb.pos.x), y: lerp(ma.pos.y, mb.pos.y), z: lerp(ma.pos.z, mb.pos.z) },
        yaw: lerp(ma.yaw, mb.yaw),
      };
    });
    const pilots = (b.snap.pilots ?? []).map((pb) => {
      const pa = (a.snap.pilots ?? []).find((p) => p.player === pb.player);
      if (!pa) return pb;
      return { ...pb, pos: { x: lerp(pa.pos.x, pb.pos.x), y: lerp(pa.pos.y, pb.pos.y), z: lerp(pa.pos.z, pb.pos.z) } };
    });
    return { ...b.snap, mechs, pilots };
  }

  /** Green depot sparkle + soft chime at a mech's hull. */
  private repairFx(mechId: string): void {
    const snap = this.snapshots[this.snapshots.length - 1]?.snap;
    const m = snap?.mechs.find((x) => x.id === mechId);
    if (!m) return;
    const y = m.pos.y + (CORE_HEIGHT[m.chassis as ChassisKind] ?? 3);
    this.fx.repairSparkle(new THREE.Vector3(m.pos.x, y, m.pos.z));
    if (mechId === this.playerId) sfx.repair();
  }

  private explodeAt(mechId: string, size: number, vessel?: string): void {
    const snap = this.snapshots[this.snapshots.length - 1]?.snap;
    const m = snap?.mechs.find((x) => x.id === mechId);
    if (!m) return;
    const off = vessel ? vesselBox(vessel, m.chassis as ChassisKind) : { x: 0, y: CORE_HEIGHT[m.chassis as ChassisKind] ?? 3, z: 0 };
    const at = { x: m.pos.x + off.x, y: m.pos.y + off.y, z: m.pos.z + off.z };
    this.fx.explosion(new THREE.Vector3(at.x, at.y, at.z), size);
    // kill-sized blasts (>= 3) get the long death boom on top
    if (size >= 3) sfx.death(at);
    else sfx.explosion(at, size);
  }

  /** Base HP per vessel name — VFX thresholds only, armor ignored. */
  private static BASE_HP: Record<string, number> = {
    core: 300, "arm-l": 100, "arm-r": 100, head: 80, pack: 100, treads: 400,
    "shield-gen": 80, "fuel-tank": 120,
    "leg-l": 150, "leg-r": 150, "leg-fl": 100, "leg-fr": 100, "leg-bl": 100, "leg-br": 100,
  };

  /** Hurt vessels smoke; badly hurt ones arc with electricity. */
  private emitDamageAmbience(now: number): void {
    if (now - this.lastEmberAt < 140) return;
    this.lastEmberAt = now;
    const snap = this.snapshots[this.snapshots.length - 1]?.snap;
    if (!snap) return;
    for (const m of snap.mechs) {
      if (!m.alive) continue;
      for (const [vessel, hp] of Object.entries(m.parts)) {
        const base = Game.BASE_HP[vessel];
        if (!base) continue;
        // a holed fuel tank (below half) drips fuel continuously
        if (vessel === "fuel-tank" && hp < 60) {
          const fb = vesselBox(vessel, m.chassis as ChassisKind);
          this.fx.drip(new THREE.Vector3(m.pos.x + fb.x, m.pos.y + fb.y - 0.2, m.pos.z + fb.z));
        }
        const frac = hp / base;
        if (frac >= 0.45) continue;
        const b = vesselBox(vessel, m.chassis as ChassisKind);
        const at = new THREE.Vector3(m.pos.x + b.x, m.pos.y + b.y, m.pos.z + b.z);
        if (Math.random() < 0.55) this.fx.smokePuff(at, 0.32);
        if (frac < 0.22 && Math.random() < 0.5) this.fx.crackle(at);
      }
    }
  }

  private refreshInventory(): void {
    if (!this.mirror || !this.playerId) return;
    const snap = this.snapshots[this.snapshots.length - 1]?.snap;
    if (!snap) return;
    const me = snap.mechs.find((m) => m.id === this.playerId);
    const nearby = (snap.parts ?? []).filter((p) => this.nearbyIds.includes(p.id));
    this.inventory.refresh(this.mirror.body, me?.parts ?? {}, nearby);
  }

  private partMeshes = new Map<number, THREE.Mesh>();

  private renderDroppedParts(snap: Snapshot): void {
    const seen = new Set<number>();
    for (const p of snap.parts ?? []) {
      seen.add(p.id);
      let mesh = this.partMeshes.get(p.id);
      if (!mesh) {
        const isPlate = p.kind === "plate";
        mesh = new THREE.Mesh(
          isPlate ? new THREE.BoxGeometry(1.0, 0.25, 1.0) : new THREE.BoxGeometry(0.5, 0.5, 1.6),
          new THREE.MeshLambertMaterial({ color: isPlate ? 0x99aabb : 0xffcc55, flatShading: true }),
        );
        this.scene.add(mesh);
        this.partMeshes.set(p.id, mesh);
      }
      mesh.position.set(p.pos.x, 0.6 + Math.sin(performance.now() / 400 + p.id) * 0.15, p.pos.z);
      mesh.rotation.y = performance.now() / 900 + p.id;
    }
    for (const [id, mesh] of [...this.partMeshes]) {
      if (!seen.has(id)) {
        this.scene.remove(mesh);
        this.partMeshes.delete(id);
      }
    }
  }

  private fx = new Fx(this.scene);
  private prevProjectiles: { x: number; y: number; z: number }[] = [];
  private lastEmberAt = 0;

  private projectileMeshes: THREE.Mesh[] = [];
  private effects: { obj: THREE.Object3D; until: number; mat: THREE.Material }[] = [];

  /** A hitscan beam that fades out fast, plus an impact spark on hit. */
  private spawnTracer(t: { from: { x: number; y: number; z: number }; to: { x: number; y: number; z: number }; hit: boolean; kind?: string }): void {
    const from = new THREE.Vector3(t.from.x, t.from.y, t.from.z);
    const to = new THREE.Vector3(t.to.x, t.to.y, t.to.z);
    const len = from.distanceTo(to);
    if (len < 0.01) return;
    // one sound per tracer, gain/pan by the muzzle point; if the muzzle is
    // ours we know the exact weapon voice, remotely "shot" is generic
    const ownMuzzle = from.distanceTo(this.camera.position) < 3;
    if (t.kind === "laser") sfx.laserFire(t.from);
    else if (t.kind === "blade") sfx.bladeSwing(t.from);
    else sfx.shot(ownMuzzle ? this.myWeapons[this.activeSlot] : null, ownMuzzle ? undefined : t.from);
    const style =
      t.kind === "laser"
        ? { color: 0xff5566, w: 0.28, ttl: 220 }
        : t.kind === "blade"
          ? { color: 0x66ffee, w: 0.5, ttl: 160 }
          : { color: 0xffee88, w: 0.07, ttl: 110 };
    const beamMat = new THREE.MeshBasicMaterial({ color: style.color, transparent: true, opacity: 0.9 });
    const beam = new THREE.Mesh(new THREE.BoxGeometry(style.w, style.w, len), beamMat);
    beam.position.copy(from.clone().add(to).multiplyScalar(0.5));
    beam.lookAt(to);
    this.scene.add(beam);
    this.effects.push({ obj: beam, until: performance.now() + style.ttl, mat: beamMat });
    if (t.kind !== "blade" && t.kind !== "laser") this.fx.casing(from);
    // a beam that stopped short of max range hit something solid — building,
    // floor, or mech — so it leaves a scorch there
    if (t.kind !== "blade" && len < 480) this.fx.impactMark(to, t.kind === "laser");
    if (t.hit) {
      const sparkMat = new THREE.MeshBasicMaterial({ color: 0xffaa33, transparent: true, opacity: 1 });
      const spark = new THREE.Mesh(new THREE.SphereGeometry(0.55, 6, 4), sparkMat);
      spark.position.copy(to);
      this.scene.add(spark);
      this.effects.push({ obj: spark, until: performance.now() + 220, mat: sparkMat });
    }
  }

  private cullEffects(): void {
    const now = performance.now();
    this.effects = this.effects.filter((e) => {
      const life = e.until - now;
      if (life <= 0) {
        this.scene.remove(e.obj);
        return false;
      }
      (e.mat as THREE.MeshBasicMaterial).opacity = Math.min(1, life / 120);
      return true;
    });
  }

  private lastFrameAt = performance.now();

  private loop = (): void => {
    requestAnimationFrame(this.loop);
    const now = performance.now();
    const dt = Math.min(0.1, (now - this.lastFrameAt) / 1000);
    this.lastFrameAt = now;
    this.fx.update(dt);
    this.emitDamageAmbience(now);
    this.cullEffects();
    const snap = this.interpolated();
    if (snap) this.renderWorld(snap);
    this.renderer.setRenderTarget(this.target);
    this.renderer.render(this.scene, this.camera);
    this.renderer.setRenderTarget(null);
    this.renderer.render(this.screenScene, this.screenCamera);
  };

  private renderWorld(snap: Snapshot): void {
    this.renderDroppedParts(snap);
    sfx.setListener(
      { x: this.camera.position.x, y: this.camera.position.y, z: this.camera.position.z },
      this.yaw,
    );
    const now = performance.now();
    const seen = new Set<string>();
    for (const m of snap.mechs) {
      seen.add(m.id);
      if (m.id === this.playerId && !this.onFoot) {
        // first-person: camera at core height, own mesh hidden
        const h = CORE_HEIGHT[(m.chassis as ChassisKind) ?? "biped"];
        this.camera.position.set(m.pos.x, m.pos.y + h + 0.4, m.pos.z);
        this.camera.rotation.order = "YXZ";
        this.camera.rotation.y = this.yaw + Math.PI; // three.js -z forward vs our +z
        this.camera.rotation.x = this.pitch;
        // speed-scaled FOV kick: hyper-bursts (and hard dashes) stretch the
        // view briefly, easing back to the 75deg base as speed bleeds off
        const hspeed = Math.hypot(m.vel.x, m.vel.z);
        const targetFov = 75 + Math.min(18, Math.max(0, (hspeed - 16) * 0.6));
        if (Math.abs(this.camera.fov - targetFov) > 0.01) {
          this.camera.fov += (targetFov - this.camera.fov) * 0.15;
          this.camera.updateProjectionMatrix();
        }
        this.renderHud(m);
        continue;
      }
      let r = this.remotes.get(m.id);
      if (!r) {
        r = new RemoteMech(this.scene, TINTS[this.remotes.size % TINTS.length]);
        this.remotes.set(m.id, r);
      }
      r.sync(m);
      r.group.position.set(m.pos.x, m.pos.y, m.pos.z);
      r.group.rotation.y = m.yaw;
      r.setShield(m.shielded);
      r.setOvershield((m.overshield_max ?? 0) > 0 && m.overshield > 0.3 * m.overshield_max);
      const camDist = this.camera.position.distanceTo(r.group.position);
      r.tick(m, camDist, now);
      // the duel tell: their charge whine, distance-scaled
      sfx.charge(m.id, m.alive ? m.charge : 0, distanceGain(camDist));
      if (m.shielded && !this.prevShielded.get(m.id)) sfx.aegis(m.pos);
      this.prevShielded.set(m.id, m.shielded);
      // a burnt-out enemy trickles smoke off its pack
      if (m.jet_locked && m.alive && Math.random() < 0.12) {
        const b = vesselBox("pack", m.chassis as ChassisKind);
        this.fx.smokePuff(new THREE.Vector3(m.pos.x + b.x, m.pos.y + b.y, m.pos.z + b.z), 0.25);
      }
    }
    for (const [id, r] of [...this.remotes]) {
      if (!seen.has(id)) {
        r.dispose();
        this.remotes.delete(id);
        sfx.charge(id, 0, 0);
        this.prevShielded.delete(id);
      }
    }
    // projectiles: reuse a small mesh pool
    while (this.projectileMeshes.length < snap.projectiles.length) {
      const mesh = new THREE.Mesh(
        new THREE.SphereGeometry(0.35, 6, 4),
        new THREE.MeshBasicMaterial({ color: 0xffdd66 }),
      );
      this.scene.add(mesh);
      this.projectileMeshes.push(mesh);
    }
    this.projectileMeshes.forEach((mesh, i) => {
      const p = snap.projectiles[i];
      mesh.visible = Boolean(p);
      if (p) mesh.position.set(p.pos.x, p.pos.y, p.pos.z);
    });
    this.renderPilots(snap);
  }

  /** On-foot pilots: tiny humanoids (the scale gag against 4u mechs). */
  private pilotMeshes = new Map<string, THREE.Group>();

  private renderPilots(snap: Snapshot): void {
    const seen = new Set<string>();
    for (const p of snap.pilots ?? []) {
      seen.add(p.player);
      if (p.player === this.playerId) {
        // first-person on foot: eye at +1.1, same yaw/pitch controls
        this.camera.position.set(p.pos.x, p.pos.y + 1.1, p.pos.z);
        this.camera.rotation.order = "YXZ";
        this.camera.rotation.y = this.yaw + Math.PI;
        this.camera.rotation.x = this.pitch;
        if (Math.abs(this.camera.fov - 75) > 0.01) {
          this.camera.fov += (75 - this.camera.fov) * 0.15;
          this.camera.updateProjectionMatrix();
        }
        this.renderFootHud(p);
        continue;
      }
      let g = this.pilotMeshes.get(p.player);
      if (!g) {
        g = makePilotFigure();
        this.scene.add(g);
        this.pilotMeshes.set(p.player, g);
      }
      g.position.set(p.pos.x, p.pos.y, p.pos.z);
      g.rotation.y = p.yaw;
    }
    for (const [id, g] of [...this.pilotMeshes]) {
      if (!seen.has(id)) {
        this.scene.remove(g);
        this.pilotMeshes.delete(id);
      }
    }
  }

  /** ON FOOT hud: survival instructions + a bearing hint to the nearest pad. */
  private renderFootHud(p: PilotView): void {
    let best: { d: number; dx: number; dz: number } | null = null;
    for (const [px, pz] of PADS) {
      const dx = px - p.pos.x;
      const dz = pz - p.pos.z;
      const d = Math.hypot(dx, dz);
      if (!best || d < best.d) best = { d, dx, dz };
    }
    const ns = best!.dz > 3 ? "N" : best!.dz < -3 ? "S" : "";
    const ew = best!.dx > 3 ? "E" : best!.dx < -3 ? "W" : "";
    const bearing = `${ns}${ew}` || "HERE";
    this.hud.innerHTML = `
      <div class="warn">ON FOOT — REACH A GARAGE PAD</div>
      <div class="meter"><span>PAD</span><small>${bearing} ${Math.round(best!.d)}u</small></div>
      <div class="parts"><div class="part"><span>pilot</span><span>fragile</span></div></div>`;
  }

  private renderHud(me: MechView): void {
    const arms = ["arm-l", "arm-r"];
    const weaponRow = this.myWeapons
      .map((w, i) => {
        if (!w) return "";
        const severed = this.mirror && !(arms[i] in this.mirror.body.vessels);
        const cls = [i === this.activeSlot ? "active" : "", severed ? "severed" : ""].join(" ");
        const ammo = me.ammo?.[i];
        const ammoTag = ammo === null || ammo === undefined ? "" : ` <small>${ammo}</small>`;
        return `<span class="weapon ${cls}">[${i + 1}] ${w}${ammoTag}</span>`;
      })
      .join("");
    const epct = me.energy_max > 0 ? (me.energy / me.energy_max) * 100 : 0;
    const ospct = (me.overshield_max ?? 0) > 0 ? (me.overshield / me.overshield_max) * 100 : 0;
    const osBar =
      (me.overshield_max ?? 0) > 0
        ? `<div class="meter"><span>OS</span><div class="bar"><div class="fill os" style="width:${ospct.toFixed(0)}%;background:#bfe4ff;box-shadow:0 0 6px #8fc9ff"></div></div>
        <small>${Math.round(me.overshield)}/${Math.round(me.overshield_max)}</small></div>`
        : "";
    // standing on a depot pad: promise the mechanic on the HUD, and tint
    // the EN meter row green while the pad works on you
    const onDepot =
      me.alive && DEPOTS.some(([dx, dz]) => (me.pos.x - dx) ** 2 + (me.pos.z - dz) ** 2 <= DEPOT_RADIUS ** 2);
    const depotNote = onDepot
      ? `<div class="depot" style="color:#5cff9b;text-shadow:0 0 8px #1c7a44">REPAIR DEPOT — hold position</div>`
      : "";
    const enTint = onDepot ? "filter:hue-rotate(90deg) saturate(1.4);" : "";
    const meters = `
      ${depotNote}
      ${osBar}
      <div class="meter" style="${enTint}"><span>EN</span><div class="bar"><div class="fill en ${me.jet_locked ? "locked" : ""}" style="width:${epct.toFixed(0)}%"></div></div>
        <small>${Math.round(me.energy)}/${Math.round(me.energy_max)}</small></div>
      ${me.charge > 0 ? `<div class="meter"><span>CHG</span><div class="bar"><div class="fill chg" style="width:${(me.charge * 100).toFixed(0)}%"></div></div></div>` : ""}
      ${me.shielded ? `<div class="shielded">AEGIS ACTIVE</div>` : ""}`;
    const parts = Object.entries(me.parts)
      .map(([v, hp]) => `<div class="part"><span>${v}</span><span>${hp}</span></div>`)
      .join("");
    const status = this.mirror
      ? statusLines(this.mirror.body, this.myChassis)
          .map((s) => `<div class="warn">${s}</div>`)
          .join("")
      : "";
    // hold-X progress hint while the eject timer runs
    const ejecting =
      this.ejectStart !== null && !this.onFoot
        ? `<div class="warn">EJECTING… ${Math.min(100, Math.round(((performance.now() - this.ejectStart) / EJECT_HOLD_MS) * 100))}%</div>`
        : "";
    this.hud.innerHTML = `${ejecting}${status}${meters}<div class="weapons">${weaponRow}</div><div class="parts">${parts}</div>`;
  }

  private onResize(): void {
    this.camera.aspect = window.innerWidth / window.innerHeight;
    this.camera.updateProjectionMatrix();
    this.renderer.setSize(window.innerWidth, window.innerHeight);
    this.target.setSize(Math.floor(window.innerWidth * PIXELATE), Math.floor(window.innerHeight * PIXELATE));
  }
}
