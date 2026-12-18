import type { HostRequest } from "./messages";

export const HOST_NAME = "app.ferry.host";

export type HostResult =
  | { ok: true; kind: "pong"; version: number; appVersion: string }
  | { ok: true; kind: "added"; id: number }
  | { ok: true; kind: "ok" }
  | { ok: true; kind: "downloads"; downloads: unknown[] }
  | { ok: false; error: string };

export type SendNative = (msg: HostRequest) => Promise<unknown>;

/** Interpret a raw host reply (ferry-ipc `Response`). */
export function parseResponse(raw: unknown): HostResult {
  if (!raw || typeof raw !== "object") return { ok: false, error: "empty or malformed reply from host" };
  const r = raw as Record<string, unknown>;
  switch (r.type) {
    case "pong":
      return { ok: true, kind: "pong", version: Number(r.version) || 0, appVersion: String(r.app_version ?? "") };
    case "added":
      return typeof r.id === "number" ? { ok: true, kind: "added", id: r.id } : { ok: false, error: "added reply without id" };
    case "ok":
      return { ok: true, kind: "ok" };
    case "downloads":
      return { ok: true, kind: "downloads", downloads: Array.isArray(r.downloads) ? r.downloads : [] };
    case "error":
      return { ok: false, error: String(r.message ?? "host error") };
    default:
      return { ok: false, error: `unexpected reply type: ${String(r.type)}` };
  }
}

/** Send to the host; never throws. Unreachable host, timeouts and error replies all become `{ok:false}`. */
export async function callHost(send: SendNative, req: HostRequest, timeoutMs = 8000): Promise<HostResult> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    const timeout = new Promise<never>((_, rej) => {
      timer = setTimeout(() => rej(new Error("host timed out")), timeoutMs);
    });
    const raw = await Promise.race([send(req), timeout]);
    return parseResponse(raw);
  } catch (e) {
    return { ok: false, error: e instanceof Error ? e.message : String(e) };
  } finally {
    if (timer) clearTimeout(timer);
  }
}
