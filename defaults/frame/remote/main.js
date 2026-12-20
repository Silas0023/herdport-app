// This frame has a private desktop service. Peer selection never accepts an arbitrary address.
import { View, div, svg } from "gpui-kit";
import { v_flex, h_flex, InputState, Input } from "gpui-base";
import * as host from "herdr";

const call = Reflect.get(host, "remoteSetup");
const icon = (name) => svg("mods/workspace-chrome/" + name + ".svg");
const route = { direct: "Direct", derp: "DERP relay", peer_relay: "Peer relay", unknown: "Route not yet known" };
const message = e => String(e?.message || e || "The request failed.").replace(/^Error:\s*/, "").replace(/^\x60herdr\.remoteSetup\x60:\s*/, "");
const caption = (t, text) => div().text_size(12).line_height("17px").text_color(t.muted).child(text);
const button = (t, id, label, click, primary = false) =>
  div().id("remote-" + id).role("button").accessibility_label(label)
    .h(32).px(13).flex_none().flex().items_center().justify_center().rounded(7).text_size(12.5).font_medium()
    .bg(primary ? t.accent : t.raised).text_color(primary ? t.accent_foreground : t.foreground)
    .when(Boolean(click), el => el.cursor_pointer().hover(s => s.opacity(0.83)).on_click(click))
    .when(!click, el => el.opacity(0.5)).child(label);

function input(t, field, focused) {
  return Input.new(field).w_full().h(34).px(10).items_center().rounded(7).border_1()
    .border_color(focused ? t.accent : t.input).bg(t.background).text_size(13).text_color(t.foreground);
}

function validName(value) {
  return /^[a-z0-9][a-z0-9._-]{0,31}$/.test(value) && !/^t[1-9][0-9bcdfghjkmnpqrstvwxyz]*$/.test(value);
}

export default class Connect extends View {
  init(_props, cx) {
    this.handle = cx.focus_handle();
    this.handle.focus();
    this.files = host.props?.()?.from === "transfer";
    this.query = this.field("Filter devices by name or address", true);
    this.user = this.field("SSH user");
    this.port = this.field("22");
    this.name = this.field("Machine name");
    this.port.set_value("22");
    this.peers = [];
    this.default = !host.shared("remote.startup")?.id;
    this.brand = "SSH";
    this.serial = 0;
    this.refresh(cx);
  }

  field(placeholder, filter = false) {
    const value = InputState.new({ placeholder });
    value.on("focus", (_e, cx) => { this.focused = value; cx.notify(); });
    value.on("blur", (_e, cx) => { if (this.focused === value) this.focused = null; cx.notify(); });
    value.on("change", (_e, cx) => {
      if (!filter) this.reset();
      cx.notify();
    });
    return value;
  }

  reset() {
    this.result = null;
    this.error = null;
    this.copied = null;
  }

  task(cx, label, work) {
    if (this.busy || typeof call !== "function") return;
    this.busy = label;
    this.error = null;
    const seq = ++this.serial;
    cx.spawn(async cx => {
      try {
        await work(cx);
      } catch (e) {
        if (this.serial === seq) this.error = message(e);
      } finally {
        if (this.serial === seq) this.busy = null;
        cx.notify();
      }
    });
    cx.notify();
  }

  refresh(cx) {
    this.reset();
    this.peers = [];
    this.task(cx, "Reading devices…", async () => {
      const data = await call("devices");
      this.peers = data.peers;
      this.brand = data.display;
    });
  }

  choose(peer, cx) {
    if (this.busy || !peer.online) return;
    this.peer = peer;
    const name = peer.name.toLowerCase().replace(/[^a-z0-9._-]/g, "-").replace(/^[^a-z0-9]+/, "").slice(0, 32);
    this.name.set_value(validName(name) ? name : ("vps-" + name).slice(0, 32));
    this.reset();
    this.user.focus();
    this.readKey(cx, false);
  }

  readKey(cx, create) {
    this.reset();
    this.task(cx, create ? "Creating key…" : "Checking local key…", async () => {
      this.key = await call(create ? "generate" : "key");
      this.privateKey = Boolean(this.key.public);
    });
  }

  endpoint() {
    return { peer: this.peer.id, ip: this.peer.ip, user: this.user.value().trim(),
      port: Number(this.port.value().trim()), private_key: Boolean(this.privateKey) };
  }

  submit(cx, action) {
    if (this.busy) return;
    const endpoint = this.endpoint();
    const name = this.name.value().trim();
    if (!/^[a-zA-Z0-9_][a-zA-Z0-9._-]{0,63}$/.test(endpoint.user)) {
      this.error = "Enter the SSH account on the server."; cx.notify(); return;
    }
    if (!/^\d{1,5}$/.test(this.port.value().trim()) || endpoint.port < 1 || endpoint.port > 65535) {
      this.error = "Enter a port from 1 to 65535."; cx.notify(); return;
    }
    if (!this.files && !validName(name)) {
      this.error = "Use 1–32 lowercase letters, numbers, hyphens, dots or underscores. Start with a letter or number. Terminal IDs are reserved.";
      cx.notify(); return;
    }
    if (this.files && action === "open" && this.result?.kind === "ready" &&
        this.checked === JSON.stringify({ name, endpoint })) {
      const rest = (host.shared("transfer.profiles") ?? []).filter(p => {
        const e = p.endpoint;
        return e && (e.peer !== endpoint.peer || e.user !== endpoint.user || e.port !== endpoint.port);
      });
      host.setShared("transfer.profiles", [{ name: this.peer.name, endpoint, stamp: Date.now() }, ...rest.slice(0, 15)]);
      this.done();
      return;
    }
    const fingerprint = action === "trust" ? this.result?.fingerprint : null;
    const current = JSON.stringify({ name, endpoint });
    const op = action === "trust" ? "test" : action;
    if (op !== "test" && (this.checked !== current || this.result?.kind !== (op === "add" ? "ready" : "install"))) {
      this.error = "Test this connection first."; cx.notify(); return;
    }
    const open = this.default;
    this.reset();
    this.task(cx, { test: "Testing SSH…", add: "Checking remote core…", install: "Uploading private core over SSH…" }[op], async cx => {
      const result = await call(op, { name, endpoint, fingerprint, files: this.files });
      if (result.kind === "added") {
        this.added = result;
        if (open) host.setShared("remote.startup", { name: result.name, id: result.id });
        this.watchLogout(cx);
      } else if (JSON.stringify({ name: this.name.value().trim(), endpoint: this.endpoint() }) === current) {
        this.result = result;
        if (result.kind === "ready") this.checked = current;
      }
    });
  }

  // The core tries loginctl in the background. Don't suggest a command while that attempt is running.
  watchLogout(cx) {
    const since = Date.now();
    const check = (cx) => cx.spawn(async cx => {
      try {
        const r = await host.hc(["machine", "ls", "--json"]);
        const m = JSON.parse(r.stdout).machines.find(machine => machine.id === this.added.id);
        if (m?.keeps_running_after_logout === true) this.logout = "protected";
        else if (Date.now() - since >= 30000) {
          this.logout = "unknown";
          if (m?.state === "connected" && m.keeps_running_after_logout === false &&
            /^[a-zA-Z0-9_][a-zA-Z0-9._-]{0,63}$/.test(m.logout_linger_user ?? "")) {
            this.logout = "failed";
            this.linger = "sudo loginctl enable-linger -- " + m.logout_linger_user;
          }
        }
      } catch {}
      if (!this.logout && Date.now() - since < 40000) this.timer = cx.timer.after(3000, check);
      else if (!this.logout) this.logout = "unknown";
      cx.notify();
    });
    this.timer = cx.timer.after(800, check);
  }

  close() { this.timer?.cancel(); }

  done() {
    if (this.busy) return;
    host.closeOverlay(host.props().overlay);
    if (host.props()?.from === "settings") host.run("app.settings", { section: "machines" });
  }

  copy(t, label, text) {
    return button(t, label, this.copied === text ? "Copied" : label, (_e, cx) => {
      cx.write_to_clipboard(text);
      this.copied = text;
      cx.notify();
    });
  }

  devices(t) {
    const search = this.query.value().trim().toLowerCase();
    const rows = this.peers.filter(p => [p.name, p.ip, p.os].join(" ").toLowerCase().includes(search));
    const count = this.peers.filter(p => p.online).length;
    return v_flex().gap(12)
      .child(caption(t, "Choose a device on your tailnet. Only its Tailscale address will be used."))
      .child(h_flex().items_center().gap(8)
        .child(div().flex_1().min_w(0).child(input(t, this.query, this.focused === this.query)))
        .child(button(t, "refresh", "Refresh", !this.busy && ((_e, cx) => this.refresh(cx)))))
      .when(this.peers.length > 0, el => el.child(caption(t, count + " online  ·  " + this.peers.length + " devices")))
      .child(v_flex().id("remote-devices").max_h(326).min_h(0).gap(3).overflow_y_scroll()
        .children(rows.map(p => h_flex().id("peer-" + p.id).items_center().gap(11).p(10).rounded(8)
          .when(p.online, r => r.cursor_pointer().hover(s => s.bg(t.raised)).on_click((_e, cx) => this.choose(p, cx)))
          .when(!p.online, r => r.opacity(0.65))
          .child(icon(p.possible_app ? "layers" : "server").size(17).text_color(t.muted))
          .child(v_flex().flex_1().min_w(0).gap(3)
            .child(div().text_size(13.5).font_medium().truncate().child(p.name))
            .child(caption(t, p.ip + "  ·  " + p.os)))
          .when(p.possible_app, r => r.child(caption(t, "Possible app node")
            .tooltip("This peer may belong to an app on a computer already listed. Verify its identity and SSH access.")))
          .child(div().size(7).rounded(5).bg(p.online ? t.ansi2 : t.dim))
          .child(caption(t, p.online ? p.route === "unknown" ? "Online" : route[p.route] : "Offline")))))
      .when(!this.error && !this.busy && rows.length === 0,
        el => el.child(caption(t, search ? "No matching devices." : "No other devices found. Check your Tailscale account.")));
  }

  fields(t) {
    const label = (title, field) => v_flex().gap(6)
      .child(caption(t, title)).child(input(t, field, this.focused === field));
    const key = this.key;
    const busy = Boolean(this.busy);
    const privateLabel = this.brand + " key";
    const keyChoice = (id, label, active, chosen) => button(t, id, label,
      !busy && ((_e, cx) => { this.reset(); this.privateKey = chosen; cx.notify(); }), active);
    return v_flex().gap(14)
      .child(h_flex().items_center().gap(10)
        .child(icon("server").size(17).text_color(t.muted))
        .child(div().flex_1().min_w(0).text_size(14).font_semibold().truncate().child(this.peer.name))
        .child(caption(t, this.peer.ip))
        .child(button(t, "change", "Change", !busy && ((_e, cx) => { this.peer = null; this.refresh(cx); }))))
      .when(this.peer.possible_app, r => r.child(caption(t, "This may be an app on an existing computer. Confirm it runs an SSH server before testing.")))
      .child(h_flex().gap(10).items_end()
        .child(div().flex_1().min_w(0).child(label("SSH user", this.user)))
        .child(div().w(85).child(label("Port", this.port)))
        .when(!this.files, row => row.child(div().flex_1().min_w(0).child(label("Machine name", this.name)))))
      .when(Boolean(key), el => el.child(v_flex().gap(9).border_1().border_color(t.border).rounded(9).p(12)
        .child(h_flex().items_center().gap(7).flex_wrap()
          .child(div().flex_1().text_size(13).font_medium().child("SSH key · " + key.host))
          .child(keyChoice("default-key", "Default keys / agent", !this.privateKey, false))
          .when(Boolean(key.public), row => row.child(keyChoice("private-key", privateLabel, this.privateKey, true)))
          .when(!key.public, row => row.child(button(t, "keygen", "Create key", !busy && ((_e, cx) => this.readKey(cx, true))))))
        .when(!key.public, row => row.child(caption(t,
          "Create an Ed25519 key without a passphrase in " + key.directory + ". Only your account can read the private key.")))
        .when(Boolean(key.public && this.privateKey), row => row
          .child(caption(t, "Add this public key to ~/.ssh/authorized_keys on the server."))
          .child(h_flex().items_center().gap(8)
            .child(div().min_w(0).flex_1().truncate().text_size(12).font_family("JetBrains Mono").tooltip(key.public).child(key.public))
            .child(this.copy(t, "Copy public key", key.public))))))
      .when(this.files, el => el.child(caption(t, "File access only. This checks SFTP without installing a remote core.")))
      .when(!this.files, row => row.child(h_flex().id("remote-default").gap(9).items_center().cursor_pointer()
        .on_click((_e, cx) => { if (!this.busy) this.default = !this.default; cx.notify(); })
        .child(div().size(16).rounded(4).border_1().border_color(this.default ? t.accent : t.border)
          .when(this.default, el => el.bg(t.accent).child(icon("check").size(14).text_color(t.accent_foreground))))
        .child(div().text_size(13).child("Open this machine on launch"))))
      .when(!busy, el => el.child(this.next(t)));
  }

  next(t) {
    const result = this.result;
    const action = (id, label) => button(t, id, label, (_e, cx) => this.submit(cx, id), true);
    const cancel = button(t, "cancel", "Cancel", (_e, cx) => { this.reset(); cx.notify(); });
    if (result?.kind === "trust") return v_flex().gap(9).p(12).rounded(8).bg(t.raised)
      .child(div().text_size(13).font_semibold().child("Verify this server’s host key"))
      .child(caption(t, "Compare this " + result.type + " fingerprint with a trusted copy from the server console before continuing."))
      .child(div().font_family("JetBrains Mono").text_size(12).child(result.fingerprint))
      .child(h_flex().items_center().gap(8).justify_end().child(cancel).child(action("trust", "Trust & test")));
    if (result?.kind === "install") return v_flex().gap(9).p(12).rounded(8).bg(t.raised)
      .child(div().text_size(13).font_semibold().child(result.upgrade ? "Update the private core?" : "Install the private core?"))
      .child(caption(t, "Upload the private build over SSH to " + this.peer.name + " at " + result.path +
        ". This starts the remote service under your account."))
      .child(h_flex().items_center().gap(8).justify_end().child(cancel).child(action("install", "Install & add")));
    if (result?.kind === "ready") return h_flex().gap(10).items_center()
      .child(div().flex_1().text_color(t.ansi2).text_size(13).font_medium().child((this.files ? "SFTP connected  ·  " : "SSH connected  ·  ") + route[result.route]))
      .child(button(t, "retest", "Test again", (_e, cx) => this.submit(cx, "test")))
      .child(this.files ? action("open", "Open files") : action("add", "Add machine"));
    return h_flex().gap(10).items_center()
      .child(div().flex_1().min_w(0).child(caption(t, "Uses OpenSSH without a password prompt.")))
      .child(action("test", "Test connection"));
  }

  success(t) {
    const m = this.added;
    const ready = host.machines().some(machine => machine.name === m.name && machine.layout === "ready");
    const welcome = !host.shared("frame.welcomed");
    return v_flex().gap(14)
      .child(h_flex().items_center().gap(9)
        .child(icon("circle-check").size(20).text_color(t.ansi2))
        .child(div().text_size(16).font_semibold().child(m.name + " added")))
      .child(caption(t, this.peer.ip + "  ·  Private core " + m.version +
        (this.default ? "  ·  Opens on launch" : "")))
      .when(!this.logout, el => el.child(caption(t, "Checking logout protection…")))
      .when(this.logout === "protected", el => el.child(caption(t, "The remote core will keep running after logout.")))
      .when(this.logout === "unknown", el => el.child(caption(t, "The remote core did not report systemd logout protection.")))
      .when(this.logout === "failed", el => el
        .child(caption(t, "The remote core could not enable logout protection. Run this once on the server:"))
        .child(h_flex().items_center().gap(10)
          .child(div().flex_1().font_family("JetBrains Mono").text_size(12).child(this.linger))
          .child(this.copy(t, "Copy command", this.linger))))
      .child(h_flex().gap(8).justify_end()
        .child(button(t, "done", "Done", () => this.done(), welcome))
        .when(!welcome, el => el.child(button(t, "open", ready ? "Open workspace" : "Loading workspace…", ready && (() => {
          host.closeOverlay(host.props().overlay);
          const existing = host.spaces().find(space => space.machine === m.name);
          if (existing) host.run("space.select", { id: existing.id });
          else host.run("space.new", { machine: m.name });
        }), true))));
  }

  render() {
    const t = host.theme();
    return v_flex().id("tailnet-setup").track_focus(this.handle).w_full().min_h(0).max_h(630)
      .on_action("overlay.close", (_e, cx) => { this.done(); cx.stop_propagation(); })
      .overflow_y_scroll().p(20).gap(15).bg(t.surface).text_color(t.foreground)
      .child(h_flex().items_center().gap(12)
        .child(div().min_w(0).flex_1().text_size(18).font_semibold().child(this.files ? "Connect for file transfer" : "Connect over Tailscale"))
        .child(div().id("remote-close").role("button").accessibility_label("Close").size(28).rounded(7)
          .flex().items_center().justify_center().text_color(t.muted).cursor_pointer()
          .hover(s => s.bg(t.raised)).on_click(() => this.done()).child(icon("x").size(15))))
      .child(this.added ? this.success(t) : this.peer ? this.fields(t) : this.devices(t))
      .when(Boolean(this.busy), el => el.child(h_flex().gap(8).items_center()
        .child(icon("spinner").size(14).text_color(t.working).spin(900)).child(caption(t, this.busy))))
      .when(Boolean(this.error), el => el.child(div().text_size(12.5).line_height("18px").text_color(t.blocked).child(this.error)));
  }
}
