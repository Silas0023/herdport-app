import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import * as model from "../defaults/frame/transfer/model.js";

const source = readFileSync(new URL("../defaults/frame/transfer/main.js", import.meta.url), "utf8");
const body = source.replace(/^import .*;\s*$/gm, "").replace("export default class Transfer", "return class Transfer");
const peer = { id: "vm", name: "host", ip: "100.70.1.3", route: "derp", online: true };
const endpoint = { peer: peer.id, ip: peer.ip, user: "dev", port: 22, private_key: true };
const profile = { endpoint, name: "work" };
const entries = [
  { name: "code", kind: "folder" }, { name: "data", kind: "folder" },
  { name: ".config", kind: "file", size: 111 }, { name: "link", kind: "link" },
  { name: "read me", kind: "file", size: 400 }, { name: "中文", kind: "file", size: 99 },
];

function setup(machine = "work") {
  const tasks: Promise<any>[] = [];
  const timers: Function[] = [];
  const calls: any[] = [];
  const saved: any = {};
  const jobs: any[] = [];
  const cx = {
    notify() {}, stop_propagation() {},
    focus_handle: () => ({ focus() {} }),
    spawn: (fn: Function) => tasks.push(Promise.resolve(fn(cx))),
    timer: { after: (_: number, fn: Function) => { timers.push(fn); return { cancel() {} }; } },
  };
  const input = { new() {
    let value = "";
    const handlers: Record<string, Function> = {};
    return { value: () => value, focus() {}, set_selected_range() {}, on: (k: string, fn: Function) => handlers[k] = fn,
      set_value(s: string) { value = s; handlers.change?.({}, cx); } };
  } };
  const scroll = { new: () => ({ scroll_to_item() {} }) };
  const host = {
    checking: () => false, window: () => ({ platform: "windows" }),
    shared: (k: string) => saved[k], setShared: (k: string, value: any) => saved[k] = value,
    spaces: () => [{ active: false, machine: "elsewhere" }, { active: true, machine }],
    async fileTransfer(action: string, args: any) {
      calls.push([action, structuredClone(args)]);
      if (action === "targets") return { profiles: [profile], peers: [peer] };
      if (action === "jobs") return structuredClone(jobs);
      if (action === "start") {
        jobs.push({ id: 17, phase: "queued", direction: args.direction });
        return { id: 17 };
      }
      if (action === "list") {
        const remote = args.location.side === "remote";
        if (args.location.path === "bad") throw new Error("Cannot list");
        return { path: args.location.path || (remote ? "/home/dev" : "F:\\"), separator: remote ? "/" : "\\",
          peer: remote ? peer : null, entries };
      }
      if (action === "previewDelete") return { fingerprint: "match", count: 3, bytes: 400 };
      if (["delete", "rename", "newFile", "newFolder"].includes(action)) return { ok: true };
      throw new Error(action);
    }
  };
  const Transfer = new Function("View", "InputState", "VirtualListScrollHandle", "host", ...Object.keys(model), body)(
    class {}, input, scroll, host, ...Object.values(model));
  const v = new Transfer();
  v.init(null, cx);
  const settle = async () => { while (tasks.length) await tasks.shift(); };
  return { v, cx, calls, jobs, timers, saved, settle };
}

test("only a current device and address can be selected, even from recent SFTP sessions", async () => {
  const recent = { ...profile, stamp: 5 };
  const alternate = { ...profile, endpoint: { ...endpoint, user: "other" } };
  const devices = { peers: [peer], profiles: [profile] };
  expect(model.profiles(devices, [recent, alternate]).map(p => p.endpoint.user)).toEqual(["dev", "other"]);
  for (const changed of [{ id: "reassigned" }, { ip: "100.70.1.4" }]) {
    expect(model.profiles({ ...devices, peers: [{ ...peer, ...changed }] }, [recent])).toEqual([]);
  }
  const { v, cx, calls, settle, saved } = setup("different");
  saved["transfer.profiles"] = [recent];
  await settle();
  expect(v.picking).toBe(true);
  expect(calls.some(([, data]) => data?.location?.side === "remote")).toBe(false);
  v.targets(cx, true);
  await settle();
  expect(v.target.endpoint).toEqual(endpoint);
  expect(v.ready).toBe(true);
});

test("virtual row hit testing uses the scrolled position and converts window pixels at zoom", () => {
  const hit = (y: number, scroll = 0, zoom = 1) =>
    model.rowIndex({ local_position: { y }, bounds: { height: 300 } }, scroll, zoom, 31);
  expect(hit(0)).toBe(0);
  expect(hit(61, 0, 2)).toBe(0);
  expect(hit(62, 0, 2)).toBe(1);
  expect(hit(40, 630, 1.25)).toBe(21);
  expect(hit(-1)).toBe(-1);
  expect(hit(300)).toBe(-1);
  expect(model.rowIndex({}, 0, 1, 31)).toBe(-1);
});

test("filter, shift and platform selections exclude dotfiles, links and stale rows", async () => {
  const { v, cx, settle } = setup();
  await settle();
  const p = v.local;
  expect(p.rows.map((e: any) => e.name)).toEqual(["code", "data", "link", "read me", "中文"]);
  model.select(p, "data");
  model.select(p, "中文", { shift: true });
  model.select(p, "read me", { platform: true });
  expect([...p.selected]).toEqual(["data", "中文"]);
  v.key({ key: "a", modifiers: { control: true } }, cx);
  expect([...p.selected]).toEqual(["code", "data", "read me", "中文"]);
  p.filter.set_value("READ");
  expect(p.selected.size).toBe(0);
  expect(p.rows.map((e: any) => e.name)).toEqual(["read me"]);
  p.filter.set_value("");
  v.hidden = true;
  v.sort(p, "size", cx);
  expect(p.rows.map((e: any) => e.name).slice(2)).toEqual(["read me", ".config", "中文", "link"]);
  expect(model.child(p, "名字")).toBe("F:\\名字");
});

test("dragging a selection across panes requires review, then transmits the captured destination", async () => {
  const { v, cx, calls, settle, jobs, timers } = setup();
  await settle();
  const r = v.remote;
  const scroll = { bounds: { width: 900, height: 400 }, pressed_button: "left" };
  const at = (x: number) => ({ ...scroll, local_position: { x, y: 50 }, position: { x, y: 90 } });
  model.select(r, "code");
  model.select(r, "read me", { control: true });
  for (const x of [690, -7, 80]) {
    v.press(r, entries[0], at(580), cx);
    v.move(at(x), cx);
    v.release(at(x), cx);
    expect(Boolean(v.prompt)).toBe(x === 80);
  }
  expect(calls.some(([action]) => action === "start")).toBe(false);
  expect(v.prompt.route).toBe("derp");
  v.conflict = "keep";
  v.submit(cx);
  v.submit(cx);
  await settle();
  expect(calls.filter(([op]) => op === "start")).toEqual([["start", { direction: "download", endpoint,
    sources: ["/home/dev/code", "/home/dev/read me"], destination: "F:\\", allow_relay: true, conflict: "keep" }]]);
  expect(v.busy).toBe(true);
  jobs[0].phase = "done";
  timers.shift()!(cx);
  await settle();
  expect(v.busy).toBe(false);
  expect(calls.at(-1)).toEqual(["list", { location: { side: "local", path: "F:\\" } }]);
  expect(timers).toHaveLength(0);
});

test("external drops never start silently or inherit replace, and pending addresses block mutations", async () => {
  const { v, cx, calls, settle } = setup();
  await settle();
  const paths = ["F:\\Temp\\files", "D:\\other.txt"];
  v.conflict = "replace";
  v.remote.address.set_value("/not-yet-open");
  v.review(v.local, cx, paths);
  v.edit(v.remote, "newFolder", cx);
  expect(v.prompt).toBeUndefined();
  v.remote.address.set_value(v.remote.path);
  v.review(v.local, cx, paths);
  expect(v.conflict).toBe("skip");
  expect(v.prompt.data.sources).toEqual(paths);
  v.cancelPrompt(cx);
  expect(calls.some(([op]) => op === "start")).toBe(false);
  v.load(v.remote, "bad", cx);
  await settle();
  expect(v.remote.error).toMatch(/Cannot list/);
  v.review(v.local, cx, paths);
  expect(v.prompt).toBeNull();
});

test("delete requires the preview for the selected pane and never uses a cancelled fingerprint", async () => {
  const { v, cx, settle, calls } = setup();
  await settle();
  model.select(v.remote, "code");
  v.edit(v.remote, "delete", cx);
  v.submit(cx);
  v.cancelPrompt(cx);
  await settle();
  expect(calls.some(([op]) => op === "delete")).toBe(false);
  model.select(v.local, "data");
  v.edit(v.local, "delete", cx);
  await settle();
  v.submit(cx);
  await settle();
  expect(calls.filter(([op]) => op === "delete")).toEqual([["delete", {
    location: { side: "local", path: "F:\\" }, names: ["data"], from: "data", confirm: "match",
  }]]);
});

test("the newest path wins and running tasks never display a completed percentage", async () => {
  const { v, cx, settle, saved } = setup();
  await settle();
  v.load(v.local, "F:\\old", cx);
  v.load(v.local, "G:\\new", cx);
  await settle();
  expect(saved["transfer.local"]).toBe("G:\\new");
  expect(model.percent({ phase: "running", total: 15, bytes: 15 })).toBe(99);
  expect(model.percent({ phase: "done", total: 0 })).toBe(100);
  expect(model.bytes(16 * 1024 * 1024)).toBe("16 MiB");
  expect(model.relayed("peer_relay")).toBe(true);
  expect(model.relayed("unknown")).toBe(false);
  expect(model.relayed("direct")).toBe(false);
});

test("the task row always shows live throughput and keeps the average on completion", () => {
  expect(model.speedLabel({ phase: "running", speed: 0 })).toBe("0 B/s");
  expect(model.speedLabel({ phase: "running", speed: 3072 })).toBe("3.0 KiB/s");
  expect(model.speedLabel({ phase: "done", bytes: 16777216, speed: 8388608 })).toBe("Avg 8.0 MiB/s");
  expect(model.speedLabel({ phase: "done", bytes: 0, speed: 0 })).toBe("");
});

test("the first folder is the native host home and reopening uses the last successful location", async () => {
  const { v, cx, settle, calls, saved } = setup();
  await settle();
  expect(calls.find(([op]) => op === "list")[1].location).toEqual({ side: "local", path: "" });
  v.load(v.local, "F:\\last", cx);
  await settle();
  expect(saved["transfer.local"]).toBe("F:\\last");
  const another = new v.constructor();
  another.init(null, cx);
  await settle();
  expect(another.local.path).toBe("F:\\last");
});
