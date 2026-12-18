import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { App } from "../App";
import { setApi } from "../api";
import { createMockApi, type MockApi } from "../api/mock";
import { DEFAULT_PREFS } from "../api/types";
import { useDownloads } from "../store/downloads";
import { useUi } from "../store/ui";
import { setLang } from "../i18n";

let api: MockApi;

const names = () =>
  screen.getAllByRole("row").filter((r) => r.dataset.testid).map((r) => within(r).getAllByRole("cell")[0].textContent);

async function mount() {
  await act(async () => {
    render(<App />);
  });
  await screen.findByTestId("row-1");
}

beforeEach(() => {
  api = createMockApi({ autoTick: false });
  setApi(api);
  useDownloads.setState({ items: {}, loaded: false, prefs: DEFAULT_PREFS });
  useUi.setState({ node: { kind: "all" }, search: "", sort: { key: "fileName", dir: "asc" }, selection: [], anchor: null, dialog: null });
});
afterEach(() => {
  setApi(null);
  setLang("en");
});

describe("main window against the mock api", () => {
  it("renders the toolbar, category tree and virtualised rows", async () => {
    await mount();
    for (const name of ["Add URL", "Resume", "Stop", "Stop all", "Delete", "Options", "Scheduler", "Start queue", "Stop queue", "Grabber"]) {
      expect(screen.getByRole("button", { name })).toBeInTheDocument();
    }
    expect(screen.getByRole("treeitem", { name: /Finished/ })).toBeInTheDocument();
    expect(screen.getAllByRole("row").length).toBeGreaterThan(8);
    expect(screen.getByText("annual-report.pdf")).toBeInTheDocument();
  });

  it("filters by tree node and by search", async () => {
    const user = userEvent.setup();
    await mount();
    await user.click(screen.getByRole("treeitem", { name: /Finished/ }));
    expect(screen.queryByText("annual-report.pdf")).not.toBeInTheDocument();
    expect(screen.getByText("ferry-setup-1.0.0.exe")).toBeInTheDocument();
    await user.click(screen.getByRole("treeitem", { name: /All downloads/ }));
    await user.type(screen.getByRole("searchbox"), "podcast");
    expect(screen.getByText("podcast-ep-42.mp3")).toBeInTheDocument();
    expect(screen.queryByText("annual-report.pdf")).not.toBeInTheDocument();
  });

  it("sorts when a header is clicked", async () => {
    const user = userEvent.setup();
    await mount();
    await user.click(screen.getByRole("columnheader", { name: /File name/ })); // new key -> asc
    expect(names()[0]).toBe("album-flac.zip");
    await user.click(screen.getByRole("columnheader", { name: /File name/ })); // asc -> desc
    expect(names()[0]).toBe("ubuntu-24.04-desktop-amd64.iso");
    expect((await api.getPrefs()).sort).toEqual({ key: "fileName", dir: "desc" }); // remembered
  });

  it("lists newest downloads first by default (start time, descending)", async () => {
    await mount();
    expect(useUi.getState().sort).toEqual({ key: "added", dir: "desc" });
    expect(names().slice(0, 3)).toEqual(["ubuntu-24.04-desktop-amd64.iso", "ferry-setup-1.0.0.exe", "annual-report.pdf"]);
    expect(screen.getByRole("columnheader", { name: /Added/ })).toHaveAttribute("aria-sort", "descending");
  });

  it("restores the saved sort order on start", async () => {
    await api.setPrefs({ ...DEFAULT_PREFS, sort: { key: "size", dir: "asc" } });
    await mount();
    expect(useUi.getState().sort).toEqual({ key: "size", dir: "asc" });
    expect(names()[0]).toBe("broken-link.7z"); // unknown size sorts first
  });

  it("right-clicking a header lets you choose columns, and the choice is saved", async () => {
    const user = userEvent.setup();
    await mount();
    expect(screen.queryByRole("columnheader", { name: /URL/ })).not.toBeInTheDocument();
    await user.pointer({ keys: "[MouseRight]", target: screen.getByRole("columnheader", { name: /Speed/ }) });
    const menu = screen.getByRole("menu", { name: /Columns/ });
    expect(within(menu).getByRole("menuitemcheckbox", { name: /File name/ })).toBeDisabled(); // always shown
    await user.click(within(menu).getByRole("menuitemcheckbox", { name: /Speed/ }));
    await user.click(within(menu).getByRole("menuitemcheckbox", { name: /URL/ }));
    expect(screen.queryByRole("columnheader", { name: /Speed/ })).not.toBeInTheDocument();
    expect(screen.getByRole("columnheader", { name: /URL/ })).toBeInTheDocument();
    const saved = (await api.getPrefs()).columns;
    expect(saved).not.toContain("speed");
    expect(saved).toContain("url");
    await user.click(within(menu).getByRole("menuitem", { name: /Reset columns/ }));
    expect(screen.getByRole("columnheader", { name: /Speed/ })).toBeInTheDocument();
    expect(screen.queryByRole("columnheader", { name: /URL/ })).not.toBeInTheDocument();
  });

  it("shows a download that is waiting for a free connection", async () => {
    await mount();
    act(() => {
      useDownloads.setState((s) => ({ items: { ...s.items, 4: { ...s.items[4], speedBps: 0, connections: 0 } } }));
    });
    expect(within(screen.getByTestId("row-4")).getByText(/Waiting for a connection/)).toBeInTheDocument();
  });

  it("supports multi-select with ctrl and shift", async () => {
    const user = userEvent.setup();
    await mount();
    await user.click(screen.getByTestId("row-3"));
    await user.keyboard("{Control>}");
    await user.click(screen.getByTestId("row-4"));
    await user.keyboard("{/Control}");
    expect(useUi.getState().selection.sort()).toEqual([3, 4]);
    await user.keyboard("{Shift>}");
    await user.click(screen.getByTestId("row-8"));
    await user.keyboard("{/Shift}");
    expect(useUi.getState().selection.length).toBeGreaterThan(2);
  });

  it("Space pauses a running download and resumes it again; Delete removes it", async () => {
    const user = userEvent.setup();
    await mount();
    await user.click(screen.getByTestId("row-1"));
    await user.keyboard(" ");
    await waitFor(() => expect(useDownloads.getState().items[1].status).toBe("paused"));
    await user.keyboard(" ");
    await waitFor(() => expect(useDownloads.getState().items[1].status).toBe("downloading"));
    await user.keyboard("{Delete}");
    await waitFor(() => expect(useDownloads.getState().items[1]).toBeUndefined());
  });

  it("Ctrl+N opens the Add dialog, validates and adds a download", async () => {
    const user = userEvent.setup();
    await mount();
    await user.keyboard("{Control>}n{/Control}");
    const dialog = await screen.findByTestId("add-dialog");
    const start = within(dialog).getByRole("button", { name: "Start download" });
    expect(start).toBeDisabled();
    await user.type(within(dialog).getByRole("textbox", { name: /Address/ }), "not-a-url");
    expect(within(dialog).getByRole("alert")).toBeInTheDocument();
    await user.clear(within(dialog).getByRole("textbox", { name: /Address/ }));
    await user.type(within(dialog).getByRole("textbox", { name: /Address/ }), "https://example.com/pkg/new-file.zip");
    await user.click(start);
    await waitFor(() => expect(screen.queryByTestId("add-dialog")).not.toBeInTheDocument());
    expect(await screen.findByText("new-file.zip")).toBeInTheDocument();
  });

  it("double-click opens the progress dialog with a segment bar; completion shows the complete dialog", async () => {
    const user = userEvent.setup();
    await mount();
    await user.dblClick(screen.getByTestId("row-4"));
    const dlg = await screen.findByTestId("progress-dialog");
    expect(within(dlg).getByTestId("segbar-4")).toBeInTheDocument();
    await user.click(within(dlg).getByRole("button", { name: "Show details" }));
    expect(within(dlg).getByTestId("segment-table")).toBeInTheDocument();
    act(() => {
      for (let i = 0; i < 400; i++) api.tick();
    });
    expect(await screen.findByTestId("complete-dialog", {}, { timeout: 2000 })).toBeInTheDocument();
  });

  it("right-click shows the context menu", async () => {
    const user = userEvent.setup();
    await mount();
    await user.pointer({ keys: "[MouseRight]", target: screen.getByTestId("row-3") });
    const menu = await screen.findByRole("menu");
    expect(within(menu).getByRole("menuitem", { name: "Resume" })).toBeInTheDocument();
    expect(within(menu).getByRole("menuitem", { name: "Delete" })).toBeInTheDocument();
    expect(within(menu).queryByRole("menuitem", { name: "Stop" })).not.toBeInTheDocument();
  });

  it("Options: validates, persists settings and switches language to Bangla", async () => {
    const user = userEvent.setup();
    await mount();
    await user.click(screen.getByRole("button", { name: "Options" }));
    const dlg = await screen.findByTestId("options-dialog");
    expect(within(dlg).getAllByRole("tab")).toHaveLength(9);
    await user.click(within(dlg).getByRole("tab", { name: "Downloads" }));
    const conns = within(dlg).getByLabelText("Connections per download");
    await user.clear(conns);
    await user.type(conns, "99");
    expect(within(dlg).getByRole("alert")).toBeInTheDocument();
    expect(within(dlg).getByRole("button", { name: "OK" })).toBeDisabled();
    await user.clear(conns);
    await user.type(conns, "16");
    await user.click(within(dlg).getByRole("tab", { name: "General" }));
    await user.selectOptions(within(dlg).getByLabelText("Language"), "bn");
    await user.click(within(dlg).getByRole("button", { name: "OK" }));
    await waitFor(() => expect(screen.queryByTestId("options-dialog")).not.toBeInTheDocument());
    expect((await api.getSettings()).connections).toBe(16);
    expect((await api.getPrefs()).language).toBe("bn");
    expect(screen.getByText("সব ডাউনলোড")).toBeInTheDocument();
  });

  it("Scheduler: saves the schedule JSON and after-finish action on the queue", async () => {
    const user = userEvent.setup();
    await mount();
    await user.click(screen.getByRole("button", { name: "Scheduler" }));
    const dlg = await screen.findByTestId("scheduler-dialog");
    await user.click(within(dlg).getByLabelText("Run this queue on a schedule"));
    await user.selectOptions(within(dlg).getByLabelText("When the queue finishes"), "exit");
    await user.click(within(dlg).getByLabelText("Sun"));
    await user.click(within(dlg).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.queryByTestId("scheduler-dialog")).not.toBeInTheDocument());
    const q = (await api.listQueues())[0];
    expect(q.afterFinish).toBe("exit");
    expect(JSON.parse(q.schedule!)).toMatchObject({ enabled: true, start: "23:00", days: [1, 2, 3, 4, 5, 6] });
  });

  it("Grabber wizard walks four steps and adds the picked files", async () => {
    const user = userEvent.setup();
    await mount();
    await user.click(screen.getByRole("button", { name: "Grabber" }));
    const dlg = await screen.findByTestId("grabber-dialog");
    const next = within(dlg).getByRole("button", { name: "Next" });
    expect(next).toBeDisabled();
    await user.type(within(dlg).getByRole("textbox"), "https://example.com/files");
    await user.click(next);
    await user.click(within(dlg).getByRole("button", { name: "Next" }));
    await user.click(within(dlg).getByRole("button", { name: "Next" }));
    expect(within(dlg).getAllByRole("checkbox").length).toBeGreaterThan(0);
    await user.click(within(dlg).getByRole("button", { name: "Add selected files" }));
    await waitFor(() => expect(Object.keys(useDownloads.getState().items).length).toBeGreaterThan(8));
  });
});
