import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { errorText } from "../defaults/frame/sync/machines.js";
import { states, control, inspect } from "../defaults/frame/sync/mutagen.js";
import { configPath, review, launch } from "../defaults/frame/sync/build.js";

const source = (name: string) =>
  readFileSync(new URL("../defaults/frame/sync/" + name + ".js", import.meta.url), "utf8").replace(/^import .*;\s*$/gm, "");

// Keep the shipped click handlers, asynchronous controller and session parser.
function windowFixture(props: any = { overlay: "test" }, checking = false) {
  const tasks: Promise<void>[] = [], calls: any[] = [], timers: any[] = [];
  const controls = new Map<string, Function>();
  const state: any = { panes: [], root: "/active", config: { machine: "mac", cwd: "/build", argv: ["make"] } };
  const cx = {
    notify() {},
    spawn: (fn: Function) => tasks.push(fn(cx)),
    focus_handle: () => ({ focus() {} }),
    timer: { after(ms: number, fn: Function) {
      const timer = { ms, fn, cancelled: false, cancel() { this.cancelled = true; } };
      timers.push(timer);
      return timer;
    } },
  };
  const element = () => {
    let id: string;
    const el: any = new Proxy({}, { get: (_, key) => (...args: any[]) => {
      if (key === "id") id = args[0];
      if (key === "when" && args[0]) args[1](el);
      if (key === "on_click") controls.set(id, args[0]);
      return el;
    } });
    return el;
  };
  const InputState = { new() {
    const listeners: any = {};
    let value = "";
    return { on: (k: string, fn: Function) => listeners[k] = fn, value: () => value,
      set_value(s: string) { value = s; listeners.change?.({}, cx); } };
  } };
  const host = {
    props: () => props, checking: () => checking, theme: () => ({}), settings: () => ({ wsl: "Ubuntu" }),
    spaces: () => [{ id: "mac/sp", machine: "mac", active: true, tabs: [] }],
    machines: () => [{ name: null, layout: "ready" }, { name: "mac", layout: "ready" }],
    focused: () => ({ cwd: state.root }), panes: () => state.panes,
    pickFolder: async () => "/picked",
    run: (...args: any[]) => calls.push(args), closeOverlay: (id: string) => calls.push(["close", id]),
    readTextFile: async (path: string, { on }: any) => {
      calls.push(["read", on, path]);
      return state.read ? state.read(path) : JSON.stringify(state.config);
    },
    hc: async (args: string[]) => {
      calls.push(args);
      if (args[0] === "run") return { code: 0, stdout: '{"address":"mac/t8"}' };
      return { code: 0, stdout: '{"machines":[{"name":"mac","id":"target","state":"connected"}]}' };
    },
    exec: async (cmd: string, args: string[], { on }: any) => {
      calls.push([cmd, on, ...args]);
      if (cmd === "sh") return { code: 127, stdout: "", stderr: "" };
      throw new Error("Unexpected command");
    },
  };
  const render = new Function("div", "svg", "h_flex", "v_flex", "Input", "states", "configPath",
    source("view").replace("export function render", "return function render"))(
    element, element, element, element, { new: element }, states, configPath);
  const Sync = new Function("View", "host", "InputState", "inspect", "control", "errorText", "review", "launch", "render",
    source("main").replace("export default class Sync", "return class Sync"))(
    class {}, host, InputState, inspect, control, errorText, review, launch, render);
  const view = new Sync();
  view.init(null, cx);
  const draw = () => { controls.clear(); view.render(); return controls; };
  const click = (id: string) => {
    const fn = draw().get("sync-" + id);
    if (!fn) throw new Error("Control is missing or disabled: " + id);
    fn({}, cx);
  };
  const settle = async () => { while (tasks.length) await tasks.shift(); };
  const tick = () => timers.filter(t => !t.cancelled).at(-1).fn(cx);
  return { view, state, cx, calls, timers, draw, click, settle, tick };
}

test("standalone check with no overlay props never probes machines", async () => {
  const { view, draw, settle, calls } = windowFixture(null, true);
  draw();
  await settle();
  expect(calls).toEqual([]);
  expect(view.owners).toHaveLength(0);
});

test("shows only install help on absent owners, forgets stale peers and stops polling on close", async () => {
  const { view, draw, timers, click, settle, calls } = windowFixture();
  await settle();
  expect(view.owners.map((o: any) => o.on)).toEqual([null, "mac"]);
  expect(draw().has("sync-owner-0-install")).toBe(true);
  expect(draw().has("sync-owner-1-install")).toBe(true);
  expect(calls.filter(c => c[0] === "env")).toHaveLength(0);
  click("project");
  await settle();
  click("source-0");
  click("sessions");
  await settle();
  expect(view.owners.map((o: any) => o.on)).toEqual([null]);
  expect(draw().has("sync-owner-1-install")).toBe(false);
  expect(timers.at(-1).ms).toBe(8000);
  click("close");
  expect(timers.every(t => t.cancelled)).toBe(true);
});

test("late replies cannot restore a preview for an edited or switched folder", async () => {
  const { view, state, settle, draw, click } = windowFixture({ page: "build", machine: null, overlay: "test" });
  let release: Function;
  state.read = () => new Promise(resolve => { release = resolve; });
  view.root.set_value("/first");
  click("load");
  await Promise.resolve();
  view.root.set_value("/changed");
  release!(JSON.stringify(state.config));
  await settle();
  expect(draw().has("sync-run")).toBe(false);
  state.read = null;
  click("browse");
  await settle();
  expect(view.plan.path).toBe("/picked/.herdport/build.json");
  expect(draw().has("sync-run")).toBe(true);
  view.root.set_value("/third");
  expect(draw().has("sync-run")).toBe(false);
});

test("a missing CLI needs an explicit opt-out, then one confirmed build focuses the matching pane", async () => {
  const { view, state, click, draw, calls, settle, tick, cx } = windowFixture();
  state.config.flush = { on: null, session: "code" };
  click("project");
  await settle();
  expect(view.plan.path).toBe("/active/.herdport/build.json");
  expect(draw().has("sync-run")).toBe(false);
  expect(calls.some(c => c[0] === "run")).toBe(false);
  click("flush-first");
  click("run");
  view.build(cx);
  await settle();
  expect(calls.filter(c => c[0] === "run")).toHaveLength(1);
  expect(draw().has("sync-run")).toBe(false);
  state.panes = [{ terminal: "other/t8", tab: "other/tab" }];
  tick();
  expect(calls.some(c => c[0] === "pane.focus")).toBe(false);
  state.panes.push({ terminal: "mac/t8", tab: "mac/tab" });
  tick();
  expect(calls.slice(-3)).toEqual([["tab.rename", { id: "mac/tab", name: "编译 · build" }],
    ["pane.focus", { terminal: "mac/t8" }], ["close", "test"]]);
});

test("a slow layout can retry focus without resubmitting the build", async () => {
  const { view, state, cx, settle, click, calls } = windowFixture({ page: "build", root: "/repo", overlay: "test" });
  await settle();
  click("run");
  await settle();
  view.focusBuild(cx, 0);
  expect(view.error).toContain("mac/t8");
  state.panes = [{ terminal: "mac/t8", tab: "mac/tab" }];
  click("locate");
  expect(calls.filter(c => c[0] === "run")).toHaveLength(1);
  expect(calls.at(-1)).toEqual(["close", "test"]);
});
