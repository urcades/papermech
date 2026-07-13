// Procedural sound: one lazily-created AudioContext, everything synthesized
// (oscillators + noise buffers + short envelopes, lowpassed for the PS1
// muffle). No assets. Spatialization is deliberately cheap: gain by
// 1/distance from the camera plus a simple stereo pan by horizontal angle.
// All methods are safe to call before the first user gesture (they no-op).

export type V3 = { x: number; y: number; z: number };

/** Distance falloff for world sounds: 1 up close, ~0 past ~70 u. */
export function distanceGain(dist: number): number {
  if (!Number.isFinite(dist) || dist < 0) return 0;
  return Math.min(1, 9 / (3 + dist));
}

/**
 * Cheap spatialization vs a listener at `pos` facing yaw (world forward is
 * (sin yaw, cos yaw) in xz — matches the game camera). Returns gain in
 * [0,1] and stereo pan in [-1,1] (positive = listener's right).
 */
export function spatialize(listener: V3, yaw: number, src: V3): { gain: number; pan: number } {
  const dx = src.x - listener.x;
  const dy = src.y - listener.y;
  const dz = src.z - listener.z;
  const dist = Math.hypot(dx, dy, dz);
  const gain = distanceGain(dist);
  const flat = Math.hypot(dx, dz);
  if (flat < 0.001) return { gain, pan: 0 };
  // screen-right = negation of the world right vector (see game.ts strafe)
  const rx = Math.cos(yaw);
  const rz = -Math.sin(yaw);
  const pan = Math.max(-1, Math.min(1, (dx * rx + dz * rz) / flat)) * 0.7;
  return { gain, pan };
}

type Loop = { osc?: OscillatorNode; src?: AudioBufferSourceNode; gain: GainNode; filt?: BiquadFilterNode };

const VOL_KEY = "papermech-snd";

export class Sfx {
  private ctx: AudioContext | null = null;
  private master: GainNode | null = null;
  private muffle: BiquadFilterNode | null = null;
  private noiseBuf: AudioBuffer | null = null;
  private brownBuf: AudioBuffer | null = null;
  private chargeLoops = new Map<string, Loop>();
  private jetLoop: Loop | null = null;
  private volume: number;

  private listenerPos: V3 = { x: 0, y: 0, z: 0 };
  private listenerYaw = 0;

  constructor() {
    const stored = typeof localStorage !== "undefined" ? localStorage.getItem(VOL_KEY) : null;
    const v = stored === null ? NaN : Number(stored);
    this.volume = Number.isFinite(v) ? Math.max(0, Math.min(1, v)) : 0.5;
  }

  getVolume(): number {
    return this.volume;
  }

  setVolume(v: number): void {
    this.volume = Math.max(0, Math.min(1, v));
    try {
      localStorage.setItem(VOL_KEY, String(this.volume));
    } catch {
      /* storage may be unavailable; volume still applies this session */
    }
    if (this.master && this.ctx) this.master.gain.setTargetAtTime(this.volume * 0.5, this.ctx.currentTime, 0.02);
  }

  /** Call on any user gesture (click / keydown); creates + resumes the ctx. */
  unlock(): void {
    if (!this.ctx) {
      const AC = (window as unknown as { AudioContext?: typeof AudioContext; webkitAudioContext?: typeof AudioContext })
        .AudioContext ?? (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
      if (!AC) return;
      this.ctx = new AC();
      this.master = this.ctx.createGain();
      this.master.gain.value = this.volume * 0.5; // master ~0.5 at full slider
      this.muffle = this.ctx.createBiquadFilter();
      this.muffle.type = "lowpass";
      this.muffle.frequency.value = 4200; // the period-correct muffle
      this.master.connect(this.muffle);
      this.muffle.connect(this.ctx.destination);
      // 1 s of white noise, reused by every noise voice
      const n = this.ctx.sampleRate;
      this.noiseBuf = this.ctx.createBuffer(1, n, n);
      const w = this.noiseBuf.getChannelData(0);
      for (let i = 0; i < n; i++) w[i] = Math.random() * 2 - 1;
      // brown noise for the jet rumble
      this.brownBuf = this.ctx.createBuffer(1, n, n);
      const b = this.brownBuf.getChannelData(0);
      let last = 0;
      for (let i = 0; i < n; i++) {
        last = (last + 0.02 * (Math.random() * 2 - 1)) / 1.02;
        b[i] = last * 3.5;
      }
    }
    if (this.ctx.state === "suspended") void this.ctx.resume();
  }

  setListener(pos: V3, yaw: number): void {
    this.listenerPos = pos;
    this.listenerYaw = yaw;
  }

  // ---- plumbing -----------------------------------------------------------

  /** Per-voice output: gain envelope -> optional pan -> master. */
  private out(gain: number, pan = 0): GainNode | null {
    if (!this.ctx || !this.master) return null;
    const g = this.ctx.createGain();
    g.gain.value = gain;
    if (pan !== 0 && typeof this.ctx.createStereoPanner === "function") {
      const p = this.ctx.createStereoPanner();
      p.pan.value = pan;
      g.connect(p);
      p.connect(this.master);
    } else {
      g.connect(this.master);
    }
    return g;
  }

  private spatial(at?: V3): { gain: number; pan: number } {
    if (!at) return { gain: 1, pan: 0 };
    return spatialize(this.listenerPos, this.listenerYaw, at);
  }

  /** Filtered noise burst with an exponential decay. */
  private noise(
    dur: number,
    gain: number,
    pan: number,
    filter: { type: BiquadFilterType; from: number; to?: number; q?: number },
  ): void {
    if (!this.ctx || !this.noiseBuf) return;
    const dest = this.out(gain, pan);
    if (!dest) return;
    const t = this.ctx.currentTime;
    const src = this.ctx.createBufferSource();
    src.buffer = this.noiseBuf;
    src.loop = true;
    const f = this.ctx.createBiquadFilter();
    f.type = filter.type;
    f.frequency.setValueAtTime(filter.from, t);
    if (filter.to !== undefined) f.frequency.exponentialRampToValueAtTime(Math.max(20, filter.to), t + dur);
    if (filter.q !== undefined) f.Q.value = filter.q;
    src.connect(f);
    f.connect(dest);
    dest.gain.setValueAtTime(gain, t);
    dest.gain.exponentialRampToValueAtTime(0.001, t + dur);
    src.start(t);
    src.stop(t + dur + 0.02);
  }

  /** Oscillator sweep with an exponential decay envelope. */
  private tone(
    type: OscillatorType,
    from: number,
    to: number,
    dur: number,
    gain: number,
    pan = 0,
  ): void {
    if (!this.ctx) return;
    const dest = this.out(gain, pan);
    if (!dest) return;
    const t = this.ctx.currentTime;
    const o = this.ctx.createOscillator();
    o.type = type;
    o.frequency.setValueAtTime(Math.max(20, from), t);
    o.frequency.exponentialRampToValueAtTime(Math.max(20, to), t + dur);
    o.connect(dest);
    dest.gain.setValueAtTime(gain, t);
    dest.gain.exponentialRampToValueAtTime(0.001, t + dur);
    o.start(t);
    o.stop(t + dur + 0.02);
  }

  // ---- one-shots -----------------------------------------------------------

  /** Ballistic report. weapon hints the voice; falls back to a generic tick. */
  shot(weapon: string | null, at?: V3): void {
    const s = this.spatial(at);
    if (s.gain < 0.02) return;
    switch (weapon) {
      case "cannon":
        this.tone("sine", 110, 38, 0.28, 0.8 * s.gain, s.pan);
        this.noise(0.16, 0.5 * s.gain, s.pan, { type: "lowpass", from: 2400, to: 300 });
        break;
      case "smg":
        this.noise(0.035, 0.3 * s.gain, s.pan, { type: "bandpass", from: 3200, q: 1.2 });
        break;
      case "burst":
      case "mg":
      default:
        this.noise(0.05, 0.38 * s.gain, s.pan, { type: "bandpass", from: 1900, q: 1.0 });
        this.tone("square", 240, 120, 0.04, 0.1 * s.gain, s.pan);
        break;
    }
  }

  rocketLaunch(at?: V3): void {
    const s = this.spatial(at);
    if (s.gain < 0.02) return;
    this.noise(0.45, 0.45 * s.gain, s.pan, { type: "lowpass", from: 320, to: 1600, q: 1.4 });
  }

  /** Boom. size ~1 part, ~2 rocket, ~3 kill. */
  explosion(at: V3 | undefined, size: number): void {
    const s = this.spatial(at);
    if (s.gain < 0.02) return;
    const big = Math.min(3, size);
    this.tone("sine", 90 + 20 * big, 30, 0.35 + 0.18 * big, 0.75 * s.gain, s.pan);
    this.noise(0.4 + 0.25 * big, 0.55 * s.gain, s.pan, { type: "lowpass", from: 1400 + 400 * big, to: 120 });
  }

  /** Death: crunch + long boom, on top of the kill explosion site. */
  death(at?: V3): void {
    const s = this.spatial(at);
    if (s.gain < 0.02) return;
    this.noise(0.12, 0.6 * s.gain, s.pan, { type: "bandpass", from: 700, q: 0.7 });
    this.tone("sine", 70, 24, 1.1, 0.7 * s.gain, s.pan);
    this.noise(1.2, 0.4 * s.gain, s.pan, { type: "lowpass", from: 900, to: 60 });
  }

  laserFire(at?: V3): void {
    const s = this.spatial(at);
    if (s.gain < 0.02) return;
    this.tone("sawtooth", 1600, 180, 0.3, 0.35 * s.gain, s.pan);
    this.tone("sine", 2200, 300, 0.22, 0.18 * s.gain, s.pan);
  }

  bladeSwing(at?: V3): void {
    const s = this.spatial(at);
    if (s.gain < 0.02) return;
    this.noise(0.14, 0.35 * s.gain, s.pan, { type: "bandpass", from: 500, to: 2600, q: 2.5 });
  }

  aegis(at?: V3): void {
    const s = this.spatial(at);
    if (s.gain < 0.02) return;
    for (const [i, f] of [220, 277, 330].entries()) {
      this.tone("sine", f, f * 1.5, 0.5 + i * 0.08, 0.12 * s.gain, s.pan);
    }
  }

  jump(): void {
    this.tone("sine", 130, 55, 0.13, 0.3);
  }

  /** Landing thud; impact ~ fall speed (u/s). Silent below a soft floor. */
  land(impact: number): void {
    const k = Math.min(1, Math.max(0, (impact - 4) / 22));
    if (k <= 0) return;
    this.tone("sine", 90, 32, 0.12 + 0.2 * k, 0.25 + 0.55 * k);
    if (k > 0.35) this.noise(0.15, 0.3 * k, 0, { type: "lowpass", from: 800, to: 100 });
  }

  pickup(): void {
    this.tone("square", 660, 990, 0.05, 0.14);
    this.tone("square", 990, 1480, 0.07, 0.12);
  }

  /** Depot repair blip: a soft rising two-note chime, gentler than pickup. */
  repair(): void {
    this.tone("sine", 520, 780, 0.09, 0.09);
    this.tone("sine", 780, 1040, 0.12, 0.07);
  }

  uiTick(): void {
    this.noise(0.018, 0.06, 0, { type: "bandpass", from: 2600, q: 1.5 });
  }

  // ---- loops ---------------------------------------------------------------

  /**
   * Laser-charge whine keyed by mech id ("self" for the local pilot).
   * level 0 stops the loop; the pitch rises with charge, gainScale carries
   * the distance falloff for remote mechs.
   */
  charge(id: string, level: number, gainScale: number): void {
    const existing = this.chargeLoops.get(id);
    if (level <= 0 || gainScale <= 0.02) {
      if (existing) {
        this.stopLoop(existing);
        this.chargeLoops.delete(id);
      }
      return;
    }
    if (!this.ctx || !this.master) return;
    const t = this.ctx.currentTime;
    const freq = 220 + 1300 * level * level;
    const g = 0.07 * gainScale * (0.35 + 0.65 * level);
    if (existing) {
      existing.osc!.frequency.setTargetAtTime(freq, t, 0.04);
      existing.gain.gain.setTargetAtTime(g, t, 0.05);
      return;
    }
    const dest = this.out(0.0001);
    if (!dest) return;
    const o = this.ctx.createOscillator();
    o.type = "sine";
    o.frequency.value = freq;
    o.connect(dest);
    dest.gain.setTargetAtTime(g, t, 0.05);
    o.start();
    this.chargeLoops.set(id, { osc: o, gain: dest });
  }

  /** Own thruster rumble; gain follows `level` (0 stops). */
  jets(level: number): void {
    if (level <= 0.01) {
      if (this.jetLoop) {
        this.stopLoop(this.jetLoop);
        this.jetLoop = null;
      }
      return;
    }
    if (!this.ctx || !this.brownBuf) return;
    const t = this.ctx.currentTime;
    const g = 0.35 * Math.min(1, level);
    if (this.jetLoop) {
      this.jetLoop.gain.gain.setTargetAtTime(g, t, 0.08);
      return;
    }
    const dest = this.out(0.0001);
    if (!dest) return;
    const src = this.ctx.createBufferSource();
    src.buffer = this.brownBuf;
    src.loop = true;
    const f = this.ctx.createBiquadFilter();
    f.type = "lowpass";
    f.frequency.value = 420;
    src.connect(f);
    f.connect(dest);
    dest.gain.setTargetAtTime(g, t, 0.08);
    src.start();
    this.jetLoop = { src, gain: dest, filt: f };
  }

  private stopLoop(l: Loop): void {
    if (!this.ctx) return;
    const t = this.ctx.currentTime;
    l.gain.gain.setTargetAtTime(0.0001, t, 0.04);
    const stopAt = t + 0.25;
    try {
      l.osc?.stop(stopAt);
      l.src?.stop(stopAt);
    } catch {
      /* already stopped */
    }
  }
}

/** The one game-wide instance; import and call, never construct another. */
export const sfx = new Sfx();
