// Thin websocket glue. Reconnects are the caller's problem (rejoin via garage).

import type { Body } from "paperdoll";

import { decodeServerMsg, encodeEject, encodeInput, encodeJoin, encodeRespawn, encodeSalvage, encodeSensor, type InputState, type ServerMsg } from "./protocol";

export class Net {
  private ws: WebSocket;
  private seq = 0;
  onMessage: (msg: ServerMsg) => void = () => {};
  onClose: () => void = () => {};

  constructor(url: string) {
    this.ws = new WebSocket(url);
    this.ws.onmessage = (e) => this.onMessage(decodeServerMsg(e.data as string));
    this.ws.onclose = () => this.onClose();
  }

  get open(): boolean {
    return this.ws.readyState === WebSocket.OPEN;
  }

  join(name: string, body: Body): void {
    if (this.open) this.ws.send(encodeJoin(name, body));
  }

  respawn(body: Body): void {
    if (this.open) this.ws.send(encodeRespawn(body));
  }

  sendInput(input: InputState): void {
    if (this.open) this.ws.send(encodeInput(++this.seq, input));
  }

  salvage(partId: number, target: string): void {
    if (this.open) this.ws.send(encodeSalvage(partId, target));
  }

  eject(): void {
    if (this.open) this.ws.send(encodeEject());
  }

  sensor(query: string): void {
    if (this.open) this.ws.send(encodeSensor(query));
  }
}
