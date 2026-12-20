import { View } from "gpui-kit";
import { InputState } from "gpui-base";
import * as host from "herdr";
import { review, launch } from "./build.js";
import { errorText } from "./machines.js";
import { control, inspect } from "./mutagen.js";
import { render } from "./view.js";

export default class Sync extends View {
  init(_props, cx) {
    this.handle = cx.focus_handle();
    this.handle.focus();
    const props = host.props() ?? {};
    const active = host.spaces().find(s => s.active);
    this.peer = props.machine === undefined ? active?.machine ?? null : props.machine;
    this.local = host.settings().wsl ? "本机 · " + host.settings().wsl : "本机";
    this.owners = [];
    this.serial = 0;
    this.pages = new Map();
    this.page = props.page === "build" ? "build" : "sync";
    this.root = InputState.new({ placeholder: "项目根目录的绝对路径" });
    this.root.on("focus", (_e, cx) => { this.focused = true; cx.notify(); });
    this.root.on("blur", (_e, cx) => { this.focused = false; cx.notify(); });
    this.root.on("change", (_e, cx) => {
      if (this.root.value() !== this.requested && !this.busy) this.invalidate(cx);
    });
    this.root.on("submit", (_e, cx) => this.load(cx));
    if (host.checking()) return;
    if (this.page === "build") this.project(this.peer, cx, props.root);
    else this.refresh(cx);
  }

  close() {
    this.disposed = true;
    this.serial++;
    this.timer?.cancel();
  }

  dismiss() {
    if (this.busy) return;
    this.close();
    host.closeOverlay(host.props().overlay);
    if (host.props().from === "settings") host.run("app.settings", { section: "machines" });
  }

  machines() {
    const names = host.machines().map(m => m.name).filter(Boolean);
    return [null, ...new Set(this.peer ? [this.peer, ...names] : names)];
  }

  choose(on, cx) {
    if (this.busy) return;
    this.peer = on;
    this.refresh(cx);
  }

  refresh(cx, quiet = false) {
    if (this.disposed || this.busy || this.page !== "sync") return;
    this.timer?.cancel();
    if (!quiet) this.notice = this.error = null;
    const serial = ++this.serial;
    const selected = this.peer ? [null, this.peer] : [null];
    this.loading = true;
    if (this.owners.length !== selected.length || selected.some((on, i) => this.owners[i].on !== on)) {
      this.owners = selected.map(on => ({ on, loading: true, sessions: [] }));
      this.pages.clear();
    }
    cx.spawn(async cx => {
      await Promise.all(selected.map(async (on, i) => {
        const owner = await inspect(host, on);
        if (serial !== this.serial) return;
        this.owners[i] = owner;
        cx.notify();
      }));
      if (serial !== this.serial) return;
      this.loading = false;
      this.timer = cx.timer.after(8000, cx => this.refresh(cx, true));
      cx.notify();
    });
    cx.notify();
  }

  act(owner, session, action, cx) {
    if (this.busy || this.disposed || this.page !== "sync" || !this.owners.includes(owner)) return;
    this.timer?.cancel();
    const serial = ++this.serial;
    this.loading = false;
    const label = { pause: "暂停", resume: "恢复", flush: "Flush" }[action];
    this.busy = session.name + " · " + label + "…";
    this.notice = this.error = null;
    cx.spawn(async cx => {
      try {
        const after = await control(host, owner, session.id, action, () => serial === this.serial);
        if (serial !== this.serial) return;
        this.owners = this.owners.map(o => o.on === owner.on ? after : o);
        this.notice = session.name + " · " + label + "完成";
      } catch (e) {
        this.error = errorText(e);
      } finally {
        if (serial === this.serial) {
          this.busy = null;
          this.refresh(cx, true);
        }
      }
    });
    cx.notify();
  }

  invalidate(cx) {
    this.timer?.cancel();
    this.serial++;
    this.loading = false;
    this.plan = this.address = this.notice = this.error = this.requested = null;
    cx.notify();
  }

  switchPage(page, cx) {
    if (this.busy || this.page === page) return;
    this.invalidate(cx);
    this.page = page;
    if (page === "build") this.project(this.peer, cx);
    else this.refresh(cx);
  }

  project(on, cx, root) {
    if (this.busy) return;
    this.invalidate(cx);
    this.peer = on;
    const spaces = host.spaces().filter(s => s.machine === on);
    const active = spaces.find(s => s.active);
    const space = active || spaces[0];
    const tabs = new Set(space?.tabs?.map(tab => tab.id));
    const folder = (active && host.focused()?.cwd) || host.panes().find(p => tabs.has(p.tab) && p.cwd)?.cwd || space?.folder;
    this.root.set_value(root || folder || "");
    if (this.root.value()) this.load(cx);
  }

  browse(cx) {
    if (this.busy || this.peer !== null) return;
    this.busy = "选择项目…";
    const serial = ++this.serial;
    cx.spawn(async cx => {
      let folder;
      try { folder = await host.pickFolder({ prompt: "选择项目根目录" }); }
      catch (e) { this.error = errorText(e); }
      if (serial !== this.serial) return;
      this.busy = null;
      if (folder) this.project(null, cx, folder);
      cx.notify();
    });
    cx.notify();
  }

  load(cx) {
    if (this.busy || this.page !== "build" || this.disposed) return;
    this.invalidate(cx);
    const serial = this.serial;
    const folder = this.requested = this.root.value();
    this.loading = true;
    cx.spawn(async cx => {
      try {
        const plan = await review(host, this.peer, folder);
        if (serial !== this.serial) return;
        this.plan = plan;
        this.flush = Boolean(plan.sync);
      } catch (e) {
        if (serial === this.serial) this.error = errorText(e);
      } finally {
        if (serial === this.serial) { this.loading = false; cx.notify(); }
      }
    });
    cx.notify();
  }

  build(cx) {
    const plan = this.plan;
    if (!plan || this.busy || this.address || this.disposed || this.root.value() !== this.requested) return;
    const serial = ++this.serial;
    const live = () => serial === this.serial;
    this.error = null;
    this.busy = this.flush ? "核对配置并等待同步完成…" : "核对配置并启动编译…";
    cx.spawn(async cx => {
      try {
        const address = await launch(host, plan, this.flush, live);
        if (!live()) return;
        this.address = address;
        this.focusBuild(cx);
      } catch (e) {
        if (!live()) return;
        this.error = errorText(e);
        this.busy = null;
      }
      cx.notify();
    });
    cx.notify();
  }

  // The terminal event and the machine's layout arrive independently.
  // Retry only focus. Never submit another build when adoption is delayed.
  focusBuild(cx, until = Date.now() + 15000) {
    if (this.disposed || !this.address) return;
    const pane = host.panes().find(p => p.terminal === this.address);
    if (pane) {
      const project = this.plan.spec.cwd.split("/").filter(Boolean).pop() || this.peer;
      host.run("tab.rename", { id: pane.tab, name: "编译 · " + project });
      host.run("pane.focus", { terminal: this.address });
      this.close();
      host.closeOverlay(host.props().overlay);
      return;
    }
    this.error = null;
    if (Date.now() < until) {
      this.busy = "正在打开终端 " + this.address + "…";
      this.timer = cx.timer.after(200, cx => this.focusBuild(cx, until));
    } else {
      this.busy = null;
      this.error = "已启动 " + this.address + "，仍在等待窗格。可重试定位，无需重新编译。";
    }
    cx.notify();
  }

  render() { return render(this, host.theme()); }
}
