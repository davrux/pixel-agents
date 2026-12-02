/**
 * A recording tap over the two things the Colyseus SDK talks through: `fetch` (matchmaking) and the
 * global `WebSocket` (frames). Installed BEFORE the SDK is imported, because the SDK's WebSocket
 * transport captures `globalThis.WebSocket` at module load.
 *
 * The tap is passive: it never alters a byte, it only copies it.
 */
import { REDACTED, redactBody, redactHeaders, redactUrl, requireVia } from './env.mts';

const { unpack } = requireVia('@colyseus/sdk', 'msgpackr');

export type Frame = {
  i: number;
  socket: number;
  tMs: number;
  dir: 's2c' | 'c2s';
  code: number;
  codeName: string;
  modifier: number;
  len: number;
  b64: string;
  decoded?: unknown;
  note?: string;
};
export type SocketLog = { id: number; url: string; openedAtMs: number; closed?: { code: number; reason: string; tMs: number }; error?: string };
export type HttpLog = {
  method: string;
  url: string;
  requestHeaders: Record<string, string>;
  requestBody: unknown;
  status: number;
  responseHeaders: Record<string, string>;
  responseBody: unknown;
  tMs: number;
};

const CODE_NAMES: Record<number, string> = {
  10: 'JOIN_ROOM', 11: 'ERROR', 12: 'LEAVE_ROOM', 13: 'ROOM_DATA', 14: 'ROOM_STATE', 15: 'ROOM_STATE_PATCH',
  16: 'ROOM_DATA_SCHEMA', 17: 'ROOM_DATA_BYTES', 18: 'PING', 19: 'ROOM_INPUT_RELIABLE', 20: 'ROOM_INPUT_UNRELIABLE',
  21: 'ROOM_REQUEST', 22: 'ROOM_RESPONSE',
};

export class Tap {
  frames: Frame[] = [];
  sockets: SocketLog[] = [];
  http: HttpLog[] = [];
  t0 = performance.now();
  /** Called for every frame once it has been copied (before the SDK sees it, for s2c). */
  onFrame?: (f: Frame) => void;
  private nextSocket = 0;

  reset(): void {
    this.frames = [];
    this.sockets = [];
    this.http = [];
    this.t0 = performance.now();
    this.nextSocket = 0;
  }

  private add(f: Omit<Frame, 'i' | 'tMs'>): Frame {
    const frame: Frame = { i: this.frames.length, tMs: Math.round(performance.now() - this.t0), ...f };
    this.frames.push(frame);
    this.onFrame?.(frame);
    return frame;
  }

  /** Header decode only: the structure every frame has. Payload decode for ROOM_DATA / ERROR. */
  describe(dir: 's2c' | 'c2s', bytes: Uint8Array): Pick<Frame, 'code' | 'codeName' | 'modifier' | 'decoded' | 'note'> {
    const b0 = bytes[0] ?? 0;
    const code = b0 & 0x1f;
    const modifier = b0 & 0xe0;
    const codeName = CODE_NAMES[code] ?? `UNKNOWN_${code}`;
    let decoded: unknown;
    let note: string | undefined;
    try {
      if (code === 13) {
        // [0x0D][type: string | number][payload: msgpack]
        const { type, next } = readTypeAndOffset(bytes, 1);
        decoded = { type, payload: next < bytes.length ? unpack(bytes.subarray(next)) : null, hasPayload: next < bytes.length };
      } else if (code === 11) {
        const { value: errCode, next } = readSchemaNumber(bytes, 1);
        const { value: msg } = readSchemaString(bytes, next);
        decoded = { code: errCode, message: msg };
      } else if (code === 10 && dir === 's2c') {
        let o = 1;
        const rtLen = bytes[o++];
        const reconnectionToken = Buffer.from(bytes.subarray(o, o + rtLen)).toString('utf8');
        o += rtLen;
        const sidLen = bytes[o++];
        const serializerId = Buffer.from(bytes.subarray(o, o + sidLen)).toString('utf8');
        o += sidLen;
        const hs = readSchemaNumber(bytes, o);
        decoded = { reconnectionToken, serializerId, handshakeLength: hs.value, handshakeOffset: hs.next, trailingBytes: bytes.length - hs.next - hs.value };
      } else if (code === 10) {
        decoded = { ack: true };
      }
    } catch (e) {
      note = `decode failed: ${(e as Error).message}`;
    }
    return { code, codeName, modifier, decoded, note };
  }

  installFetch(): void {
    const orig = globalThis.fetch.bind(globalThis);
    globalThis.fetch = (async (input: any, init?: any) => {
      const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
      const method = (init?.method ?? (typeof input === 'object' && 'method' in input ? input.method : 'GET')).toUpperCase();
      const reqHeaders: Record<string, string> = {};
      new Headers(init?.headers ?? {}).forEach((v, k) => (reqHeaders[k] = v));
      let reqBody: unknown = null;
      if (typeof init?.body === 'string') {
        try { reqBody = JSON.parse(init.body); } catch { reqBody = init.body; }
      }
      const res = await orig(input, init);
      const clone = res.clone();
      const text = await clone.text().catch(() => '');
      let body: unknown = text;
      try { body = JSON.parse(text); } catch { /* keep text */ }
      const resHeaders: Record<string, string> = {};
      res.headers.forEach((v, k) => (resHeaders[k] = v));
      this.http.push({
        method, url: redactUrl(url),
        requestHeaders: redactHeaders(reqHeaders), requestBody: redactBody(reqBody),
        status: res.status, responseHeaders: redactHeaders(resHeaders), responseBody: redactBody(body),
        tMs: Math.round(performance.now() - this.t0),
      });
      return res;
    }) as typeof fetch;
  }

  installWebSocket(): void {
    const Orig = globalThis.WebSocket;
    // eslint-disable-next-line @typescript-eslint/no-this-alias
    const tap = this;
    class TapSocket extends Orig {
      readonly tapId: number;
      constructor(url: string | URL, opts?: any) {
        super(url, opts);
        this.tapId = tap.nextSocket++;
        const log: SocketLog = { id: this.tapId, url: redactUrl(String(url)), openedAtMs: Math.round(performance.now() - tap.t0) };
        tap.sockets.push(log);
        this.addEventListener('message', (ev: MessageEvent) => {
          const data = ev.data as ArrayBuffer | string;
          const bytes = typeof data === 'string' ? Buffer.from(data) : new Uint8Array(data);
          tap.add({ socket: this.tapId, dir: 's2c', len: bytes.length, b64: Buffer.from(bytes).toString('base64'), ...tap.describe('s2c', bytes) });
        });
        this.addEventListener('close', (ev: CloseEvent) => {
          log.closed = { code: ev.code, reason: ev.reason, tMs: Math.round(performance.now() - tap.t0) };
        });
        this.addEventListener('error', () => { log.error = 'error event'; });
      }
      send(data: any): void {
        const bytes = data instanceof ArrayBuffer ? new Uint8Array(data) : new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
        tap.add({ socket: this.tapId, dir: 'c2s', len: bytes.length, b64: Buffer.from(bytes).toString('base64'), ...tap.describe('c2s', bytes) });
        super.send(data);
      }
    }
    globalThis.WebSocket = TapSocket as unknown as typeof WebSocket;
  }
}

/* ---- schema-codec primitives (little-endian, see wire.md 3.6): the frame headers use these ---- */
function readSchemaNumber(b: Uint8Array, o: number): { value: number; next: number } {
  const p = b[o];
  const dv = new DataView(b.buffer, b.byteOffset, b.byteLength);
  if (p < 0x80) return { value: p, next: o + 1 };
  if (p === 0xca) return { value: dv.getFloat32(o + 1, true), next: o + 5 };
  if (p === 0xcb) return { value: dv.getFloat64(o + 1, true), next: o + 9 };
  if (p === 0xcc) return { value: b[o + 1], next: o + 2 };
  if (p === 0xcd) return { value: dv.getUint16(o + 1, true), next: o + 3 };
  if (p === 0xce) return { value: dv.getUint32(o + 1, true), next: o + 5 };
  if (p === 0xd0) return { value: dv.getInt8(o + 1), next: o + 2 };
  if (p === 0xd1) return { value: dv.getInt16(o + 1, true), next: o + 3 };
  if (p === 0xd2) return { value: dv.getInt32(o + 1, true), next: o + 5 };
  if (p > 0xdf) return { value: -(0xff - p + 1), next: o + 1 };
  throw new Error(`unknown number prefix 0x${p.toString(16)}`);
}
function readSchemaString(b: Uint8Array, o: number): { value: string; next: number } {
  const p = b[o];
  const dv = new DataView(b.buffer, b.byteOffset, b.byteLength);
  let len: number;
  let start: number;
  if (p >= 0xa0 && p <= 0xbf) { len = p & 0x1f; start = o + 1; }
  else if (p === 0xd9) { len = b[o + 1]; start = o + 2; }
  else if (p === 0xda) { len = dv.getUint16(o + 1, true); start = o + 3; }
  else if (p === 0xdb) { len = dv.getUint32(o + 1, true); start = o + 5; }
  else throw new Error(`unknown string prefix 0x${p.toString(16)}`);
  return { value: Buffer.from(b.subarray(start, start + len)).toString('utf8'), next: start + len };
}
function readTypeAndOffset(b: Uint8Array, o: number): { type: string | number; next: number } {
  const p = b[o];
  if ((p >= 0xa1 && p <= 0xbf) || p === 0xd9 || p === 0xda || p === 0xdb) {
    const s = readSchemaString(b, o);
    return { type: s.value, next: s.next };
  }
  const n = readSchemaNumber(b, o);
  return { type: n.value, next: n.next };
}
export { REDACTED };
