// Persistent arena bot with varied loadouts, reconnection, and smarter combat.

const CORE_H = { biped: 3.0, quad: 2.5, tracked: 2.0 };
const WEAPONS = ["mg", "smg", "cannon", "rocket", "blade", "laser"];
const CHASSIS = ["biped", "quad", "tracked"];

let currentName = null;
let currentChassis = null;
let currentWeapons = [null, null];
let ws = null;
let myId = null;
let seq = 0;
let latest = null;
let alive = false;
let lastRespawn = 0;
let nextJetTime = Date.now() + 6000 + Math.random() * 3000;
let nextDashTime = Date.now() + 5000 + Math.random() * 2000;
let nextJumpTime = Date.now() + 8000 + Math.random() * 3000;
let nextStrafeFlipTime = Date.now() + 3000;
let currentStrafe = 0.8;
let laserFiringStart = null;
const LASER_FIRE_DURATION = 1200;
let retreating = false;
let lastSalvageTry = 0;

function log(msg) {
  console.log(`[${new Date().toISOString()}] ${msg}`);
}

function getRandomWeapon() {
  return WEAPONS[Math.floor(Math.random() * WEAPONS.length)];
}

function getRandomChassis() {
  return CHASSIS[Math.floor(Math.random() * CHASSIS.length)];
}

function buildBody(chassis, weapon1, weapon2, includeHeadPack = false) {
  const body = {
    root: "core",
    vessels: {
      core: {
        ports: {
          left: { vessel: "arm-l", side: "right" },
          bottom: { vessel: "hips", side: "top" },
        },
        contains: [
          {
            kind: "crew", type: "pilot", id: "pilot",
            body: {
              root: "pilot",
              vessels: {
                pilot: { ports: { top: { vessel: "life-support", side: "bottom" } } },
                "life-support": { ports: { bottom: { vessel: "pilot", side: "top" } } },
              },
            },
          },
        ],
      },
      "arm-l": {
        ports: { right: { vessel: "core", side: "left" } },
        contains: [{ kind: "weapon", type: weapon1, id: "w1" }],
      },
      hips: {
        ports: {
          top: { vessel: "core", side: "bottom" },
          left: { vessel: "leg-l", side: "right" },
          right: { vessel: "leg-r", side: "left" },
        },
      },
      "leg-l": { ports: { right: { vessel: "hips", side: "left" } } },
      "leg-r": { ports: { left: { vessel: "hips", side: "right" } } },
    },
  };

  if (weapon2) {
    body.vessels["arm-r"] = {
      ports: { left: { vessel: "core", side: "right" } },
      contains: [{ kind: "weapon", type: weapon2, id: "w2" }],
    };
    body.vessels.core.ports.right = { vessel: "arm-r", side: "left" };
  }

  if (includeHeadPack) {
    body.vessels.head = {
      ports: { bottom: { vessel: "core", side: "top" } },
    };
    body.vessels.pack = {
      ports: { right: { vessel: "head", side: "left" } },
    };
    body.vessels.core.ports.top = { vessel: "head", side: "bottom" };
    body.vessels.head.ports.left = { vessel: "pack", side: "right" };
  }

  return body;
}

function selectRandomLoadout() {
  currentChassis = getRandomChassis();
  currentWeapons = [getRandomWeapon(), Math.random() > 0.4 ? getRandomWeapon() : null];
  currentName = `sparring-${currentChassis}`;
}

function connectWebSocket() {
  const port = process.env.MECH_PORT ?? "3210";
  ws = new WebSocket(`ws://localhost:${port}/ws`);

  ws.onopen = () => {
    selectRandomLoadout();
    log(`Connecting with loadout: ${currentName}, weapons: ${currentWeapons.join(",")}`);
    const body = buildBody(currentChassis, currentWeapons[0], currentWeapons[1], true);
    ws.send(JSON.stringify({ type: "join", name: currentName, body }));
  };

  ws.onmessage = (e) => {
    const m = JSON.parse(e.data);

    if (m.type === "welcome") {
      myId = m.player_id;
      alive = true;
      laserFiringStart = null;
      log(`Joined as ${currentName} (ID: ${myId})`);
    }

    if (m.type === "reject") {
      log(`Join rejected: ${m.reason}`);
      // Retry without head/pack if rejected
      if (m.reason && m.reason.includes("head|pack")) {
        const body = buildBody(currentChassis, currentWeapons[0], currentWeapons[1], false);
        ws.send(JSON.stringify({ type: "join", name: currentName, body }));
      }
    }

    if (m.type === "snapshot") {
      latest = m;
    }

    if (m.type === "event") {
      for (const f of m.facts) {
        if (f.kill && f.kill.killer === myId) {
          log(`Killed ${f.kill.victim}`);
        }
        if (f.kill && f.kill.victim === myId) {
          log(`Died (killed by ${f.kill.killer})`);
          alive = false;
          laserFiringStart = null;
        }
      }
    }
  };

  ws.onerror = (err) => {
    log(`WebSocket error: ${err.message}`);
    alive = false;
  };

  ws.onclose = () => {
    log("WebSocket closed, reconnecting in 3s...");
    myId = null;
    alive = false;
    laserFiringStart = null;
    setTimeout(connectWebSocket, 3000);
  };
}

const wrap = (a) => Math.atan2(Math.sin(a), Math.cos(a));

function computeInput() {
  if (!myId || !latest) return null;

  const me = latest.mechs.find((m) => m.id === myId);
  if (!me) return null;

  if (!me.alive) {
    if (Date.now() - lastRespawn > 2000) {
      lastRespawn = Date.now();
      selectRandomLoadout();
      const body = buildBody(currentChassis, currentWeapons[0], currentWeapons[1], true);
      ws.send(JSON.stringify({ type: "respawn", body }));
      log(`Respawned as ${currentName} with new loadout`);
      alive = true;
    }
    return null;
  }

  const targets = latest.mechs.filter((m) => m.id !== myId && m.alive);
  if (targets.length === 0) return null;

  let best = targets[0],
    bd = Infinity;
  for (const t of targets) {
    const d = Math.hypot(t.pos.x - me.pos.x, t.pos.z - me.pos.z);
    if (d < bd) {
      bd = d;
      best = t;
    }
  }

  // --- self-preservation: low core -> disengage, run, and jet away ---
  const coreHp = me.parts?.core ?? 300;
  if (coreHp < 90) retreating = true;
  if (retreating && (bd > 40 || coreHp >= 90)) retreating = false; // re-engage at range

  // --- salvage instinct: grab anything lying within reach (1 try/s) ---
  if (Date.now() - lastSalvageTry > 1000) {
    for (const p of latest.parts ?? []) {
      const pd = Math.max(Math.abs(p.pos.x - me.pos.x), Math.abs(p.pos.z - me.pos.z));
      if (pd > 4.2) continue;
      lastSalvageTry = Date.now();
      const target =
        p.kind === "plate" ? "core"
        : p.kind === "ammo" ? "use"
        : p.kind === "battery" ? "core"
        : !me.parts["arm-r"] ? "arm-r"
        : !me.parts["arm-l"] ? "arm-l"
        : null;
      if (target) {
        ws.send(JSON.stringify({ type: "salvage", part_id: p.id, target }));
        log(`Salvage attempt: ${p.kind} -> ${target}`);
      }
      break;
    }
  }

  const dx = best.pos.x - me.pos.x,
    dz = best.pos.z - me.pos.z;
  const desired = Math.atan2(retreating ? -dx : dx, retreating ? -dz : dz);
  const dyaw = wrap(desired - me.yaw);
  const eyeY = CORE_H[me.chassis] ?? 3;
  const targetY = CORE_H[best.chassis] ?? 3;
  const pitch = Math.atan2(targetY - eyeY, bd);

  let throttle = 0;
  let strafe = currentStrafe;
  let turn = Math.max(-0.4, Math.min(0.4, dyaw));

  // Check if we should flip strafe direction
  if (Date.now() > nextStrafeFlipTime) {
    currentStrafe *= -1;
    nextStrafeFlipTime = Date.now() + 3000;
  }

  // Throttle toward target until ~20u away; flee at full tilt when hurt
  if (retreating) {
    throttle = 1;
    strafe = currentStrafe * 0.4; // weave while fleeing
  } else if (bd > 25) {
    throttle = 1;
  } else if (bd > 10) {
    throttle = 0.5;
  }

  // Fire when facing target (never while fleeing, and only with living arms)
  const aligned = Math.abs(dyaw) < 0.08 && !retreating;
  const fireSlot0 = aligned && !!me.parts["arm-l"];
  let fireSlot1 = aligned && !!currentWeapons[1] && !!me.parts["arm-r"];

  // Laser handling: hold fire for ~1.2s then release
  if (currentWeapons[0] === "laser" || currentWeapons[1] === "laser") {
    if (fireSlot0 && currentWeapons[0] === "laser") {
      if (!laserFiringStart) {
        laserFiringStart = Date.now();
      }
      if (Date.now() - laserFiringStart < LASER_FIRE_DURATION) {
        // Keep firing
      } else {
        laserFiringStart = null; // Release and restart on next alignment
      }
    } else {
      laserFiringStart = null;
    }
  }

  let dash = false;
  let jet = false;
  let jump = false;

  // Dash periodically on approach
  if (bd > 15 && Date.now() > nextDashTime) {
    dash = true;
    nextDashTime = Date.now() + 5000 + Math.random() * 2000;
  }

  // Jet-hop periodically; jet hard and often when fleeing
  if (Date.now() > nextJetTime) {
    jet = true;
    nextJetTime = Date.now() + (retreating ? 2500 : 6000 + Math.random() * 3000);
  }
  if (retreating && (me.energy ?? 100) > 40 && Date.now() > nextDashTime - 3000) {
    dash = true; // burn the dash to open distance
  }

  // Jump occasionally
  if (Date.now() > nextJumpTime) {
    jump = true;
    nextJumpTime = Date.now() + 8000 + Math.random() * 3000;
  }

  return {
    type: "input",
    seq: ++seq,
    throttle,
    strafe,
    turn,
    pitch,
    dash,
    fire: [fireSlot0, fireSlot1],
    jet,
    jump,
  };
}

// Main loop: 20Hz decision making
setInterval(() => {
  if (!ws || ws.readyState !== WebSocket.OPEN) return;
  const input = computeInput();
  if (input) ws.send(JSON.stringify(input));
}, 50);

// Initial connect
connectWebSocket();

// Keep process alive
process.on("SIGINT", () => {
  log("Shutting down gracefully");
  if (ws) ws.close();
  process.exit(0);
});
