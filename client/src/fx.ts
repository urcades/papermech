// Cosmetic particle effects: explosions, smoke, electric crackle, bullet
// casings, and impact marks. Everything here is client-local eye candy —
// randomness is fine (the no-RNG rule guards the sim, not sparks) and no
// state ever flows back into gameplay.

import * as THREE from "three";

type Particle = {
  obj: THREE.Object3D;
  mat: THREE.Material & { opacity: number; transparent?: boolean };
  until: number;
  ttl: number;
  vel?: THREE.Vector3;
  grav?: number;
  spin?: THREE.Vector3;
  fade?: boolean;
};

const MAX_PARTICLES = 450;
const MAX_MARKS = 70;

export class Fx {
  private particles: Particle[] = [];
  private marks: THREE.Mesh[] = [];
  private geoBox = new THREE.BoxGeometry(1, 1, 1);

  constructor(private scene: THREE.Scene) {}

  private push(p: Particle): void {
    if (this.particles.length >= MAX_PARTICLES) {
      const oldest = this.particles.shift()!;
      this.scene.remove(oldest.obj);
    }
    this.scene.add(p.obj);
    this.particles.push(p);
  }

  private spawnBox(
    pos: THREE.Vector3,
    size: number,
    color: number,
    ttl: number,
    opts: Partial<Particle> & { basic?: boolean } = {},
  ): void {
    const mat = opts.basic
      ? new THREE.MeshBasicMaterial({ color, transparent: true, opacity: 1 })
      : new THREE.MeshLambertMaterial({ color, flatShading: true, transparent: true, opacity: 1 });
    const m = new THREE.Mesh(this.geoBox, mat);
    m.scale.setScalar(size);
    m.position.copy(pos);
    m.rotation.set(Math.random() * 3, Math.random() * 3, Math.random() * 3);
    this.push({ obj: m, mat, until: performance.now() + ttl, ttl, fade: true, ...opts });
  }

  /** Advance all particles; call once per frame. */
  update(dt: number): void {
    const now = performance.now();
    this.particles = this.particles.filter((p) => {
      const life = p.until - now;
      if (life <= 0) {
        this.scene.remove(p.obj);
        return false;
      }
      if (p.vel) {
        p.obj.position.addScaledVector(p.vel, dt);
        if (p.grav) p.vel.y -= p.grav * dt;
      }
      if (p.spin) {
        p.obj.rotation.x += p.spin.x * dt;
        p.obj.rotation.y += p.spin.y * dt;
        p.obj.rotation.z += p.spin.z * dt;
      }
      if (p.fade) p.mat.opacity = Math.min(1, (life / p.ttl) * 1.4);
      return true;
    });
  }

  /** Fireball + debris + lingering smoke. size ~1 part, ~2 rocket, ~3 kill. */
  explosion(at: THREE.Vector3, size: number): void {
    // flash
    this.spawnBox(at, 0.9 * size, 0xffee99, 130, { basic: true });
    // fireball chunks
    const n = Math.round(6 * size);
    for (let i = 0; i < n; i++) {
      const dir = new THREE.Vector3(Math.random() - 0.5, Math.random() * 0.9, Math.random() - 0.5)
        .normalize()
        .multiplyScalar(4 + Math.random() * 5 * size);
      this.spawnBox(at, 0.18 + Math.random() * 0.25 * size, i % 3 ? 0xff8833 : 0xffcc44, 450 + Math.random() * 300, {
        basic: true,
        vel: dir,
        grav: 9,
        spin: new THREE.Vector3(6, 8, 4),
      });
    }
    // smoke column
    for (let i = 0; i < Math.round(4 * size); i++) {
      this.smokePuff(at.clone().add(new THREE.Vector3((Math.random() - 0.5) * size, Math.random() * 0.5, (Math.random() - 0.5) * size)), 0.5 * size);
    }
  }

  /** Depot repair: a soft green sparkle rising off the hull. */
  repairSparkle(at: THREE.Vector3, size = 1): void {
    for (let i = 0; i < Math.round(8 * size); i++) {
      const jitter = new THREE.Vector3((Math.random() - 0.5) * 1.6, Math.random() * 1.2, (Math.random() - 0.5) * 1.6);
      this.spawnBox(at.clone().add(jitter), 0.1 + Math.random() * 0.14, i % 3 ? 0x5cff9b : 0xc8ffe0, 600 + Math.random() * 400, {
        basic: true,
        vel: new THREE.Vector3((Math.random() - 0.5) * 0.6, 1.6 + Math.random() * 1.2, (Math.random() - 0.5) * 0.6),
        spin: new THREE.Vector3(3, 4, 2),
      });
    }
  }

  smokePuff(at: THREE.Vector3, size = 0.4): void {
    this.spawnBox(at, size + Math.random() * 0.3, 0x2b2530, 1400 + Math.random() * 800, {
      vel: new THREE.Vector3((Math.random() - 0.5) * 0.7, 1.1 + Math.random() * 0.8, (Math.random() - 0.5) * 0.7),
      spin: new THREE.Vector3(0.4, 0.6, 0.3),
    });
  }

  /**
   * A collapsing terrain voxel: a masonry-colored box falls under gravity
   * for ~0.7s, then a smoke puff marks the ground impact.
   */
  debrisFall(at: THREE.Vector3, size = 1.4): void {
    this.spawnBox(at, size, 0x5a4f68, 700, {
      basic: false,
      vel: new THREE.Vector3((Math.random() - 0.5) * 1.2, -1.5, (Math.random() - 0.5) * 1.2),
      grav: 34,
      spin: new THREE.Vector3(2 + Math.random() * 2, 3, 1.5),
    });
    const ground = new THREE.Vector3(at.x, 0.5, at.z);
    setTimeout(() => this.smokePuff(ground, 0.7), 700);
  }

  /** Cyan arcs snapping off a badly damaged vessel. */
  crackle(at: THREE.Vector3): void {
    for (let i = 0; i < 3; i++) {
      const mat = new THREE.MeshBasicMaterial({ color: 0x88eeff, transparent: true, opacity: 1 });
      const arc = new THREE.Mesh(this.geoBox, mat);
      arc.scale.set(0.045, 0.045, 0.5 + Math.random() * 0.5);
      arc.position.copy(at).add(new THREE.Vector3((Math.random() - 0.5) * 0.8, (Math.random() - 0.5) * 0.8, (Math.random() - 0.5) * 0.8));
      arc.rotation.set(Math.random() * 3, Math.random() * 3, Math.random() * 3);
      this.push({ obj: arc, mat, until: performance.now() + 90 + Math.random() * 70, ttl: 140, fade: true });
    }
  }

  /** Fuel dripping from a holed tank: small dark-green boxes falling out. */
  drip(at: THREE.Vector3): void {
    this.spawnBox(at, 0.09 + Math.random() * 0.05, 0x2a4a2a, 900 + Math.random() * 400, {
      vel: new THREE.Vector3((Math.random() - 0.5) * 0.6, -0.4, (Math.random() - 0.5) * 0.6),
      grav: 10,
      spin: new THREE.Vector3(2, 3, 2),
    });
  }

  /** A spent casing kicked out of a muzzle; bounces on nobody, just falls. */
  casing(muzzle: THREE.Vector3): void {
    const mat = new THREE.MeshLambertMaterial({ color: 0xccaa44, flatShading: true, transparent: true, opacity: 1 });
    const c = new THREE.Mesh(this.geoBox, mat);
    c.scale.set(0.05, 0.05, 0.12);
    c.position.copy(muzzle);
    this.push({
      obj: c,
      mat,
      until: performance.now() + 1100,
      ttl: 1100,
      fade: true,
      vel: new THREE.Vector3((Math.random() - 0.5) * 3, 2.5 + Math.random() * 1.5, (Math.random() - 0.5) * 3),
      grav: 14,
      spin: new THREE.Vector3(12, 9, 7),
    });
  }

  /** Persistent scorch mark where a shot landed (buildings, floor, mechs-at-rest). */
  impactMark(at: THREE.Vector3, laser: boolean): void {
    const mat = new THREE.MeshBasicMaterial({
      color: laser ? 0x140a08 : 0x1a151f,
      transparent: true,
      opacity: 0.85,
    });
    const mark = new THREE.Mesh(this.geoBox, mat);
    const s = laser ? 0.7 : 0.45;
    mark.scale.set(s, s, s * 0.5);
    mark.position.copy(at);
    mark.rotation.set(Math.random() * 3, Math.random() * 3, Math.random() * 3);
    this.marks.push(mark);
    if (this.marks.length > MAX_MARKS) {
      const oldest = this.marks.shift()!;
      this.scene.remove(oldest);
    }
    // marks slow-fade over 25s via the particle pool
    this.push({ obj: mark, mat, until: performance.now() + 25000, ttl: 25000, fade: true });
    // a brief hot ember at the point of impact makes the pock readable
    this.spawnBox(at, laser ? 0.35 : 0.16, 0xff9944, 350, { basic: true });
  }
}
