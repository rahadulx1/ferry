/** Requests sent to ferry-host (ferry-ipc `Request`, tagged by `cmd`). */
export interface AddRequest {
  cmd: "add";
  url: string;
  referrer?: string;
  file_name?: string;
  cookies?: string;
  user_agent?: string;
  headers?: [string, string][];
  start: boolean;
}
export type HostRequest = { cmd: "ping" } | { cmd: "list" } | { cmd: "pause"; id: number } | { cmd: "resume"; id: number } | AddRequest;

export interface CookieLike {
  name: string;
  value: string;
}

export function cookieHeader(cookies: CookieLike[]): string {
  return cookies.map((c) => `${c.name}=${c.value}`).join("; ");
}

export interface AddInput {
  url: string;
  referrer?: string;
  fileName?: string;
  cookies?: CookieLike[];
  userAgent?: string;
  headers?: [string, string][];
  start?: boolean;
}

export function buildAddRequest(i: AddInput): AddRequest {
  const r: AddRequest = { cmd: "add", url: i.url, start: i.start ?? true };
  if (i.referrer) r.referrer = i.referrer;
  if (i.fileName) r.file_name = i.fileName;
  if (i.cookies && i.cookies.length) r.cookies = cookieHeader(i.cookies);
  if (i.userAgent) r.user_agent = i.userAgent;
  if (i.headers && i.headers.length) r.headers = i.headers;
  return r;
}

/** Messages between content script / popup / options and the background. */
export type BgMessage =
  | { type: "alt"; down: boolean }
  | { type: "ping" }
  | { type: "get-media" }
  | { type: "get-variants"; url: string }
  | { type: "download-media"; url: string; fileName?: string };

export type PageMessage = { type: "media-updated" };
