import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";

const source = readFileSync(new URL("../defaults/frame/remote/main.js", import.meta.url), "utf8");
const body = source.replace(/^import .*;\s*$/gm, "").replace("export default class Connect", "return class Connect");

function setup(files = false, deviceError = "") {
  const tasks: Promise<any>[] = [];
  const timers: Function[] = [];
  const calls: any[] = [];
  const saved: any = {};
  const peer = { id: "one", ip: "100.70.1.2", name: "test-box", online: true };
  const cx = {
    notify() {},
    focus_handle: () => ({ focus() {} }),
    spawn: (fn: Function) => { tasks.push(Promise.resolve(fn(cx))); },
    timer: { after: (_ms: number, cb: Function) => { timers.push(cb); return { cancel() {} }; } },
  };
  const input = { new() {
    let value = "";
    const listeners: Record<string, Function> = {};
    return { value: () => value, focus() {}, on: (k: string, f: Function) => listeners[k] = f,
      set_value(s: string) { value = s; listeners.change?.({}, cx); } };
  } };
  const added = { kind: "added", name: "box", id: "core-id", version: "1.0" };
  const status: any = { ...added, state: "connected", keeps_running_after_logout: null, logout_linger_user: "dev" };
  const host = {
    props: () => ({ from: files ? "transfer" : "settings", overlay: "test-overlay" }),
    closeOverlay: (_id: string) => {},
    shared: (k: string) => saved[k],
    setShared: (k: string, v: any) => { saved[k] = v; },
    async hc() { return { stdout: JSON.stringify({ machines: [status] }) }; },
    async remoteSetup(op: string, options: any) {
      calls.push([op, options]);
      if (op === "devices") {
        if (deviceError) {
          const error = deviceError;
          deviceError = "";
          throw new Error(error);
        }
        return { peers: [peer], display: "Test" };
      }
      if (op === "key" || op === "generate") return { public: op === "key" ? "" : "public test key" };
      if (op === "test") return options.fingerprint === "verified"
        ? { kind: "ready", route: "derp" } : { kind: "trust", fingerprint: "verified" };
      if (op === "add") return { kind: "install" };
      if (op === "install") return added;
      throw new Error(op);
    }
  };
  const Connect = new Function("View", "InputState", "host", body)(class {}, input, host);
  const view = new Connect();
  view.init(null, cx);
  const settle = async () => {
    while (tasks.length) await tasks.shift();
  };
  const choose = async () => {
    await settle();
    view.choose(peer, cx);
    await settle();
    view.user.set_value("dev");
    view.name.set_value("box");
  };
  const submit = async (op: string) => { view.submit(cx, op); await settle(); };
  return { view, cx, saved, status, timers, calls, choose, submit, settle };
}

test("a failed Tailscale probe shows its diagnostics and Refresh recovers without attempting SSH", async () => {
  const message = "Tailscale is not running.\n/opt/homebrew/bin/tailscale (exit 1)\nstdout  (empty)\nstderr  client stopped";
  const { view, calls, cx, settle } = setup(false, "\x60herdr.remoteSetup\x60: " + message);
  await settle();
  expect(view.error).toBe(message);
  expect(view.peers).toEqual([]);
  expect(view.busy).toBeNull();
  view.refresh(cx);
  await settle();
  expect(view.error).toBeNull();
  expect(view.peers.map((p: any) => p.id)).toEqual(["one"]);
  expect(calls.map(c => c[0])).toEqual(["devices", "devices"]);
});

test("the wizard waits for distinct trust and install decisions", async () => {
  const { view, cx, saved, calls, choose, submit, settle } = setup();
  await choose();
  expect(view.privateKey).toBe(false);
  view.readKey(cx, true);
  await settle();
  expect(view.privateKey).toBe(true);
  await submit("test");
  expect(view.result.kind).toBe("trust");
  await submit("install");
  expect(calls.at(-1)[0]).toBe("test");
  await submit("trust");
  expect(view.result.route).toBe("derp");
  expect(calls.at(-1)[1].endpoint.private_key).toBe(true);
  await submit("add");
  expect(view.result.kind).toBe("install");
  expect(saved).toEqual({});
  await submit("install");
  expect(saved["remote.startup"]).toEqual({ name: "box", id: "core-id" });
  expect(calls.map(c => c[0])).toEqual(["devices", "key", "generate", "test", "test", "add", "install"]);
});

test("editing a tested endpoint cancels consent, invalid users and ports never reach SSH", async () => {
  const { view, calls, choose, submit } = setup();
  await choose();
  await submit("test");
  await submit("trust");
  view.port.set_value("2222");
  await submit("add");
  expect(calls.at(-1)[0]).toBe("test");
  view.port.set_value("65536");
  await submit("test");
  view.port.set_value("22");
  view.user.set_value("-oProxyCommand=bad");
  await submit("test");
  expect(calls.length).toBe(4);
});

test("the linger hint requires a confirmed failure after the core has had time to try", async () => {
  const now = Date.now;
  let clock = 100;
  Date.now = () => clock;
  try {
    for (const protectedState of [true, false, null]) {
      const { view, cx, status, timers, settle } = setup();
      await settle();
      view.added = status;
      status.keeps_running_after_logout = false;
      view.watchLogout(cx);
      timers.shift()!(cx);
      await settle();
      expect(view.linger).toBeUndefined();
      clock += 31000;
      status.keeps_running_after_logout = protectedState;
      timers.shift()!(cx);
      await settle();
      expect(view.linger).toEqual(protectedState === false ? "sudo loginctl enable-linger -- dev" : undefined);
    }
  } finally { Date.now = now; }
});

test("a file-only session tests SFTP and never registers or installs a core", async () => {
  const { view, calls, choose, submit, saved } = setup(true);
  await choose();
  view.name.set_value("");
  await submit("test");
  await submit("trust");
  expect(calls.at(-1)[1].files).toBe(true);
  await submit("open");
  expect(saved["transfer.profiles"][0].endpoint.ip).toBe("100.70.1.2");
  expect(saved["remote.startup"]).toBeUndefined();
  expect(calls.map(c => c[0])).toEqual(["devices", "key", "test", "test"]);
});
