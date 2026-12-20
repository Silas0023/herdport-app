// Match the registered core, not just its nickname. A removed/renamed peer
// must never turn a remote operation into an operation on this computer.
export function output(result, action) {
  if (result.code === 0) return result.stdout;
  const text = (result.stderr || result.stdout || "").trim();
  let detail;
  try { detail = JSON.parse(text)?.error?.message; } catch {}
  throw new Error(action + " 失败 · " + (detail || text || "exit " + result.code).slice(0, 600));
}

export async function machine(host, on, expectedId) {
  if (on === null) return { on, id: null };
  if (!on || typeof on !== "string" || on.startsWith("-")) throw new Error("请选择已添加的机器");
  const result = await host.hc(["machine", "ls", "--json"]);
  const peers = JSON.parse(output(result, "读取机器")).machines;
  const peer = peers.find(m => m.name === on && !m.temporary);
  if (!peer) throw new Error(on + " 未添加或已移除");
  if (expectedId && peer.id !== expectedId) throw new Error(on + " 的身份已更改，请重新检查");
  if (!peer.id || !["connected", "online"].includes(peer.state)) {
    throw new Error(on + " 对端离线或尚未连接 · " + (peer.state ?? "unknown"));
  }
  return { on, id: peer.id };
}

export const errorText = e => String(e?.message || e || "请求失败").replace(/^Error:\s*/, "");
