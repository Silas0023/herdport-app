import { expect, test } from "bun:test";
import { parseProject, review, launch } from "../defaults/frame/sync/build.js";

const always = () => true;
const config = {
  machine: "mac", cwd: "/Users/alice/My Project",
  argv: ["make", "test", "DATA=a b", "$(touch x); 'quoted'", "--machine", ""],
};
const endpoint = { connected: true, path: "/src" };
const row = { alpha: endpoint, beta: endpoint, identifier: "sync_1", name: "src", paused: false,
  successfulCycles: 1, status: "watching" };

function setup(spec: any = config) {
  const fixture: any = { raw: JSON.stringify(spec), root: "/src", layout: "ready", sessions: [row], calls: [],
    peers: [{ name: "mac", id: "target", state: "connected" }, { name: "dev", id: "source", state: "connected" }] };
  const ok = (stdout: string) => ({ code: 0, stdout, stderr: "" });
  const host = {
    settings: () => ({ wsl: "Ubuntu" }),
    machines: () => [{ name: "mac", layout: fixture.layout }],
    spaces: () => fixture.spaces ?? [],
    readTextFile: async (path: string, { on }: any) => {
      fixture.calls.push(["read", on, path]);
      return path === fixture.root + "/.herdport/build.json" ? fixture.raw : null;
    },
    hc: async (args: string[]) => {
      fixture.calls.push(["hc", ...args]);
      if (args[0] === "machine") return ok(JSON.stringify({ machines: fixture.peers }));
      return fixture.response ?? ok(JSON.stringify({ address: "mac/t12" }));
    },
    exec: async (cmd: string, args: string[], { on }: any) => {
      fixture.calls.push([cmd, on, ...args]);
      if (cmd === "wslpath") return ok("/mnt/f/test\n");
      if (cmd === "git") return ok(fixture.root + "\n");
      if (cmd === "sh") return fixture.missing ? { code: 127, stdout: "", stderr: "" } : ok("/usr/bin/mutagen\n0.18.1\n");
      if (cmd === "env" && args[3] === "list") return ok(JSON.stringify(fixture.sessions));
      if (cmd === "env" && args[3] === "flush") {
        fixture.onFlush?.();
        return fixture.flushResult ?? ok("");
      }
      throw new Error("Unexpected command");
    },
  };
  const runs = () => fixture.calls.filter((a: string[]) => a[0] === "hc" && a[1] === "run");
  const flushes = () => fixture.calls.filter((a: string[]) => a[0] === "env" && a[5] === "flush");
  return { host, fixture, runs, flushes };
}

test("the project schema rejects bad targets, shell strings, unknown fields and invisible controls", () => {
  expect(parseProject(JSON.stringify(config))).toEqual(config);
  expect(parseProject("\uFEFF" + JSON.stringify(config))).toEqual(config);
  expect(() => parseProject("invalid")).toThrow("JSON");
  for (const fields of [
    { machine: null }, { machine: "-v" }, { machine: "root@host" }, { cwd: "." }, { cwd: "//other/f" },
    { argv: [] }, { argv: ["", "test"] }, { argv: ["--bad"] }, { argv: "make" }, { argv: ["make", 3] },
    { argv: ["echo", "a\nb"] }, { argv: ["echo", "a\u202eb"] }, { argv: ["echo", "\0"] },
    { flush: true }, { flush: {} }, { flush: { session: "x", on: "" } }, { flsuh: "typo" },
  ]) expect(() => parseProject(JSON.stringify({ ...config, ...fields }))).toThrow();
});

test("reviewing a local folder translates Windows paths, finds the Git root and never starts work", async () => {
  const { host, fixture, runs } = setup();
  const plan = await review(host, null, "F:\\test");
  expect(plan.path).toBe("/src/.herdport/build.json");
  expect(fixture.calls[0]).toEqual(["wslpath", undefined, "-u", "F:\\test"]);
  expect(fixture.calls[1]).toEqual(["read", null, "/mnt/f/test/.herdport/build.json"]);
  expect(fixture.calls[2]).toEqual(["git", null, "rev-parse", "--show-toplevel"]);
  expect(runs()).toHaveLength(0);
  fixture.raw = null;
  await expect(review(host, "dev", "/src")).rejects.toThrow("未找到");
  await expect(review(host, "dev", "F:\\test")).rejects.toThrow("绝对路径");
});

test("hc run uses only the configured peer, with no command interpolation and a new adoptable pane", async () => {
  const { host, fixture, runs } = setup();
  const plan = await review(host, "dev", "/src");
  expect(fixture.calls.find(([cmd]: any) => cmd === "read")[1]).toBe("dev");
  expect(await launch(host, plan, false, always)).toBe("mac/t12");
  const args = runs()[0].slice(1);
  expect(args.slice(0, 13)).toEqual(["run", "--json", "--bg", "--no-parent", "--on", "mac",
    "--cwd", config.cwd, "--label", "herdr.space=build:projects", "--", "/bin/sh", "-c"]);
  expect(args[13]).toContain('exec "$@"');
  expect(args[13]).not.toContain("touch");
  expect(args[13]).toContain("Exit code");
  expect(args.slice(15)).toEqual(config.argv);
  expect(fixture.calls.some((a: any) => ["sh", "env"].includes(a[0]))).toBe(false);
  fixture.spaces = [{ machine: "mac", folder: config.cwd, id: "mac/sp1" }];
  await launch(host, plan, false, always);
  expect(runs()[1]).toContain("herdr.space=sp1");
});

test("an unregistered, changed or offline machine, stale file, unavailable layout or closed view prevents launch", async () => {
  const { host, fixture, runs } = setup();
  const plan = await review(host, "dev", "/src");
  await expect(review(host, "unknown", "/src")).rejects.toThrow("未添加");
  fixture.peers[0].state = "offline";
  await expect(launch(host, plan, false, always)).rejects.toThrow("离线");
  fixture.peers[0].state = "connected";
  for (const p of fixture.peers) {
    const id = p.id;
    p.id = "changed";
    await expect(launch(host, plan, false, always)).rejects.toThrow("身份");
    p.id = id;
  }
  fixture.layout = "loading";
  await expect(launch(host, plan, false, always)).rejects.toThrow("工作区");
  fixture.layout = "ready";
  await expect(launch(host, plan, false, () => false)).rejects.toThrow("取消");
  fixture.raw = JSON.stringify({ ...config, argv: ["unexpected"] });
  await expect(launch(host, plan, false, always)).rejects.toThrow("更改");
  expect(runs()).toHaveLength(0);
});

test("a flush is optional and pinned to a specific daemon and full identifier", async () => {
  for (const on of [null, "mac", undefined]) {
    const { host, runs, flushes } = setup({ ...config, flush: { on, session: "src" } });
    const plan = await review(host, "dev", "/src");
    expect(flushes()).toHaveLength(0);
    await launch(host, plan, true, always);
    expect(flushes()[0][1]).toBe(on === undefined ? "dev" : on);
    expect(flushes()[0].at(-1)).toBe("sync_1");
    expect(runs()).toHaveLength(1);
    await launch(host, plan, false, always);
    expect(flushes()).toHaveLength(1);
    expect(runs()).toHaveLength(2);
  }
});

test("a missing CLI blocks a requested flush without installing anything or starting the build", async () => {
  const { host, fixture, runs } = setup({ ...config, flush: { session: "src" } });
  fixture.missing = true;
  const plan = await review(host, null, "/src");
  expect(plan.sync?.error).toContain("Mutagen");
  await expect(launch(host, plan, true, always)).rejects.toThrow("Mutagen");
  expect(runs()).toHaveLength(0);
  await launch(host, plan, false, always);
  expect(runs()).toHaveLength(1);
});

test("never run on conflict, failed flush, renamed session ID or file and identity changes during flush", async () => {
  for (const edit of [
    (f: any) => { f.sessions = [{ ...row, conflicts: [{ root: "src/main" }] }]; },
    (f: any) => { f.flushResult = { code: 1, stderr: "timeout" }; },
    (f: any) => { f.sessions = [{ ...row, identifier: "sync_other" }]; },
    (f: any) => { f.raw += " "; },
    (f: any) => { f.peers[0].id = "new-target"; },
    (f: any) => { f.sessions = [{ ...row, paused: true }]; },
  ]) {
    const { host, fixture, runs } = setup({ ...config, flush: { session: "src" } });
    const plan = await review(host, null, "/src");
    fixture.onFlush = () => edit(fixture);
    await expect(launch(host, plan, true, always)).rejects.toThrow();
    expect(runs()).toHaveLength(0);
  }
});

test("does not probe unrelated machines or focus unconfirmed output addresses", async () => {
  const { host, fixture, runs } = setup({ ...config, flush: { session: "src", on: "dev" } });
  await expect(review(host, null, "/src")).rejects.toThrow("管理同步");
  expect(fixture.calls.some((a: any) => a[0] === "sh")).toBe(false);
  fixture.raw = JSON.stringify(config);
  const plan = await review(host, null, "/src");
  fixture.response = { code: 1, stderr: JSON.stringify({ error: { message: "bad cwd" } }) };
  await expect(launch(host, plan, false, always)).rejects.toThrow("bad cwd");
  fixture.response = { code: 0, stdout: '{"address":"other/t1"}' };
  await expect(launch(host, plan, false, always)).rejects.toThrow("地址");
  expect(runs()).toHaveLength(2);
});
