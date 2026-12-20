import { div, svg } from "gpui-kit";
import { h_flex, v_flex, Input } from "gpui-base";
import { configPath } from "./build.js";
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

const sample = JSON.stringify({
  machine: "mac", cwd: "/Users/me/project", argv: ["make", "test"],
  flush: { on: null, session: "my-project" },
}, null, 2);

function project(v, t) {
  const plan = v.plan;
  const page = v_flex().gap(14).flex_none()
    .child(line().flex_wrap().child(note(t, "项目所在机器"))
      .children(v.machines().map((on, i) => button(t, "source-" + i, on || v.local,
        !v.busy && (cx => v.project(on, cx)), on === v.peer))))
    .child(line()
      .child(grow().child(v.busy ? note(t, visible(v.root.value())) :
        Input.new(v.root).w_full().h(32).px(9).items_center().rounded(6).border_1()
          .border_color(v.focused ? t.accent : t.border).bg(t.background).text_size(13).text_color(t.foreground)))
      .when(v.peer === null, el => el.child(button(t, "browse", "浏览…", !v.busy && (cx => v.browse(cx)))))
      .child(button(t, "load", "读取配置", !v.busy && !v.loading && v.root.value() && (cx => v.load(cx)))));
  if (v.loading) return page.child(line().child(spinner(t)).child(note(t, "正在读取项目配置…")));
  if (!plan) return page
    .child(note(t, "在项目根目录创建 " + configPath + "，也可以从 Git 子目录打开。"))
    .child(v_flex().gap(8).p(14).rounded(9).bg(t.background).border_1().border_color(t.border)
      .child(line().child(note(t, "示例配置")).child(grow()).child(copy(v, t, "example", sample, "复制示例")))
      .child(div().font_family("JetBrains Mono").text_size(12).line_height("18px").child(sample)))
    .child(note(t, "machine 填已添加的编译目标，cwd 填目标上的目录。无需同步时可删除 flush。on 为 null 表示本机。"));

  const detail = (label, value) => line().items_start()
    .child(note(t, label).w(62).flex_none())
    .child(note(t, visible(value), t.foreground).flex_1().font_family("JetBrains Mono"));
  const { target, spec, sync } = plan;
  const box = v_flex().p(15).gap(11).flex_none().rounded(9).border_1().border_color(t.border).bg(t.background)
    .child(detail("配置", (plan.source.on || v.local) + " · " + plan.path))
    .child(detail("编译目标", target.on + " · " + target.id))
    .child(detail("工作目录", spec.cwd))
    .child(detail("命令参数", JSON.stringify(spec.argv)));
  if (sync) {
    const s = sync.session;
    box.child(line().flex_wrap()
      .child(button(t, "flush-first", v.flush ? "✓  编译前 Flush" : "编译前 Flush", !v.busy && !v.address && (cx => {
        v.flush = !v.flush;
        v.error = null;
        cx.notify();
      }), v.flush))
      .child(note(t, (sync.owner.on || v.local) + " · " + spec.flush.session + (s ? " · " + states[s.state] : ""))));
    if (s) box.child(detail("会话 ID", s.id));
    if (sync.error) box.child(note(t, visible(sync.error), t.blocked));
    if (!v.flush) box.child(note(t, "将跳过同步，使用目标机器上已有的文件。", t.blocked));
  } else {
    box.child(note(t, "未配置 Flush，使用目标机器上已有的文件。"));
  }
  const canRun = !v.busy && (!v.flush || sync?.session);
  return page.child(box)
    .child(note(t, "命令来自项目配置。请核对机器、目录和全部参数，只运行你信任的项目。"))
    .child(line().justify_end().child(v.address
      ? button(t, "locate", "定位终端", !v.busy && (cx => v.focusBuild(cx)), true)
      : button(t, "run", "确认并在 " + target.on + " 编译", canRun && (cx => v.build(cx)), true)));
}

export function render(v, t) {
  return v_flex().id("sync-frame").track_focus(v.handle).size_full().min_h(0).bg(t.surface).text_color(t.foreground)
    .on_action("overlay.close", (_e, cx) => { cx.stop_propagation(); v.dismiss(); })
    .child(line().px(18).py(14).border_b(1).border_color(t.border).flex_none()
      .child(button(t, "sessions", "代码同步", !v.busy && (cx => v.switchPage("sync", cx)), v.page === "sync"))
      .child(button(t, "project", "到 Mac 上编译", !v.busy && (cx => v.switchPage("build", cx)), v.page === "build"))
      .child(grow())
      .child(button(t, "close", "关闭", !v.busy && (() => v.dismiss()))))
    .child(v_flex().id("sync-" + v.page + "-content").min_h(0).flex_1().overflow_y_scrollbar().p(18)
      .child(v.page === "build" ? project(v, t) : sessions(v, t)))
    .when(Boolean(v.busy || v.notice || v.error), el => el.child(line().flex_none().px(18).py(10).border_t(1).border_color(t.border)
      .when(Boolean(v.busy), row => row.child(spinner(t)))
      .child(note(t, visible(v.busy || v.error || v.notice), v.error ? t.blocked : t.foreground))));
}
