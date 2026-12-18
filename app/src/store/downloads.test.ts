import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setApi } from "../api";
import { createMockApi, type MockApi } from "../api/mock";
import { useDownloads } from "./downloads";

describe("downloads store with the mock api", () => {
  let api: MockApi;
  let off: () => void;
  beforeEach(async () => {
    api = createMockApi({ autoTick: false });
    setApi(api);
    useDownloads.setState({ items: {}, loaded: false });
    await useDownloads.getState().load();
    off = await useDownloads.getState().connect();
  });
  afterEach(() => {
    off();
    setApi(null);
    vi.useRealTimers();
  });

  it("loads the list, categories, queues and settings", () => {
    const s = useDownloads.getState();
    expect(Object.keys(s.items).length).toBeGreaterThan(5);
    expect(s.categories.length).toBe(5);
    expect(s.queues.length).toBe(2);
    expect(s.settings?.connections).toBe(8);
  });

  it("applies progress only on the 250 ms flush, not per event", () => {
    vi.useFakeTimers();
    const before = useDownloads.getState().items[1].downloaded;
    let renders = 0;
    const unsub = useDownloads.subscribe(() => renders++);
    for (let i = 0; i < 20; i++) api.tick(); // 20 events for each running download
    expect(useDownloads.getState().items[1].downloaded).toBe(before); // buffered
    expect(renders).toBe(0);
    vi.advanceTimersByTime(250);
    expect(renders).toBe(1);
    expect(useDownloads.getState().items[1].downloaded).toBeGreaterThan(before);
    unsub();
  });

  it("a status change takes effect immediately and beats stale buffered progress", async () => {
    vi.useFakeTimers();
    api.tick();
    await api.pause(1);
    expect(useDownloads.getState().items[1].status).toBe("paused");
    vi.advanceTimersByTime(500);
    expect(useDownloads.getState().items[1].status).toBe("paused");
    expect(useDownloads.getState().items[1].speedBps).toBe(0);
  });

  it("adds and removes rows from events", async () => {
    const id = await api.addDownload({ url: "https://example.com/new.zip" });
    await vi.waitFor(() => expect(useDownloads.getState().items[id]?.fileName).toBe("new.zip"));
    await api.remove(id, false);
    expect(useDownloads.getState().items[id]).toBeUndefined();
  });
});
