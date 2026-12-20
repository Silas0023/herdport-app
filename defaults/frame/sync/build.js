import { machine, output, errorText } from "./machines.js";
import { inspect, selectSession, control } from "./mutagen.js";

export const configPath = ".herdport/build.json";
const plain = s => typeof s === "string" && !/[\x00-\x1f\x7f\u2028-\u202e\u2066-\u2069]/.test(s);
const absolute = p => plain(p) && p.startsWith("/") && !p.startsWith("//");
const alias = s => typeof s === "string" && /^[a-z0-9][a-z0-9._-]{0,31}$/.test(s);
const fields = (o, allowed) => o && typeof o === "object" && !Array.isArray(o) &&
  Object.keys(o).every(key => allowed.includes(key));

export function parseProject(raw) {
  let spec;
  try { spec = JSON.parse(raw.replace(/^\uFEFF/, "")); } catch { throw new Error(configPath + " 不是有效的 JSON"); }
  if (!fields(spec, ["machine", "cwd", "argv", "flush"]) || !alias(spec.machine)) {
    throw new Error("请检查配置字段，machine 应为已添加的目标机器名");
  }
  if (!absolute(spec.cwd)) throw new Error("cwd 应为目标机器上的绝对路径");
  if (!Array.isArray(spec.argv) || !spec.argv.every(plain) || !spec.argv[0]?.trim() || spec.argv[0].startsWith("-")) {
    throw new Error("argv 应为非空字符串数组，首项为程序名，参数不能含控制字符");
  }
  const flush = spec.flush;
  if (flush !== undefined && (!fields(flush, ["on", "session"]) ||
      !plain(flush.session) || !flush.session.trim() || (flush.on != null && !alias(flush.on)))) {
    throw new Error("flush 需要 session，会话所在机器 on 可留空或填机器名");
  }
  return spec;
}

// Prefer an explicit project root, then the containing Git checkout. The folder
// picker already translates Windows paths; pasted drive paths need wslpath.
async function locate(host, on, folder) {
  let root = folder;
  if (on === null && host.settings().wsl && /^[A-Za-z]:[\\/]/.test(root)) {
    root = output(await host.exec("wslpath", ["-u", root], { timeout: 5000 }), "转换路径").replace(/\r?\n$/, "");
  }
  if (!absolute(root)) throw new Error("请指定项目根目录的绝对路径");
  const pathAt = p => p.replace(/\/+$/, "") + "/" + configPath;
  let path = pathAt(root);
  let raw = await host.readTextFile(path, { on });
  if (raw === null) {
    let git;
    try { git = await host.exec("git", ["rev-parse", "--show-toplevel"], { cwd: root, on, timeout: 5000 }); } catch {}
    const top = git?.code === 0 && git.stdout.replace(/\r?\n$/, "");
    if (absolute(top) && pathAt(top) !== path) {
      path = pathAt(top);
      raw = await host.readTextFile(path, { on });
    }
  }
  if (raw === null) throw new Error("未找到 " + path);
  return { path, raw };
}

export async function review(host, on, folder) {
  const source = await machine(host, on);
  const { path, raw } = await locate(host, on, folder);
  const spec = parseProject(raw);
  const target = await machine(host, spec.machine);
  const plan = { source, target, path, raw, spec };
  if (spec.flush) {
    const manager = spec.flush.on === undefined ? on : spec.flush.on;
    // Do not let a checkout trigger probes on unrelated machines.
    if (manager !== null && manager !== on && manager !== target.on) {
      throw new Error("管理同步的机器必须是本机、项目所在机器或编译目标");
    }
    const expected = manager === on ? source.id : manager === target.on ? target.id : null;
    const owner = await inspect(host, manager, expected);
    plan.sync = { owner };
    try { plan.sync.session = selectSession(owner, spec.flush.session); }
    catch (e) { plan.sync.error = errorText(e); }
  }
  return plan;
}

// Only this fixed wrapper is shell code. Project arguments stay separate argv
// elements, even with spaces or shell metacharacters. Hold the PTY open for a
// fast exit so the window has time to adopt it and the user can read the log.
const runner = [
  "trap ':' INT",
  '(trap - INT; exec "$@")',
  "result=$?",
  'printf "\\n[build] Exit code %d · Press Enter to close\\n" "$result"',
  "IFS= read -r answer",
  'exit "$result"',
].join("\n");

async function verify(host, plan) {
  const { source, target, path, raw } = plan;
  await machine(host, source.on, source.id);
  if (await host.readTextFile(path, { on: source.on }) !== raw) {
    throw new Error("编译配置已更改，请重新读取并确认");
  }
  await machine(host, target.on, target.id);
  if (!host.machines().some(m => m.name === target.on && m.layout === "ready")) {
    throw new Error(target.on + " 工作区尚不可用，请连接后重试");
  }
}

export async function launch(host, plan, flush, live) {
  await verify(host, plan);
  if (flush) {
    if (!plan.sync?.session) throw new Error(plan.sync?.error || "未指定同步会话");
    const { owner, session } = plan.sync;
    await control(host, owner, session.id, "flush", live);
    // A flush can update the configuration file itself.
    await verify(host, plan);
  }
  if (!live()) throw new Error("已取消");
  const { machine: on, cwd, argv } = plan.spec;
  // herdr.space is local to the target core. Omitting herdr.tab requests
  // a fresh tab instead of splitting or writing into an existing terminal.
  const space = host.spaces().find(s => s.machine === on && s.folder === cwd && s.id.startsWith(on + "/"));
  const label = space?.id.slice(on.length + 1) || "build:projects";
  const result = await host.hc(["run", "--json", "--bg", "--no-parent", "--on", on, "--cwd", cwd,
    "--label", "herdr.space=" + label, "--", "/bin/sh", "-c", runner, "build", ...argv]);
  const text = output(result, "启动编译");
  let address;
  try { address = JSON.parse(text).address; } catch {}
  if (typeof address !== "string" || !address.startsWith(on + "/") || !/^t[1-9][0-9a-z]*$/.test(address.slice(on.length + 1))) {
    throw new Error("无法确认新终端的地址，请先检查目标机器，避免重复编译");
  }
  return address;
}
