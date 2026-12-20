// A built-in frame keeps file access private to this window. Jobs belong to the
// desktop process and remain visible after closing and reopening the frame.
import { View } from "gpui-kit";
import { InputState, VirtualListScrollHandle } from "gpui-base";
import * as host from "herdr";
import { basename, child, dropTarget, finished, profiles, regular, relayed, select, visible } from "./model.js";
import { render } from "./view.js";

const call = Reflect.get(host, "fileTransfer");
const error = e => String(e?.message || e || "Operation failed.").replace(/^Error:\s*/, "").replace(/^\x60herdr\.fileTransfer\x60:\s*/, "");
const pane = side => ({ side, path: "", separator: "/", entries: [], rows: [], selected: new Set(), sort: "name",
  desc: false, anchor: null, request: 0, drives: [], busy: false, error: null });
const prepared = p => Boolean(p.path && !p.busy && !p.error && p.address.value() === p.path);
const recent = () => host.shared("transfer.profiles") ?? [];
const selection = p => [...p.selected].map(name => child(p, name));

export default class Transfer extends View {
  init(_props, cx) {
    this.handle = cx.focus_handle();
    this.handle.focus();
    this.local = pane("local");
    this.remote = pane("remote");
    this.panes = [this.local, this.remote];
    this.windows = host.window()?.platform === "windows";
    this.localTitle = this.windows ? "Windows" : host.window()?.platform === "macos" ? "Mac" : "Local";
    this.active = this.local;
    this.options = [];
    this.jobs = [];
    this.hidden = false;
    this.conflict = "skip";
    this.latest = recent()[0]?.stamp;
    for (const p of this.panes) {
      p.scroll = VirtualListScrollHandle.new();
      p.address = this.input("Enter a folder path", cx => this.load(p, p.address.value(), cx));
      p.filter = this.input("Filter by name", null, () => this.filter(p, true));
    }
    this.name = this.input("Name", cx => this.submit(cx));
    if (typeof call !== "function" || host.checking()) return;
    this.load(this.local, host.shared("transfer.local") || "", cx);
    this.targets(cx);
    this.poll(cx);
  }

  input(placeholder, submit, change) {
    const field = InputState.new({ placeholder });
    if (submit) field.on("submit", (_e, cx) => submit(cx));
    field.on("focus", (_e, cx) => { this.focused = field; cx.notify(); });
    field.on("blur", (_e, cx) => { if (this.focused === field) this.focused = null; cx.notify(); });
    field.on("change", (_e, cx) => { change?.(); cx.notify(); });
    return field;
  }

  close() { this.disposed = true; this.timer?.cancel(); }
  dismiss() { if (!this.submitting) host.closeOverlay(host.props().overlay); }

  get locked() { return Boolean(this.prompt || this.submitting); }
  get busy() { return this.jobs.some(j => !finished(j.phase)); }
  get ready() { return this.panes.every(prepared) && Boolean(this.target); }

  targets(cx, handoff = false) {
    if (this.finding) return;
    this.finding = true;
    this.findError = null;
    cx.spawn(async cx => {
      try {
        const data = await call("targets");
        if (this.disposed) return;
        const saved = recent();
        this.options = profiles(data, saved);
        this.latest = saved[0]?.stamp;
        this.findError = data.warning;
        const machine = host.spaces().find(s => s.active)?.machine;
        const next = handoff ? this.options.find(p => p.recent) :
          this.options.find(p => p.machine && p.name === machine);
        if (next && next.peer.online && (handoff || !this.target)) this.choose(next, cx);
        else if (!this.target) this.picking = true;
      } catch (e) { this.findError = error(e); this.picking = true; }
      finally { this.finding = false; cx.notify(); }
    });
    cx.notify();
  }

  connect() {
    if (this.locked) return;
    host.openOverlay({ mod: "frame-remote", kind: "dialog", modal: true, width: 660, props: { from: "transfer" } });
  }

  choose(option, cx) {
    if (this.locked || !option?.peer.online) return;
    this.target = option;
    this.picking = false;
    this.remote.path = "";
    this.remote.rows = this.remote.entries = [];
    this.remote.address.set_value("");
    this.remote.filter.set_value("");
    this.filter(this.remote, true);
    this.load(this.remote, "", cx);
  }

  location(p) {
    return p === this.local ? { side: "local", path: p.path } :
      { side: "remote", path: p.path, endpoint: this.target?.endpoint };
  }

  filter(p, reset = false) {
    p.rows = visible(p, this.hidden);
    if (reset) { p.anchor = null; p.selected.clear(); p.scroll.scroll_to_item(0); }
  }

  load(p, path, cx, quiet = false) {
    if (this.locked || (p === this.remote && !this.target)) return;
    const seq = ++p.request;
    const location = { ...this.location(p), path };
    p.busy = true;
    p.error = null;
    this.drag = null;
    this.drives = false;
    cx.spawn(async cx => {
      try {
        const result = await call("list", { location });
        if (this.disposed || seq !== p.request) return;
        const changed = p.path !== result.path;
        Object.assign(p, result);
        if (p === this.remote) this.target.peer = result.peer;
        else if (changed) host.setShared("transfer.local", p.path);
        p.address.set_value(p.path);
        if (changed) p.filter.set_value("");
        this.filter(p, true);
      } catch (e) {
        if (seq === p.request) p.error = error(e);
      } finally {
        if (seq === p.request) p.busy = false;
        cx.notify();
      }
    });
    if (!quiet) cx.notify();
  }

  sort(p, key, cx) {
    if (this.locked) return;
    p.desc = p.sort === key ? !p.desc : key !== "name";
    p.sort = key;
    this.filter(p);
    cx.notify();
  }

  press(p, entry, event, cx) {
    if (this.locked || p.busy || !regular(entry)) return;
    this.active = p;
    this.handle.focus();
    const mods = event.modifiers || {};
    const keep = p.selected.has(entry.name) && !mods.shift && !mods.control && !mods.platform;
    if (!keep) select(p, entry.name, mods);
    this.drag = { pane: p, entry, event, paths: selection(p), start: event.position, over: null };
    cx.notify();
  }

  click(p, entry, event, cx) {
    if (this.locked || p.busy || !regular(entry)) return;
    if (event.click_count === 2 && entry.kind === "folder") return this.load(p, child(p, entry.name), cx);
    const mods = event.modifiers || {};
    if (!mods.shift && !mods.control && !mods.platform) select(p, entry.name);
    cx.notify();
  }

  move(event, cx) {
    const d = this.drag;
    if (!d) return;
    if (event.pressed_button !== "left") { this.drag = null; cx.notify(); return; }
    if (!d.moved && Math.hypot(event.position.x - d.start.x, event.position.y - d.start.y) < 5) return;
    const side = dropTarget(event);
    if (d.moved && side === d.over) return;
    d.moved = true;
    d.over = side;
    cx.notify();
  }

  release(event, cx) {
    const d = this.drag;
    this.drag = null;
    if (!d) return;
    const to = dropTarget(event);
    if (!d.moved) {
      if (to === d.pane.side) this.click(d.pane, d.entry, d.event, cx);
      return;
    }
    if (to && to !== d.pane.side) this.review(d.pane, cx, d.paths);
    cx.notify();
  }

  review(from, cx, paths = selection(from)) {
    if (this.locked || !paths.length) return;
    if (!this.target || this.picking || !prepared(this.remote) || (from === this.remote && !prepared(this.local))) {
      this.notice = "Choose a connected device and open the destination folder first.";
      cx.notify();
      return;
    }
    const upload = from === this.local;
    const direction = upload ? "upload" : "download";
    const destination = (upload ? this.remote : this.local).path;
    const { endpoint, peer, name } = this.target;
    // A decision to replace files never carries over to a later drag.
    this.conflict = "skip";
    this.notice = null;
    this.prompt = { action: "start", title: (upload ? "Upload to " + name : "Download from " + name),
      summary: paths.length === 1 ? basename(paths[0]) : paths.length + " selected items", route: peer.route,
      data: { direction, endpoint, sources: paths, destination, allow_relay: relayed(peer.route) } };
    this.handle.focus();
    cx.notify();
  }

  edit(p, action, cx) {
    if (this.locked || this.busy || !prepared(p)) return;
    const names = [...p.selected];
    if ((action === "rename" && names.length !== 1) || (action === "delete" && !names.length)) return;
    const location = this.location(p);
    const title = { newFile: "New file", newFolder: "New folder", rename: "Rename", delete: "Delete permanently?" }[action];
    this.prompt = { action, title, pane: p, data: { location, names, from: names[0] } };
    const pending = this.prompt;
    this.notice = null;
    if (action === "delete") {
      pending.loading = true;
      cx.spawn(async cx => {
        try { pending.preview = await call("previewDelete", pending.data); }
        catch (e) { pending.error = error(e); }
        finally { pending.loading = false; cx.notify(); }
      });
    } else {
      const value = action === "rename" ? names[0] : "";
      this.name.set_value(value);
      if (value) this.name.set_selected_range({ start: 0, end: value.length });
      this.name.focus();
    }
    cx.notify();
  }

  cancelPrompt(cx) {
    if (this.submitting) return;
    this.prompt = null;
    this.handle.focus();
    if (this.refresh) this.reloadDestination(cx);
    cx.notify();
  }

  submit(cx) {
    const prompt = this.prompt;
    if (!prompt || prompt.loading || this.submitting) return;
    const { action, data, pane } = prompt;
    if (action === "start") data.conflict = this.conflict;
    else if (action === "delete") {
      if (!prompt.preview || prompt.error) return;
      data.confirm = prompt.preview.fingerprint;
    } else {
      data.name = this.name.value();
      if (!data.name.trim()) { prompt.error = "Enter a name."; cx.notify(); return; }
    }
    this.submitting = true;
    prompt.error = null;
    cx.spawn(async cx => {
      try {
        const result = await call(action, data);
        this.prompt = null;
        this.submitting = false;
        this.handle.focus();
        if (action === "start") {
          this.expanded = true;
          this.track = result.id;
          this.poll(cx);
        } else this.load(pane, pane.path, cx);
      } catch (e) { prompt.error = error(e); }
      finally { this.submitting = false; cx.notify(); }
    });
    cx.notify();
  }

  command(action, id, cx) {
    cx.spawn(async cx => {
      try {
        const result = await call(action, { id });
        if (result.id) this.track = result.id;
        this.poll(cx);
      }
      catch (e) { this.notice = error(e); cx.notify(); }
    });
  }

  reloadDestination(cx) {
    if (this.locked || this.busy) return;
    const refresh = this.refresh;
    this.refresh = null;
    for (const p of this.panes) {
      if (p.path && refresh?.has(p.side) && !p.busy) this.load(p, p.path, cx, true);
    }
  }

  poll(cx) {
    if (this.disposed) return;
    if (this.polling) { this.pollAgain = true; return; }
    this.pollAgain = false;
    this.timer?.cancel();
    this.polling = true;
    cx.spawn(async cx => {
      try {
        const next = await call("jobs");
        for (const job of next) {
          if (finished(job.phase) && (job.id === this.track || this.jobs.some(j => j.id === job.id && !finished(j.phase)))) {
            (this.refresh ??= new Set()).add(job.direction === "upload" ? "remote" : "local");
          }
        }
        if (next.some(j => j.id === this.track)) this.track = null;
        this.jobs = next;
        this.reloadDestination(cx);
      } catch (e) { this.notice = error(e); this.track = null; }
      finally {
        this.polling = false;
        if (!this.disposed) {
          if (this.busy || this.track || this.pollAgain) this.timer = cx.timer.after(300, cx => this.poll(cx));
          cx.notify();
        }
      }
    });
  }

  key(e, cx) {
    if (e.key === "escape") {
      if (this.prompt) this.cancelPrompt(cx);
      else if (this.picking && this.target) { this.picking = false; cx.notify(); }
      else this.dismiss();
    } else if (this.locked || this.focused || (this.picking && this.active === this.remote)) return;
    else if (e.key === "a" && (e.modifiers.control || e.modifiers.platform)) {
      this.active.selected = new Set(this.active.rows.filter(regular).map(e => e.name));
      cx.notify();
    } else if (e.key === "f2") this.edit(this.active, "rename", cx);
    else if (e.key === "delete") this.edit(this.active, "delete", cx);
    else if (e.key === "backspace" && this.active.parent) this.load(this.active, this.active.parent, cx);
    else if (e.key === "enter" && this.active.selected.size === 1) {
      const name = [...this.active.selected][0];
      if (this.active.rows.find(e => e.name === name)?.kind === "folder") this.load(this.active, child(this.active, name), cx);
    } else return;
    cx.stop_propagation();
  }

  render(cx) {
    const latest = recent()[0];
    if (latest?.stamp && latest.stamp !== this.latest && !this.finding && !this.locked) {
      this.latest = latest.stamp;
      cx.timer.after(0, cx => this.targets(cx, true));
    }
    return render(this, host.theme(), host.settings().zoom, cx);
  }
}
