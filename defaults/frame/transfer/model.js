// Pure state helpers, shared by the desktop view and the script tests.
export const routeName = { direct: "Direct", peer_relay: "Peer relay", derp: "DERP relay", unknown: "Route unknown" };
export const relayed = r => r === "derp" || r === "peer_relay";
export const finished = p => ["done", "cancelled", "failed"].includes(p);
export const regular = e => e.kind === "file" || e.kind === "folder";
export const child = (pane, name) => pane.path + (pane.path.endsWith(pane.separator) ? "" : pane.separator) + name;
export const basename = path => path.split(/[\\/]/).filter(Boolean).pop() ?? path;

export function bytes(n) {
  if (n == null) return "—";
  if (n < 1024) return n + " B";
  const units = ["KiB", "MiB", "GiB", "TiB", "PiB"];
  let i = 0;
  n /= 1024;
  while (n >= 1024 && i + 1 < units.length) { n /= 1024; i++; }
  return n.toFixed(n < 10 ? 1 : 0) + " " + units[i];
}

export function speedLabel(job) {
  if (job.phase === "running") return bytes(job.speed) + "/s";
  if (job.phase === "done" && job.bytes > 0) return "Avg " + bytes(job.speed) + "/s";
  return "";
}

export function modified(sec) {
  if (sec == null) return "—";
  const d = new Date(sec * 1000);
  const pad = n => String(n).padStart(2, "0");
  return d.getFullYear() + "-" + pad(d.getMonth() + 1) + "-" + pad(d.getDate());
}

export function profiles(data, recent = []) {
  const all = data.profiles.map(p => ({ ...p, machine: true }));
  const same = (a, b) => a.peer === b.peer && a.ip === b.ip && a.port === b.port &&
    a.private_key === b.private_key && a.user === b.user;
  for (const item of recent) {
    if (item?.endpoint && !all.some(p => same(p.endpoint, item.endpoint))) all.push(item);
  }
  return all.flatMap(p => {
    const peer = data.peers.find(v => v.id === p.endpoint.peer && v.ip === p.endpoint.ip);
    return peer ? [{ ...p, peer, recent: Boolean(recent[0]?.endpoint && same(p.endpoint, recent[0].endpoint)) }] : [];
  });
}

export function visible(pane, hidden) {
  const needle = pane.filter.value().trim().toLowerCase();
  const rows = pane.entries.filter(e => (hidden || !e.name.startsWith(".")) && (!needle || e.name.toLowerCase().includes(needle)));
  if (pane.sort !== "name" || pane.desc) {
    rows.sort((a, b) => {
      if ((a.kind === "folder") !== (b.kind === "folder")) return a.kind === "folder" ? -1 : 1;
      const by = pane.sort === "name" ? 0 : (a[pane.sort] ?? 0) - (b[pane.sort] ?? 0);
      return ((by || (a.name.toLowerCase() < b.name.toLowerCase() ? -1 : 1)) * (pane.desc ? -1 : 1));
    });
  }
  return rows;
}

export function select(pane, name, mods = {}) {
  const multi = mods.control || mods.platform;
  const rows = pane.rows;
  if (mods.shift && pane.anchor != null) {
    const a = rows.findIndex(e => e.name === pane.anchor);
    const b = rows.findIndex(e => e.name === name);
    if (a >= 0 && b >= 0) {
      if (!multi) pane.selected.clear();
      for (const e of rows.slice(Math.min(a,b), Math.max(a,b)+1)) if (regular(e)) pane.selected.add(e.name);
      return;
    }
  }
  if (!multi) pane.selected.clear();
  if (multi && pane.selected.has(name)) pane.selected.delete(name);
  else pane.selected.add(name);
  pane.anchor = name;
}

export function dropTarget(e) {
  const b = e.bounds, p = e.local_position;
  if (!b || !p || p.x < 0 || p.y < 0 || p.x >= b.width || p.y >= b.height) return null;
  return p.x < b.width / 2 ? "local" : "remote";
}

export function percent(job) {
  if (job.phase === "done") return 100;
  const x = job.total ? job.bytes / job.total : job.items ? (job.completed + job.skipped) / job.items : 0;
  return Math.min(99, Math.floor(x * 100));
}

export function rowIndex(event, scrollY, zoom, rowHeight) {
  const y = event.local_position?.y;
  if (y == null || y < 0 || y >= event.bounds.height) return -1;
  return Math.floor((scrollY + y / zoom) / rowHeight);
}
