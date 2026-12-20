import { expect, test } from "bun:test";
import { control, inspect, parseSessions, selectSession } from "../defaults/frame/sync/mutagen.js";

const peer = { name: "builder", id: "core-1", state: "connected" };
const endpoint = { protocol: "local", path: "/src", connected: true, scanned: true };
const row = {
  identifier: "sync_1", name: "app", status: "watching", successfulCycles: 2, paused: false,
  alpha: endpoint, beta: { ...endpoint, protocol: "ssh", user: "dev", host: "builder", path: "/target" },
};
const state = (patch: object) => parseSessions(JSON.stringify([{ ...row, ...patch }]))[0];

test("Mutagen watching needs a completed, healthy cycle on two connected endpoints", () => {
  expect(state({})).toMatchObject({ state: "synced", alpha: "/src", beta: "dev@builder:/target" });
  expect(state({ successfulCycles: 0 }).state).toBe("syncing");
  expect(state({ alpha: { ...endpoint, scanned: false } }).state).toBe("syncing");
  for (const status of ["scanning", "staging-beta", "reconciling", "transitioning", "saving"]) {
    expect(state({ status }).state).toBe("syncing");
  }
  expect(state({ beta: { ...endpoint, connected: false } }).state).toBe("offline");
  expect(state({ status: "disconnected", paused: true }).state).toBe("paused");
  expect(state({ status: "halted-on-root-emptied" }).state).toBe("error");
  expect(state({ lastError: "scan failed" }).state).toBe("error");
  expect(state({ alpha: { ...endpoint, excludedTransitionProblems: 1 } }).state).toBe("error");
  expect(state({ beta: { ...endpoint, scanProblems: [{ path: "lib", error: "denied" }] } }).problem).toContain("lib");
});

test("conflicts include both sides, roots and the omitted count even while watching", () => {
  const s = state({ conflicts: [
    { root: "src", alphaChanges: [{ path: "src/一" }], betaChanges: [{ path: "src/二" }, { path: "src/一" }] },
    { root: "foo.txt" }, { root: "" },
  ], excludedConflicts: 4 });
  expect(s.state).toBe("conflict");
  expect(s.files).toEqual([".", "foo.txt", "src/一", "src/二"]);
  expect(s.excluded).toBe(4);
  expect(state({ excludedConflicts: 1 }).state).toBe("conflict");
});

test("truncated data, malformed endpoint and option-like IDs never become controls", () => {
  for (const data of ["", "[{", "null", "{}", "[{}]"]) expect(() => parseSessions(data)).toThrow();
  expect(() => state({ identifier: "--all" })).toThrow();
  expect(() => state({ alpha: {} })).toThrow();
  expect(parseSessions("[]")).toEqual([]);
});

function setup() {
  const calls: any[] = [];
  const fixture: any = { peer: { ...peer }, rows: [{ ...row }], commands: [], probe: "/bin/mutagen\n0.18.1\n" };
  const host = {
    hc: async () => ({ code: 0, stdout: JSON.stringify({ machines: [fixture.peer] }) }),
    exec: async (cmd: string, args: string[], options: any) => {
      calls.push([cmd, args, options]);
      if (cmd === "sh") return { code: fixture.probe ? 0 : 127, stdout: fixture.probe, stderr: "" };
      expect(cmd).toBe("env");
      expect(args.slice(0, 3)).toEqual(["MUTAGEN_DISABLE_AUTOSTART=1", "/bin/mutagen", "sync"]);
      const [op, selector] = args.slice(3);
      if (op === "list") return fixture.listError ?? { code: 0, stdout: JSON.stringify(fixture.rows) };
      fixture.commands.push([options.on, op, selector]);
      if (op === "pause" || op === "resume") fixture.rows[0].paused = op === "pause";
      return fixture.reply ?? { code: 0, stdout: "" };
    },
  };
  return { host, fixture, calls };
}

test("missing CLI, inactive daemon and unreachable peer are distinct, with no install or local fallback", async () => {
  const { host, fixture, calls } = setup();
  fixture.probe = "";
  expect((await inspect(host, null)).missing).toBe(true);
  expect(calls).toHaveLength(1);
  fixture.peer.state = "offline";
  expect((await inspect(host, "builder")).error).toContain("离线");
  expect((await inspect(host, "other")).error).toContain("未添加");
  expect(calls).toHaveLength(1);
  fixture.probe = "/bin/mutagen\n0.18.1\n";
  fixture.listError = { code: 1, stderr: "unable to connect to daemon" };
  const result = await inspect(host, null);
  expect(result.error).toContain("daemon");
  expect(result.version).toBe("0.18.1");
  expect(fixture.commands).toHaveLength(0);
});

test("pause, resume and flush operate on the exact ID and owning machine", async () => {
  const { host, fixture } = setup();
  let owner = await inspect(host, "builder");
  for (const [op, expected] of [["pause", "paused"], ["resume", "synced"], ["flush", "synced"]]) {
    owner = await control(host, owner, row.identifier, op, () => true);
    expect(owner.sessions[0].state).toBe(expected);
    expect(fixture.commands.at(-1)).toEqual(["builder", op, row.identifier]);
  }
  await control(host, await inspect(host, null), row.identifier, "flush", () => true);
  expect(fixture.commands.at(-1)).toEqual([null, "flush", row.identifier]);
});

test("rejects ambiguous names, stale sessions, changed owner and closing a view mid-check", async () => {
  const { host, fixture } = setup();
  fixture.rows.push({ ...row, identifier: "sync_2" });
  const owner = await inspect(host, "builder");
  expect(() => selectSession(owner, "app")).toThrow("不唯一");
  expect(() => selectSession(owner, "syn")).toThrow("找不到");
  expect(selectSession(owner, "sync_2").id).toBe("sync_2");
  await expect(control(host, owner, row.identifier, "resume", () => true)).rejects.toThrow();
  await expect(control(host, owner, row.identifier, "pause", () => false)).rejects.toThrow();
  fixture.rows.shift();
  await expect(control(host, owner, row.identifier, "pause", () => true)).rejects.toThrow("找不到");
  fixture.peer.id = "replacement";
  await expect(control(host, owner, "sync_2", "pause", () => true)).rejects.toThrow("身份");
  expect(fixture.commands).toHaveLength(0);
});

test("zero exit during conflicts and nonzero exit both fail the flush barrier", async () => {
  const { host, fixture } = setup();
  const owner = await inspect(host, null);
  fixture.rows[0].conflicts = [{ root: "demo.txt" }];
  await expect(control(host, owner, row.identifier, "flush", () => true)).rejects.toThrow("demo.txt");
  fixture.reply = { code: 1, stderr: "no permission" };
  await expect(control(host, owner, row.identifier, "flush", () => true)).rejects.toThrow("no permission");
});
