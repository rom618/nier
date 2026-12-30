import type { PhoneRow } from "../src/api/types";

const fresh = () => ({ on: true, os: "linux", list: [] as PhoneRow[], ttl: 300_000, pairs: 0, code: null as string | null, refuse: null as { status: number; error: string } | null });

export const fakePhones = fresh();

export function resetPhones() {
  Object.assign(fakePhones, fresh());
}

export function setPhones(b: { on?: boolean; os?: string; list?: PhoneRow[]; ttl?: number; code?: string; refuse?: { status: number; error: string } | null }) {
  Object.assign(fakePhones, b);
}

/** A picture that looks like a code to scan and holds nothing. */
function sample(seed: number): string {
  const side = 33;
  let dots = "";
  const eye = (x: number, y: number) => `M${x} ${y}h7v7h-7zM${x + 1} ${y + 1}v5h5v-5zM${x + 2} ${y + 2}h3v3h-3z`;
  for (let y = 4; y < side - 4; y++)
    for (let x = 4; x < side - 4; x++) {
      const inEye = (x < 12 && (y < 12 || y > side - 13)) || (x > side - 13 && y < 12);
      if (!inEye && ((x * 7 + y * 13 + x * y + seed * 5) % 11) % 2) dots += `M${x} ${y}h1v1h-1z`;
    }
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${side} ${side}"><path fill="#fff" d="M0 0h${side}v${side}H0z"/><path fill="#000" fill-rule="evenodd" d="${eye(4, 4)}${eye(side - 11, 4)}${eye(4, side - 11)}${dots}"/></svg>`;
}

export function phonesRoute(method: string, path: string): [number, unknown] | null {
  if (path === "/api/phones" && method === "GET") return [200, { on: fakePhones.on, os: fakePhones.os, phones: fakePhones.list }];
  if (path === "/api/phones/pair" && method === "POST") {
    if (!fakePhones.on) return [404, { error: "not found" }];
    const n = ++fakePhones.pairs;
    fakePhones.code = `code${n}`;
    return [200, { url: `https://desk.example.ts.net/#pair=${fakePhones.code}`, svg: sample(n), expires: Date.now() + fakePhones.ttl }];
  }
  const one = /^\/api\/phones\/(\d+)$/.exec(path);
  if (one && method === "DELETE") {
    const left = fakePhones.list.filter((p) => p.id !== Number(one[1]));
    if (left.length === fakePhones.list.length) return [404, { error: "not found" }];
    fakePhones.list = left;
    return [204, undefined];
  }
  return null;
}

export function addPhone(name: string) {
  const now = Date.now();
  fakePhones.list = [...fakePhones.list, { id: fakePhones.list.reduce((top, p) => Math.max(top, p.id), 0) + 1, name, created: now, last_seen: now }];
}

export function connectRoute(body: Record<string, unknown>): [number, unknown] {
  if (fakePhones.refuse) return [fakePhones.refuse.status, { error: fakePhones.refuse.error }];
  if (body.code !== fakePhones.code) return [401, { error: "unauthorized" }];
  fakePhones.code = null;
  addPhone(String(body.name));
  return [204, undefined];
}
