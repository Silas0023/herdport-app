import { div, svg } from "gpui-kit";
import { h_flex, v_flex, Input, Scrollbar, v_virtual_list } from "gpui-base";
import { bytes, speedLabel, modified, finished, routeName, relayed, regular, percent, basename, rowIndex } from "./model.js";

const icon = (name, size = 15) => svg((name === "transfer" ? "frame/transfer/" :
  name === "refresh" ? "frame/settings/" : "mods/workspace-chrome/") + name + ".svg").size(size).flex_none();
const line = (n = 8) => h_flex().gap(n).items_center().min_w(0);
const text = (t, label, n = 12) => div().min_w(0).text_size(n).text_color(t.muted).truncate().child(label);
const dot = color => div().size(7).rounded(5).flex_none().bg(color);
const spin = t => icon("spinner", 14).text_color(t.working).spin(850);
const rowHeight = 31;
const caption = (t, label) => text(t, label, 11.5).font_medium();


function button(t, id, label, action, style = "plain", glyph = null, small = false) {
  const filled = style === "primary" || style === "danger";
  const bg = style === "danger" ? t.ansi1 : style === "primary" ? t.accent : style === "selected" ? t.selected : t.raised;
  const fg = style === "delete" ? t.ansi1 : filled ? t.accent_foreground : t.foreground;
  return line(5).id("transfer-" + id).role("button").accessibility_label(label)
    .h(28).px(small ? 7 : 10).flex_none().justify_center().rounded(6).text_size(12).font_medium()
    .when(style !== "plain" && style !== "delete", el => el.bg(bg)).text_color(fg)
    .when(!action, el => el.opacity(0.42))
    .when(Boolean(action), el => el.cursor_pointer().hover(s => filled ? s.opacity(.84) : s.bg(t.hover))
      .on_click((_e, cx) => action(cx)))
    .when(Boolean(glyph), el => el.child(icon(glyph, 14)))
    .when(!small || !glyph, el => el.child(label))
    .when(small && Boolean(glyph), el => el.tooltip(label));
}

function input(v, t, field) {
  return Input.new(field).w_full().h(30).px(9).items_center().rounded(6).border_1()
    .border_color(v.focused === field ? t.accent : t.border).bg(t.background).text_size(12.5).text_color(t.foreground);
}

function route(t, value) {
  return line(6).flex_none().child(dot(value === "direct" ? t.ansi2 : relayed(value) ? t.ansi3 : t.dim))
    .child(text(t, routeName[value] || routeName.unknown));
}

function heading(v, t, narrow) {
  return line(10).flex_none().px(16).h(53).border_b(1).border_color(t.border)
    .child(icon("transfer", 19))
    .child(div().min_w(0).truncate().text_size(16).font_semibold().child("File transfer"))
    .child(div().flex_1())
    .when(!narrow, row => row.child(text(t, "SFTP over Tailscale")))
    .child(button(t, "hidden", v.hidden ? "Hide dotfiles" : "Show dotfiles", !v.locked && (cx => {
      v.hidden = !v.hidden; v.panes.forEach(p => v.filter(p, true)); cx.notify();
    }), v.hidden ? "selected" : "plain"))
    .child(button(t, "close", "Close", !v.submitting && (() => v.dismiss()), "plain", "x", true));
}

function picker(v, t) {
  return v_flex().flex_1().min_h(0).p(16).gap(12)
    .child(line().child(icon("server", 16))
      .child(div().min_w(0).flex_1().truncate().text_size(14).font_semibold().child("Choose a device"))
      .child(button(t, "target-refresh", "Refresh", !v.finding && (cx => v.targets(cx)), "plain", "refresh", true))
      .when(Boolean(v.target), el => el.child(button(t, "target-close", "Back", cx => { v.picking = false; cx.notify(); }))))
    .when(v.finding, el => el.child(line().child(spin(t)).child(text(t, "Reading saved connections…"))))
    .when(Boolean(v.findError), el => el.child(div().text_size(12.5).text_color(t.ansi1).child(v.findError)))
    .child(v_flex().id("transfer-profiles").min_h(0).flex_1().gap(5).overflow_y_scrollbar()
      .when(!v.finding && !v.options.length, el => el.child(v_flex().p(14).gap(10).rounded(8).bg(t.raised)
        .child(div().font_medium().text_size(14).child("No verified file connections yet"))
        .child(div().text_color(t.muted).text_size(12.5).line_height("19px")
          .child("Choose a device on your tailnet and verify its SSH identity. File access works without a remote core."))))
      .children(v.options.map((opt, i) => {
        const info = opt.endpoint.user + "@" + opt.endpoint.ip + (opt.endpoint.port === 22 ? "" : "  ·  " + opt.endpoint.port);
        return line(10).id("transfer-peer-" + i).flex_none().p(11).rounded(7)
          .when(opt.peer.online, row => row.cursor_pointer().hover(s => s.bg(t.hover)).on_click((_e, cx) => v.choose(opt, cx)))
          .when(!opt.peer.online, row => row.opacity(.6))
          .child(icon(opt.peer.possible_app ? "layers" : "server", 16).text_color(t.muted))
          .child(v_flex().min_w(0).flex_1().gap(4)
            .child(div().truncate().font_medium().text_size(13).child(opt.name))
            .child(text(t, info).tooltip(info)))
          .child(dot(opt.peer.online ? t.ansi2 : t.dim))
          .child(text(t, !opt.peer.online ? "Offline" : opt.peer.possible_app ? "Possible app node" : "Online"));
      })))
    .child(line().child(button(t, "connect", "Connect over Tailscale", () => v.connect(), "primary", "plus")));
}

function fileRow(v, t, p, e, narrow) {
  const selected = p.selected.has(e.name);
  const folder = e.kind === "folder";
  const enabled = regular(e);
  return line(7).w_full().id("transfer-row-" + p.side + "-" + e.name).h(rowHeight).px(11).rounded(5).text_size(12.5)
    .when(enabled, row => row.cursor_pointer().hover(s => s.bg(t.hover)))
    .when(!enabled, row => row.opacity(.55).tooltip("Links and special files are not followed."))
    .when(selected, row => row.bg(t.selected))
    .child(icon(folder ? "folder" : e.kind === "file" ? "file-text" : "layers", 15)
      .text_color(folder ? t.ansi4 : selected ? t.foreground : t.muted))
    .child(div().min_w(0).flex_1().truncate().tooltip(e.name).child(e.name))
    .child(text(t, folder ? "" : enabled ? bytes(e.size) : e.kind, 11.5).w(68).flex_none().text_right())
    .when(!narrow, row => row.child(text(t, modified(e.modified), 11.5).w(85).flex_none().text_right()));
}

function listing(v, t, p, narrow, zoom) {
  const id = "transfer-" + p.side;
  const listId = id + "-rows";
  const rows = p.rows;
  const head = (key, label, glyph) => line(5).id(id + "-sort-" + key).h(27).cursor_pointer()
    .on_click((_e, cx) => v.sort(p, key, cx))
    .when(Boolean(glyph), el => el.child(icon(glyph, 14).text_color(t.muted)))
    .child(caption(t, label + (p.sort === key ? p.desc ? "  ↓" : "  ↑" : "")));
  const hint = p.busy ? "Reading folder…" : p.error ? p.error :
    p.filter.value() ? "No matching names" : p.entries.length ? "Only hidden files in this folder" :
    p.unsupported ? "No supported names in this folder" : "Empty folder";
  return v_flex().flex_1().min_h(0)
    .child(line(7).flex_none().px(13).h(30).border_b(1).border_color(t.border)
      .child(div().flex_1().min_w(0).child(head("name", "Name")))
      .child(line(0).w(68).justify_end().child(head("size", "Size")))
      .when(!narrow, el => el.child(line(0).w(85).justify_end().child(head("modified", "Modified")))))
    .child(div().flex_1().min_h(0).relative().p(3)
      .when(Boolean(rows.length && !p.busy && !p.error), el => el
        // Virtual rows cannot register handlers. Hit-test the viewport once per press.
        .child(div().id(listId + "-viewport").size_full()
          .on_mouse_down("left", (event, cx) => {
            const entry = rows[rowIndex(event, p.scroll.offset().y, zoom, rowHeight)];
            if (entry) v.press(p, entry, event, cx);
          })
          .child(v_virtual_list(listId, rows.length, rowHeight, i => rows[i].name,
            range => rows.slice(range.start, range.end).map(entry => fileRow(v, t, p, entry, narrow)))
            .size_full().track_scroll(p.scroll)))
        .child(Scrollbar.vertical(listId).viewport_from_layout().absolute().inset_0()))
      .when(Boolean(!rows.length || p.busy || p.error), el => el.child(v_flex().size_full().justify_center().items_center().gap(9).p(15)
        .child(p.busy ? spin(t) : icon(p.error ? "server" : "folder", 21).text_color(t.muted))
        .child(div().max_w(390).text_size(12.5).line_height("18px").text_color(p.error ? t.ansi1 : t.muted).child(hint))
        .when(Boolean(p.error), row => row.child(button(t, id + "-retry", "Retry", cx => v.load(p, p.address.value() || p.path, cx), "raised"))))));
}

function pane(v, t, p, narrow, zoom) {
  const local = p === v.local;
  const key = p.side + "-";
  const selected = p.selected.size;
  const can = !v.locked && !p.busy;
  const edit = Boolean(can && p.path && p.path === p.address.value() && !p.error && !v.busy);
  const canSend = Boolean(selected && !v.locked && v.ready && !v.picking);
  const over = v.drag?.moved && v.drag?.over === p.side && v.drag.pane !== p;
  const title = local ? "This computer" : v.target?.name ?? "Remote";
  const about = local ? v.localTitle : v.target ? v.target.endpoint.user + "@" + v.target.endpoint.ip : "SFTP";
  const send = local ? "Upload  →" : "←  Download";
  const addressButton = (id, name, glyph, act) => button(t, key + id, name, can && act, "plain", glyph, true);
  const wrapper = v_flex().flex_1().min_w(0).h_full().rounded(10).overflow_hidden().bg(t.background)
    .border_1().border_color(over ? t.accent : t.border);
  if (!local && (!v.target || v.picking)) return wrapper.child(picker(v, t));
  return wrapper
    .child(line(9).flex_none().px(12).h(55).bg(t.surface)
      .child(icon(local ? "monitor" : "server", 17).text_color(t.muted))
      .child(v_flex().min_w(0).flex_1().gap(3)
        .child(div().truncate().font_semibold().text_size(13.5).child(title).tooltip(title))
        .child(text(t, about, 11.5).tooltip(about)))
      .when(!local && !narrow, el => el.child(route(t, v.target.peer.route)))
      .when(local && p.drives.length > 1, el => el.child(button(t, key + "drives", "Drives", can && (cx => { v.drives = !v.drives; cx.notify(); }), "raised", "chevron-down", narrow)))
      .when(!local, el => el.child(button(t, key + "choose", "Device", !v.locked && (cx => {
        v.picking = true; v.targets(cx);
      }), "raised", "chevron-down", narrow))))
    .when(local && v.drives, el => el.child(line(4).px(10).py(5).flex_wrap().children(p.drives.map(d =>
      button(t, key + d[0], d, cx => v.load(p, d, cx), p.path.startsWith(d) ? "selected" : "plain")))))
    .child(line(3).flex_none().px(8).py(7)
      .child(addressButton("home", "Home folder", "folder", cx => v.load(p, "", cx)))
      .child(addressButton("up", "Parent folder", "chevron-left", p.parent && (cx => v.load(p, p.parent, cx))))
      .child(div().flex_1().min_w(0).child(input(v, t, p.address)))
      .child(addressButton("go", "Go to path", "chevron-right", cx => v.load(p, p.address.value(), cx)))
      .child(addressButton("refresh", "Refresh", "refresh", cx => v.load(p, p.path, cx))))
    .child(line(1).flex_none().px(8).pb(6)
      .child(button(t, key + "folder", "Folder", edit && (cx => v.edit(p, "newFolder", cx)), "plain", "folder-plus", narrow))
      .child(button(t, key + "file", "File", edit && (cx => v.edit(p, "newFile", cx)), "plain", "plus", narrow))
      .child(button(t, key + "rename", "Rename", edit && selected === 1 && (cx => v.edit(p, "rename", cx)), "plain", "square-pen", narrow))
      .child(button(t, key + "delete", "Delete", edit && selected > 0 && (cx => v.edit(p, "delete", cx)), "delete"))
      .child(div().flex_1())
      .child(button(t, key + "filter", "Filter names", can && (cx => {
        p.filtering = !p.filtering; p.filter.set_value(""); if (p.filtering) p.filter.focus(); cx.notify();
      }), p.filtering ? "selected" : "plain", "search", true)))
    .when(Boolean(p.filtering), el => el.child(div().px(10).pb(6).flex_none().child(input(v, t, p.filter))))
    .child(listing(v, t, p, narrow, zoom))
    .when(Boolean(p.unsupported && !p.error && !p.busy), el => el.child(div().px(12).py(4).text_size(11.5).text_color(t.ansi3)
      .child("Hidden because of unsupported file names: " + p.unsupported)))
    .child(line().px(12).h(44).flex_none().border_t(1).border_color(t.border).bg(over ? t.selected : t.surface)
      .child(text(t, over ? "Release to copy here" : selected ? selected + " selected" : p.busy || p.error ? "" :
        p.rows.length + (p.rows.length === 1 ? " item" : " items")).flex_1())
      .when(!local && narrow, el => el.child(route(t, v.target.peer.route)))
      .child(button(t, key + "send", send, canSend && (cx => v.review(p, cx)), canSend ? "primary" : "raised")));
}

function confirmation(v, t, narrow) {
  const { action, title, summary, data, preview, loading, error, route: link } = v.prompt;
  const copying = action === "start";
  const removing = action === "delete";
  const edit = !copying && !removing;
  const via = relayed(link);
  const approve = copying ? via ? "Continue via relay" : data.direction === "upload" ? "Upload" : "Download" :
    removing ? "Delete permanently" : action === "rename" ? "Rename" : "Create";
  const enabled = !v.submitting && !loading && (!removing || Boolean(preview && !error));
  const folder = copying ? data.destination : data.location.path;
  const owner = !copying && (data.location.side === "local" ? v.localTitle : v.target.name);
  const prompt = copying ? summary + "  →  " + folder :
    (data.names.length === 1 ? data.names[0] : data.names.length + " selected items") + "  ·  " + owner + "  ·  " + folder;
  return v_flex().flex_none().gap(8).px(16).py(12).bg(t.surface).border_t(1).border_color(t.border)
    .child(line().child(div().font_semibold().text_size(14).text_color(removing ? t.ansi1 : t.foreground).child(title))
      .when(copying, el => el.child(route(t, link)))
      .child(text(t, edit ? owner + "  ·  " + folder : prompt).flex_1().tooltip(edit ? folder : prompt)))
    .when(removing, el => el.child(loading ? line().child(spin(t)).child(text(t, "Checking all selected items…")) :
      preview ? div().text_size(12.5).child(preview.count + " items including contents  ·  " + bytes(preview.bytes) +
        "  ·  This bypasses the trash and cannot be undone.") : div()))
    .when(copying && via, el => el.child(div().text_size(12.5).child("Traffic will use a Tailscale relay. This may be slower than a direct connection.")))
    .when(copying, el => el.child(text(t, "Folders include hidden files. Links and special files are skipped.")))
    .when(Boolean(error), el => el.child(div().text_color(t.ansi1).text_size(12).line_height("17px").child(error)))
    .child(line(7).flex_wrap()
      .when(edit, el => el.child(div().flex_1().min_w(140).child(input(v, t, v.name))))
      .when(copying, el => el
        .when(!narrow, row => row.child(text(t, "Same name")))
        .children([["skip", "Skip"], ["keep", "Keep both"], ["replace", "Replace files"]].map(([key, label]) =>
          button(t, "conflict-" + key, label, !v.submitting && (cx => { v.conflict = key; cx.notify(); }),
            v.conflict === key ? "selected" : "plain")))
        .child(div().flex_1()))
      .when(removing, el => el.child(div().flex_1()))
      .child(button(t, "cancel", "Cancel", !v.submitting && (cx => v.cancelPrompt(cx)), "raised"))
      .child(button(t, "submit", v.submitting ? "Working…" : approve, enabled && (cx => v.submit(cx)), removing ? "danger" : "primary")));
}

function task(v, t, job, narrow) {
  const labels = { queued: "Queued", connecting: "Connecting…", scanning: "Scanning…", running: "Copying",
    relay: "Waiting for relay approval", cancelled: "Cancelled", failed: "Failed", done: "Completed" };
  const action = (command, label, style) => button(t, command + job.id, label,
    !job.cancelling && (cx => v.command(command, job.id, cx)), style);
  const done = finished(job.phase);
  const status = job.cancelling ? "Cancelling…" : labels[job.phase];
  const speed = speedLabel(job);
  const subtitle = job.error || (job.phase === "relay" ? "Tailscale is relaying this connection. Continue at reduced speed?" :
    (job.phase === "running" ? basename(job.current) + "  ·  " : "") + bytes(job.bytes) + " / " + bytes(job.total) +
    (job.skipped ? "  ·  " + job.skipped + " skipped" : ""));
  const pct = percent(job);
  return line(10).w_full().flex_none().px(4).py(6)
    .child(icon(job.phase === "done" ? "circle-check" : "transfer", 16).text_color(job.phase === "done" ? t.ansi2 : t.muted))
    .child(v_flex().flex_1().min_w(0).gap(4)
      .child(line(7)
        .child(div().min_w(0).truncate().font_medium().text_size(12.5)
          .child((job.direction === "upload" ? "↑ " : "↓ ") + job.name + "  ·  " + job.machine))
        .child(text(t, status, 11.5).flex_none()))
      .child(text(t, subtitle, 11.5).text_color(job.error ? t.ansi1 : t.muted).tooltip(subtitle)))
    .when(Boolean(speed), el => el.child(text(t, speed, 12).flex_none().font_medium().text_color(t.foreground)))
    .when(!narrow && !done, el => el.child(route(t, job.route)))
    .when(job.phase === "running", el => el
      .child(div().w(narrow ? 50 : 112).h(5).rounded(4).bg(t.border)
        .child(div().w(pct + "%").h_full().rounded(4).bg(t.ansi6)))
      .child(text(t, pct + "%").w(32).text_right()))
    .when(job.phase === "relay", el => el.child(action("continue", "Continue via relay", "primary")))
    .when(!done, el => el.child(action("cancel", "Cancel", "raised")))
    .when(job.phase === "failed" || job.phase === "cancelled", el => el.child(action("retry", "Retry", "raised")));
}

function queue(v, t, narrow) {
  const items = [...v.jobs].reverse();
  const active = items.filter(j => !finished(j.phase)).reverse();
  const display = active.concat(items.filter(j => finished(j.phase)));
  const shown = v.expanded || active.some(j => j.phase === "relay");
  const label = active.length ? active.length + " active" : items.length + " recent";
  return v_flex().px(14).py(6).flex_none().gap(2).border_t(1).border_color(t.border).bg(t.surface)
    .child(line(7)
      .child(icon("layers", 14).text_color(t.muted))
      .child(div().font_medium().text_size(12.5).child("Transfers"))
      .when(items.length > 0, el => el.child(button(t, "expand", label, cx => {
        v.expanded = !v.expanded; cx.notify();
      }, "plain", shown ? "chevron-down" : "chevron-right")))
      .child(div().flex_1())
      .when(!narrow || !items.length, el => el.child(text(t, "Drag across panes or drop files here to upload.")))
      .when(items.length > active.length, el => el.child(button(t, "clear", "Clear finished", cx => v.command("clear", null, cx)))))
    .when(Boolean(shown && display.length), el => el.child(v_flex().id("transfer-queue").max_h(120).overflow_y_scrollbar()
      .children(display.map(j => task(v, t, j, narrow)))));
}

export function render(v, t, zoom, cx) {
  const width = globalThis.window.viewport_size().width / zoom;
  const narrow = width < 1030;
  return v_flex().id("transfer-frame").size_full().min_h(0).track_focus(v.handle).bg(t.surface).text_color(t.foreground)
    .on_key_down((e, cx) => v.key(e, cx))
    .on_action("overlay.close", (_e, cx) => { if (v.prompt) v.cancelPrompt(cx); else v.dismiss(); cx.stop_propagation(); })
    .on_drop((e, cx) => { cx.stop_propagation(); v.review(v.local, cx, e.paths); })
    .child(heading(v, t, narrow))
    .child(h_flex().id("transfer-panes").flex_1().min_h(0).gap(narrow ? 7 : 12).p(narrow ? 8 : 13)
      .on_window_mouse_move((event, cx) => v.move(event, cx))
      .on_window_mouse_up("left", (event, cx) => v.release(event, cx))
      .child(pane(v, t, v.local, narrow, zoom)).child(pane(v, t, v.remote, narrow, zoom)))
    .when(Boolean(v.notice), el => el.child(line().px(16).pb(8).flex_none()
      .child(text(t, v.notice).flex_1().tooltip(v.notice))
      .child(button(t, "dismiss-notice", "Dismiss", cx => { v.notice = null; cx.notify(); }, "plain", "x", true))))
    .child(v.prompt ? confirmation(v, t, narrow) : queue(v, t, narrow));
}
