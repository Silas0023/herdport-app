import { View } from "gpui-kit";
import * as host from "herdr";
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
    if (!host.checking()) this.refresh(cx);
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
    this.pages.clear();
    this.owners = [];
    this.refresh(cx);
  }

  refresh(cx, quiet = false) {
    if (this.disposed || this.busy) return;
    this.timer?.cancel();
    if (!quiet) this.notice = this.error = null;
    const serial = ++this.serial;
    const selected = this.peer ? [null, this.peer] : [null];
    this.loading = true;
    if (!this.owners.length) this.owners = selected.map(on => ({ on, loading: true, sessions: [] }));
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
    if (this.busy || this.disposed) return;
    this.timer?.cancel();
    const serial = ++this.serial;
    this.loading = false;
    this.busy = session.name + " · " + action + "…";
    this.notice = this.error = null;
    cx.spawn(async cx => {
      try {
        const after = await control(host, owner, session.id, action, () => serial === this.serial);
        if (serial !== this.serial) return;
        this.owners = this.owners.map(o => o.on === owner.on ? after : o);
        this.notice = session.name + " · " + action + " 完成";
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

  render() { return render(this, host.theme()); }
}
