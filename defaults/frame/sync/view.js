import { div, svg } from "gpui-kit";
import { h_flex, v_flex } from "gpui-base";
import { states } from "./mutagen.js";

const line = (gap = 8) => h_flex().items_center().gap(gap);
const note = (t, label, color = t.muted) => div().min_w(0).text_size(12).line_height("18px").text_color(color).child(label);
const icon = name => svg("mods/workspace-chrome/" + name + ".svg").size(14).flex_none();
const spinner = t => icon("spinner").text_color(t.working).spin(900);
const visible = text => String(text).replace(/[\x00-\x1f\x7f\u202a-\u202e\u2066-\u2069]/g,
  ch => "\\u" + ch.charCodeAt(0).toString(16).padStart(4, "0"));
const path = (t, text) => note(t, visible(text)).font_family("JetBrains Mono").truncate().tooltip(visible(text)).flex_1();
const grow = () => div().flex_1().min_w(0);

function button(t, id, label, click, primary = false) {
  return line().id("sync-" + id).role("button").accessibility_label(label).h(29).px(10).rounded(6)
    .flex_none().justify_center().text_size(12.5).font_medium().bg(primary ? t.accent : t.raised)
    .text_color(primary ? t.accent_foreground : t.foreground)
    .when(Boolean(click), el => el.cursor_pointer().hover(s => s.opacity(0.8)).on_click((_e, cx) => click(cx)))
    .when(!click, el => el.opacity(0.45)).child(label);
}

function copy(v, t, key, value, label = "复制") {
  return button(t, key, v.copied === value ? "已复制" : label, cx => {
    cx.write_to_clipboard(value);
    v.copied = value;
    cx.notify();
  });
}

function command(v, t, key, value) {
  return line().px(10).py(5).rounded(6).bg(t.background).child(path(t, value)).child(copy(v, t, key, value));
}

// Bound the number of rendered rows without silently dropping a session or a path.
function list(v, t, key, rows, count, draw) {
  const last = Math.ceil(rows.length / count) - 1;
  const page = Math.min(last, v.pages.get(key) ?? 0);
  const jump = p => cx => { v.pages.set(key, p); cx.notify(); };
  return v_flex().flex_none().gap(6)
    .children(rows.slice(page * count, (page + 1) * count).map(draw))
    .when(last > 0, el => el.child(line().justify_end()
      .child(button(t, key + "-prev", "上一页", page > 0 && jump(page - 1)))
      .child(note(t, (page + 1) + " / " + (last + 1)))
      .child(button(t, key + "-next", "下一页", page < last && jump(page + 1)))));
}

function card(v, t, owner, s, key) {
  const paused = s.state === "paused";
  const color = { synced: t.ansi2, syncing: t.working, paused: t.muted, offline: t.dim }[s.state] || t.blocked;
  const act = op => !v.busy && (cx => v.act(owner, s, op, cx));
  const box = v_flex().flex_none().gap(6).rounded(9).border_1().border_color(t.border).bg(t.background).px(14).py(11)
    .child(line().child(div().size(7).rounded_full().bg(color))
      .child(div().min_w(0).truncate().text_size(14).font_semibold().tooltip(s.id).child(s.name))
      .child(note(t, states[s.state], color).flex_none().tooltip(s.status))
      .child(grow())
      .child(copy(v, t, key + "-id", s.id, "复制 ID").tooltip("复制会话 ID"))
      .child(button(t, key + "-flush", "Flush", !paused && s.connected && act("flush")))
      .child(button(t, key + "-toggle", paused ? "恢复" : "暂停", act(paused ? "resume" : "pause"))))
    .child(line().child(note(t, "α", t.dim)).child(path(t, s.alpha)))
    .child(line().child(note(t, "β", t.dim)).child(path(t, s.beta)));
  if (s.problem || s.state === "error") box.child(note(t, visible(s.problem || s.status), t.blocked));
  if (s.files.length || s.excluded) {
    box.child(line().child(note(t, "冲突文件 · " + s.files.length, t.blocked))
      .when(Boolean(s.excluded), el => el.child(note(t, "Mutagen 另有 " + s.excluded + " 处冲突未返回", t.blocked))));
    if (s.files.length) box.child(list(v, t, key, s.files, 8, file =>
      line().child(icon("file-text").text_color(t.blocked)).child(path(t, file))));
  }
  return box;
}

function group(v, t, owner, i) {
  const key = "owner-" + i;
  const title = owner.on || v.local;
  const section = v_flex().gap(8).flex_none().child(line()
    .child(icon(owner.on ? "server" : "monitor").text_color(t.muted))
    .child(div().min_w(0).truncate().font_semibold().text_size(14).child(title))
    .when(Boolean(owner.version), el => el.child(note(t, "Mutagen " + owner.version).tooltip(owner.path)))
    .child(grow())
    .when(Boolean(owner.loading), el => el.child(spinner(t)))
    .when(Boolean(owner.version && !owner.error), el => el.child(note(t, owner.sessions.length + " 个会话"))));
  if (owner.loading) return section;
  if (owner.missing) return section
    .child(note(t, "未找到 Mutagen。只需在管理会话的机器上安装 CLI。使用 Homebrew 时可手动运行"))
    .child(command(v, t, key + "-install", "brew install mutagen-io/mutagen/mutagen"))
    .child(note(t, "也可从 github.com/mutagen-io/mutagen/releases 下载对应系统的发行包，再刷新。"));
  if (owner.error) {
    section.child(note(t, visible(owner.error), t.blocked));
    if (owner.version && /connect to daemon|daemon running/i.test(owner.error)) {
      section.child(note(t, "请在这台机器上手动启动守护进程后刷新。"))
        .child(command(v, t, key + "-start", "mutagen daemon start"));
    }
    return section;
  }
  if (!owner.sessions.length) return section.child(note(t, "没有会话。可在终端用 mutagen sync create 创建。"));
  return section.child(list(v, t, key, owner.sessions, 10, s => card(v, t, owner, s, key + "-" + s.id)));
}

function sessions(v, t) {
  return v_flex().gap(15).flex_none()
    .child(line().flex_wrap().child(note(t, "查看"))
      .children(v.machines().map((on, i) => button(t, "peer-" + i, on || "仅本机",
        !v.busy && (cx => v.choose(on, cx)), on === v.peer)))
      .child(grow())
      .when(Boolean(v.loading), el => el.child(spinner(t)))
      .child(button(t, "refresh", "刷新", !v.loading && !v.busy && (cx => v.refresh(cx)))))
    .child(note(t, "按管理会话的机器分组。每 8 秒刷新，操作只针对所选会话。"))
    .children(v.owners.map((owner, i) => group(v, t, owner, i)));
}

export function render(v, t) {
  return v_flex().id("sync-frame").track_focus(v.handle).size_full().min_h(0).bg(t.surface).text_color(t.foreground)
    .on_action("overlay.close", (_e, cx) => { cx.stop_propagation(); v.dismiss(); })
    .child(line().px(18).py(14).border_b(1).border_color(t.border).flex_none()
      .child(div().text_size(17).font_semibold().child("代码同步"))
      .child(grow())
      .child(button(t, "close", "关闭", !v.busy && (() => v.dismiss()))))
    .child(v_flex().id("sync-content").min_h(0).flex_1().overflow_y_scrollbar().p(18).child(sessions(v, t)))
    .when(Boolean(v.busy || v.notice || v.error), el => el.child(line().flex_none().px(18).py(10).border_t(1).border_color(t.border)
      .when(Boolean(v.busy), row => row.child(spinner(t)))
      .child(note(t, visible(v.busy || v.error || v.notice), v.error ? t.blocked : t.foreground))));
}
