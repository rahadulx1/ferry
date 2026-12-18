import type { Api } from "./types";
import { createMockApi } from "./mock";
import { createTauriApi } from "./tauri";

export * from "./types";

let current: Api | null = null;

const inTauri = () => typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

/** The single backend entry point for the UI. */
export function getApi(): Api {
  if (!current) current = inTauri() ? createTauriApi() : createMockApi({ autoTick: true });
  return current;
}

/** Tests (and storybook-like tooling) inject their own implementation. */
export function setApi(api: Api | null) {
  current = api;
}
