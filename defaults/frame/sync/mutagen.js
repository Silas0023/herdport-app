import { machine, output, errorText } from "./machines.js";

// Non-interactive hc/WSL shells and a Mac launched from Finder may miss
// Homebrew. Only accept absolute executable paths. No project input here.
const probe = [
  'for p in "$(command -v mutagen)" "$HOME/.local/bin/mutagen" /opt/homebrew/bin/mutagen /usr/local/bin/mutagen /home/linuxbrew/.linuxbrew/bin/mutagen; do',
  '  case "$p" in /*) if [ -f "$p" ] && [ -x "$p" ]; then printf "%s\\n" "$p"; exec "$p" version; fi ;; esac',
  'done',
  'exit 127',
].join("\n");

export const states = {
  synced: "已同步", syncing: "同步中", conflict: "冲突", offline: "对端离线", paused: "已暂停", error: "异常",
};

function endpoint(e) {
  if (typeof e?.path !== "string" || typeof e.connected !== "boolean") throw new Error("无法识别 Mutagen 端点");
  const user = e.user ? e.user + "@" : "";
  return e.host ? user + e.host + (e.port ? ":" + e.port : "") + ":" + e.path : e.path;
}

function problems(e) {
  const problem = e.scanProblems?.[0] || e.transitionProblems?.[0];
  if (problem) return (problem.path || ".") + " · " + problem.error;
  return e.excludedScanProblems || e.excludedTransitionProblems ? "存在未列出的扫描或写入错误" : null;
}

function session(s) {
  const id = s.identifier;
  if (!/^[A-Za-z0-9][A-Za-z0-9_-]+$/.test(id ?? "") || typeof id !== "string" ||
      typeof s.paused !== "boolean" || typeof s.status !== "string") throw new Error("无法识别 Mutagen 会话");
  const alpha = endpoint(s.alpha), beta = endpoint(s.beta);
  const files = new Set();
  for (const c of s.conflicts ?? []) {
    const changes = [...(c.alphaChanges ?? []), ...(c.betaChanges ?? [])];
    if (!changes.length) files.add(c.root || ".");
    for (const change of changes) files.add(change.path || c.root || ".");
  }
  const excluded = s.excludedConflicts ?? 0;
  const connected = s.alpha.connected && s.beta.connected && s.status !== "disconnected";
  const problem = s.lastError || problems(s.alpha) || problems(s.beta);
  const state = s.paused ? "paused"
    : !connected ? "offline"
    : files.size || excluded ? "conflict"
    : problem || s.status.startsWith("halted-") || s.status === "unknown" ? "error"
    : s.status === "watching" && s.successfulCycles > 0 && s.alpha.scanned !== false && s.beta.scanned !== false
      ? "synced" : "syncing";
  return { id, name: s.name || id, alpha, beta, state, status: s.status, problem,
    files: [...files].sort(), excluded, connected };
}

export function parseSessions(text) {
  let rows;
  try { rows = JSON.parse(text); } catch {}
  if (!Array.isArray(rows)) throw new Error("无法读取 Mutagen 的 JSON 会话列表，请检查版本或输出是否截断");
  return rows.map(session);
}

function cli(host, owner, args, timeout = 10000) {
  // Viewing a project must not start an inactive daemon (or its transports).
  return host.exec("env", ["MUTAGEN_DISABLE_AUTOSTART=1", owner.path, "sync", ...args], { on: owner.on, timeout });
}

export async function inspect(host, on, expectedId) {
  const owner = { on, sessions: [] };
  try {
    Object.assign(owner, await machine(host, on, expectedId));
    const probeResult = await host.exec("sh", ["-c", probe], { on, timeout: 6000 });
    if (probeResult.code === 127 && !probeResult.stdout && !probeResult.stderr) return { ...owner, missing: true };
    const [path, version] = output(probeResult, "检测 Mutagen").trim().split(/\r?\n/);
    if (!path.startsWith("/") || !version) throw new Error("无法确认 Mutagen 版本");
    Object.assign(owner, { path, version });
    const result = await cli(host, owner, ["list", "--template", "{{ json . }}"]);
    owner.sessions = parseSessions(output(result, "读取会话"));
  } catch (e) {
    owner.error = errorText(e);
  }
  return owner;
}

export function selectSession(owner, selector) {
  if (owner.missing) throw new Error((owner.on || "本机") + " 没有安装 Mutagen");
  if (owner.error) throw new Error(owner.error);
  const found = owner.sessions.filter(s => s.id === selector || s.name === selector);
  if (!found.length) throw new Error("找不到会话 " + selector);
  if (found.length !== 1) throw new Error("会话名不唯一，请使用完整 ID");
  return found[0];
}

// Use only a full identifier from a fresh listing on this daemon. In
// particular, an ambiguous name must never pause/flush multiple sessions.
export async function control(host, owner, id, action, live) {
  if (!["flush", "pause", "resume"].includes(action)) throw new Error("未知的同步操作");
  const fresh = await inspect(host, owner.on, owner.id);
  const s = selectSession(fresh, id);
  if (s.id !== id || fresh.path !== owner.path) throw new Error("会话或 Mutagen 已更改，请刷新");
  if (action === "resume" ? s.state !== "paused" : s.state === "paused") throw new Error("暂停状态已更改，请刷新");
  if (action === "flush" && !s.connected) throw new Error("对端离线，无法 flush");
  if (!live()) throw new Error("已取消");
  output(await cli(host, fresh, [action, id], action === "flush" ? 120000 : 30000), "mutagen sync " + action);
  const after = await inspect(host, owner.on, owner.id);
  const next = selectSession(after, id);
  // A zero exit status means a cycle finished. That cycle may have conflicts.
  if (next.id !== id || fresh.path !== after.path) throw new Error("会话或 Mutagen 已更改，请刷新");
  if ((action === "pause" && next.state !== "paused") || (action === "resume" && next.state === "paused")) {
    throw new Error("暂停状态未更新，请刷新");
  }
  if (action === "flush" && next.state !== "synced") {
    throw new Error("未确认同步完成 · " + states[next.state] + (next.files.length ? " · " + next.files[0] : ""));
  }
  return after;
}
