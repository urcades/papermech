// A tiny standalone three.js viewport that shows the current garage build
// spinning on a turntable. The mesh is compiled from the same paperdoll body
// that will be deployed — the preview IS the mech, not an illustration.

import * as THREE from "three";
import type { Body } from "paperdoll";

import type { ChassisKind } from "./mech";
import { compileMesh } from "./mesh";

export class MechPreview {
  readonly canvas: HTMLCanvasElement;
  private renderer: THREE.WebGLRenderer;
  private scene = new THREE.Scene();
  private camera = new THREE.PerspectiveCamera(40, 4 / 3, 0.1, 100);
  private turntable = new THREE.Group();

  constructor() {
    this.renderer = new THREE.WebGLRenderer({ antialias: false, alpha: true });
    this.renderer.setSize(320, 240);
    this.canvas = this.renderer.domElement;
    this.canvas.style.imageRendering = "pixelated";

    const sun = new THREE.DirectionalLight(0xfff2dd, 3.0);
    sun.position.set(4, 8, 6);
    this.scene.add(sun, new THREE.AmbientLight(0x9988bb, 2.0));
    this.scene.add(this.turntable);

    const plinth = new THREE.Mesh(
      new THREE.CylinderGeometry(3.4, 3.8, 0.4, 10),
      new THREE.MeshLambertMaterial({ color: 0x3a3142, flatShading: true }),
    );
    plinth.position.y = -0.2;
    this.turntable.add(plinth);

    this.camera.position.set(0, 4.6, 11.5);
    this.camera.lookAt(0, 2.4, 0);
    this.spin();
  }

  setBody(body: Body, chassis: ChassisKind): void {
    for (const child of [...this.turntable.children]) {
      if (child.name === "mech") this.turntable.remove(child);
    }
    const mesh = compileMesh(body, chassis, 0xff8844);
    mesh.name = "mech";
    this.turntable.add(mesh);
  }

  private spin = (): void => {
    requestAnimationFrame(this.spin);
    if (!this.canvas.isConnected) return; // garage hidden: skip the render, keep the loop
    this.turntable.rotation.y += 0.012;
    this.renderer.render(this.scene, this.camera);
  };
}
