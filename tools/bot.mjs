// Headless papermech bot: aims at the nearest mech, closes distance, fires.
const name = process.argv[2] ?? "bot";
const weapon = process.argv[3] ?? "cannon";
const CORE_H = { biped: 3.0, quad: 2.5, tracked: 2.0 };

const body = {
  root: "core",
  vessels: {
    core: {
      ports: {
        left: { vessel: "arm-l", side: "right" },
        bottom: { vessel: "hips", side: "top" },
      },
    },
    "arm-l": { ports: { right: { vessel: "core", side: "left" } }, contains: [{ kind: "weapon", type: weapon, id: "w1" }] },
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

const ws = new WebSocket("ws://localhost:" + (process.env.MECH_PORT ?? "3000") + "/ws");
let myId = null;
let seq = 0;
let latest = null;

ws.onopen = () => ws.send(JSON.stringify({ type: "join", name, body }));
ws.onmessage = (e) => {
  const m = JSON.parse(e.data);
  if (m.type === "welcome") { myId = m.player_id; console.log(name, "is", myId); }
  if (m.type === "reject") { console.log(name, "rejected:", m.reason); }
  if (m.type === "snapshot") latest = m;
  if (m.type === "gamestate") {
    const s = m.scoreboard.map((r) => `${r.player}:${r.kills}k/${r.deaths}d/${r.damage_dealt}dmg/${r.parts_lost}pl`).join(" ");
    if (m.kill_feed.length) console.log("GS", s);
  }
  if (m.type === "event") {
    for (const f of m.facts) {
      if (f.part_destroyed) console.log("PART OFF:", f.part_destroyed.victim, f.part_destroyed.vessel);
      if (f.kill) console.log("KILL:", f.kill.killer, "->", f.kill.victim);
    }
  }
};

const wrap = (a) => Math.atan2(Math.sin(a), Math.cos(a));

setInterval(() => {
  if (!myId || !latest) return;
  const me = latest.mechs.find((m) => m.id === myId);
  if (!me) return;
  if (!me.alive) { ws.send(JSON.stringify({ type: "respawn", body })); return; }
  const targets = latest.mechs.filter((m) => m.id !== myId && m.alive);
  if (targets.length === 0) return;
  let best = targets[0], bd = Infinity;
  for (const t of targets) {
    const d = Math.hypot(t.pos.x - me.pos.x, t.pos.z - me.pos.z);
    if (d < bd) { bd = d; best = t; }
  }
  const dx = best.pos.x - me.pos.x, dz = best.pos.z - me.pos.z;
  const desired = Math.atan2(dx, dz);
  const dyaw = wrap(desired - me.yaw);
  const eyeY = CORE_H[me.chassis] ?? 3;
  const targetY = CORE_H[best.chassis] ?? 3;
  const pitch = Math.atan2(targetY - eyeY, bd);
  ws.send(JSON.stringify({
    type: "input", seq: ++seq,
    throttle: bd > 25 ? 1 : 0,
    strafe: Math.sin(Date.now() / 900) * 0.7,
    turn: Math.max(-0.4, Math.min(0.4, dyaw)),
    pitch,
    dash: false,
    fire: [Math.abs(dyaw) < 0.06, false],
  }));
}, 60);

setTimeout(() => process.exit(0), 45000);
