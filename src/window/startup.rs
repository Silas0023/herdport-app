//! Gate the first interactive view on a specific remote core and its layout.
//! Selection is local to this desktop. Terminals and the layout live on the VPS.
use super::*;
use std::sync::mpsc::{self, Receiver, TryRecvError};

const KEY: &str = "remote.startup";

#[derive(Default)]
pub(super) struct Startup {
    pending: Option<Pending>,
    welcome: bool,
    // A late first layout (e.g. after "Use this computer") can restore its own
    // tabs, but must not take the keyboard away from the chosen machine.
    pub(super) selected: bool,
}

struct Pending {
    id: String,
    name: String,
    state: String,
    reason: Option<String>,
    phase: Phase,
}

#[derive(Default)]
enum Phase {
    #[default]
    Watching,
    Retrying(Receiver<Result<(), String>>),
    Claiming(u64, Receiver<Result<bool, String>>),
    Claimed(u64),
    WaitingForPeer(Instant),
    Opening(Receiver<Value>),
    Failed(String),
}

impl Pending {
    fn target(value: &Value) -> Option<Self> {
        let id = value["id"].as_str()?.trim();
        if id.is_empty() {
            return None;
        }
        Some(Self {
            id: id.to_owned(),
            name: value["name"].as_str().unwrap_or("Remote machine").to_owned(),
            state: "checking".into(),
            reason: None,
            phase: Phase::Watching,
        })
    }

    fn local() -> Self {
        Self { id: String::new(), name: String::new(), state: "connected".into(), reason: None, phase: Phase::Watching }
    }

    fn observe(&mut self, list: &Value) {
        if self.id.is_empty() {
            return;
        }
        // The name is only a label. A replacement VPS can reuse it.
        let entry = list["machines"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|m| m["id"] == self.id && m["temporary"] != true && m["network"] != true);
        let Some(machine) = entry.filter(|m| m["name"].as_str().is_some_and(|n| !n.is_empty())) else {
            self.state = "missing".into();
            self.reason = None;
            return;
        };
        let name = machine["name"].as_str().unwrap();
        let recovered = machine["state"] == "connected" && self.state != "connected" && matches!(self.phase, Phase::Failed(_));
        if recovered || self.name != name && !matches!(self.phase, Phase::Opening(_)) {
            self.phase = Phase::Watching;
        }
        self.name = name.into();
        self.state = machine["state"].as_str().unwrap_or("unreachable").into();
        self.reason = machine["why"].as_str().map(str::to_owned);
    }

    fn description(&self, slot: Option<&crate::mirror_sync::Slot>) -> (&'static str, String) {
        let status = |title, body: &str| (title, body.chars().take(360).collect::<String>());
        match &self.phase {
            Phase::Failed(e) => return status("Couldn’t open terminal", e),
            Phase::Retrying(_) => return status("Reconnecting…", "Checking the SSH connection again."),
            Phase::Opening(_) => return status("Starting a shell…", "Creating the first space on this machine."),
            Phase::Claiming(..) | Phase::Claimed(_) | Phase::WaitingForPeer(_) => {
                return status("Opening workspace…", "Checking for a space started from another computer.");
            }
            Phase::Watching => {}
        }
        match self.state.as_str() {
            "missing" => {
                status("Machine not found", "The saved machine is no longer registered. Choose another default in Machines.")
            }
            "checking" | "connecting" => {
                status("Connecting…", "Waiting for the remote core. Your local terminals stay in the background.")
            }
            "needs_login" => status("SSH authentication required", "Check the account and SSH key in Machines, then retry."),
            "needs_update" => status("Incompatible core", "Install a compatible private build on this machine, then retry."),
            "connected" => match slot.and_then(|s| s.error.as_deref()) {
                Some(e) => status("Layout unavailable", e),
                None => status("Restoring workspace…", "Reading spaces and tabs from the core."),
            },
            _ => {
                let reason = self
                    .reason
                    .as_deref()
                    .unwrap_or("Check the device, your tailnet and the SSH connection. The core will keep trying.");
                let auth = reason.to_ascii_lowercase().contains("permission denied");
                status(if auth { "SSH authentication failed" } else { "Machine offline" }, reason)
            }
        }
    }

    fn space(&self, model: &Model) -> Option<String> {
        let target = (!self.id.is_empty()).then_some(self.name.as_str());
        model
            .active_space()
            .into_iter()
            .chain(model.spaces.iter())
            .find(|s| s.machine.as_deref() == target && !s.tabs.is_empty())
            .map(|s| s.id.clone())
    }
}

impl Startup {
    pub(super) fn new() -> Self {
        let pending = mods::shared(KEY).as_ref().and_then(Pending::target);
        let welcome = pending.is_none() && mods::shared("frame.welcomed").is_none();
        Self { pending, welcome, selected: false }
    }

    pub(super) fn active(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn observe(&mut self, list: &Value) {
        if let Some(p) = &mut self.pending {
            p.observe(list);
        }
    }

    pub(super) fn after_welcome(&mut self) {
        if self.welcome && mods::shared("frame.welcomed").is_some() {
            self.welcome = false;
            self.pending = mods::shared(KEY).as_ref().and_then(Pending::target);
        }
    }

    pub(super) fn status(&self) -> Option<Value> {
        self.pending.as_ref().map(|p| json!({"machine":p.name, "state":p.state}))
    }
}

// A short compare-and-set lease only for an empty remote layout. Without it, two
// desktops opening a new VPS at the same time would each spawn a different shell.
// Scope the claim to a layout version, so closing the last space permits a fresh start.
fn leased(doc: &Value, version: u64, now: u64) -> bool {
    doc["value"]["layout"] == version
        && doc["value"]["until"].as_u64().is_some_and(|until| until > now && until <= now.saturating_add(90))
}

fn claim(core: &Core, machine: &str, version: u64) -> anyhow::Result<bool> {
    let name = format!("{}-startup", crate::brand::DIR);
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH)?.as_secs();
    let doc = core.call("doc.get", json!({"on":machine,"name":name}))?;
    if leased(&doc, version, now) {
        return Ok(false);
    }
    let result = core.call(
        "doc.set",
        json!({
            "on":machine, "name":name, "version":doc["version"],
            "value":{"layout":version, "until":now+45},
        }),
    );
    if result.as_ref().is_err_and(|e| crate::hc::error_kind(e) == Some("conflict")) {
        return Ok(false);
    }
    result?;
    let latest = core.call("doc.get", json!({"on":machine,"name":crate::brand::DIR}))?;
    Ok(latest["version"] == version)
}

fn job<T: Send + 'static>(
    cx: &Context<AppWindow>,
    f: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> Receiver<Result<T, String>> {
    let (tx, rx) = mpsc::channel();
    cx.background_executor()
        .spawn(async move {
            let _ = tx.send(f().map_err(|e| format!("{e:#}")));
        })
        .detach();
    rx
}

fn completed<T>(rx: &Receiver<T>) -> Result<Option<T>, String> {
    match rx.try_recv() {
        Ok(v) => Ok(Some(v)),
        Err(TryRecvError::Empty) => Ok(None),
        Err(TryRecvError::Disconnected) => Err("The request ended early. Please retry.".into()),
    }
}

impl Pending {
    /// Advanced from the existing machine poll. A request can only finish the
    /// selection that owns its receiver. Choosing local drops any late reply.
    fn step(
        &mut self,
        w: &mut AppWindow,
        window: &mut Window,
        cx: &mut Context<AppWindow>,
    ) -> Result<Option<String>, String> {
        match &self.phase {
            Phase::Failed(_) => return Ok(None),
            Phase::Opening(rx) => {
                let Some(v) = completed(rx)? else { return Ok(None) };
                if let Some(e) = v["error"].as_str() {
                    return Err(e.into());
                }
                self.phase = Phase::Watching;
            }
            Phase::Retrying(rx) => {
                let Some(result) = completed(rx)? else { return Ok(None) };
                result?;
                self.phase = Phase::Watching;
            }
            Phase::Claiming(version, rx) => {
                let Some(result) = completed(rx)? else { return Ok(None) };
                if result? {
                    self.phase = Phase::Claimed(*version);
                } else {
                    if let Some(s) = w.documents.get_mut(&self.name) {
                        s.dirty = true;
                    }
                    self.phase = Phase::WaitingForPeer(Instant::now() + Duration::from_secs(2));
                }
            }
            _ => {}
        }
        if self.state != "connected" || (!self.id.is_empty() && self.name.is_empty()) {
            return Ok(None);
        }
        let Some(slot) = w.documents.get(&self.name).filter(|s| s.connected && s.available) else {
            return Ok(None);
        };
        if let Some(space) = self.space(&w.model) {
            return Ok(Some(space));
        }
        if slot.pending.is_some() || slot.dirty {
            return Ok(None);
        }
        if matches!(self.phase, Phase::WaitingForPeer(until) if until > Instant::now()) {
            return Ok(None);
        }

        let on = (!self.id.is_empty()).then(|| self.name.clone());
        let version = slot.version;
        if let Some(machine) = on.clone()
            && !matches!(self.phase, Phase::Claimed(v) if v == version)
        {
            let core = w.core.clone();
            self.phase = Phase::Claiming(version, job(cx, move || claim(&core, &machine, version)));
        } else {
            let launch = w.prepare_space("", None, None, None, None, on, true, window);
            let (tx, rx) = mpsc::channel();
            self.phase = Phase::Opening(rx);
            w.start_launch(launch, "space.new", Some(tx), window, cx);
        }
        Ok(None)
    }

    fn busy(&self) -> bool {
        matches!(self.phase, Phase::Opening(_) | Phase::Claiming(..) | Phase::Claimed(_) | Phase::Retrying(_))
    }
}

impl AppWindow {
    pub(super) fn advance_startup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.draining {
            return;
        }
        let Some(mut pending) = self.startup.pending.take() else {
            return;
        };
        let before = std::mem::discriminant(&pending.phase);
        match pending.step(self, window, cx) {
            Ok(Some(space)) => {
                self.startup.selected = true;
                self.model.active = Some(space);
                self.sync(window, cx);
                self.restore_focus(window, cx);
                cx.notify();
                return;
            }
            Ok(None) => {}
            Err(err) => pending.phase = Phase::Failed(err),
        }
        if before != std::mem::discriminant(&pending.phase) {
            cx.notify();
        }
        self.startup.pending = Some(pending);
    }

    pub(super) fn retry_startup(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.startup.pending.as_mut().filter(|p| !p.busy()) else {
            return;
        };
        if let Some(s) = self.documents.get_mut(&p.name) {
            s.dirty = true;
        }
        p.phase = Phase::Watching;
        if !p.id.is_empty() {
            let core = self.core.clone();
            let id = p.id.clone();
            p.phase = Phase::Retrying(job(cx, move || {
                let list = core.call("machine.list", json!({}))?;
                let machine = list["machines"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|m| m["id"] == id && m["temporary"] != true && m["network"] != true)
                    .ok_or_else(|| anyhow::anyhow!("Machine no longer registered"))?;
                core.call_timeout("machine.connect", json!({"machine": machine["name"]}), Duration::from_secs(25))?;
                Ok(())
            }));
        }
        cx.notify();
    }

    pub(super) fn use_local(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.startup.pending.as_ref().is_some_and(|p| !matches!(p.phase, Phase::Opening(_))) {
            self.startup.pending = Some(Pending::local());
            self.advance_startup(window, cx);
            cx.notify();
        }
    }

    pub(super) fn startup_screen(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.startup.pending.as_ref().unwrap();
        let (title, detail) = p.description(self.documents.get(&p.name));
        let local = p.id.is_empty();
        let name = if local { "This computer".into() } else { p.name.clone() };
        let button = |id: &'static str, label: &'static str, primary: bool| {
            div()
                .id(id)
                .rounded(px(7.))
                .px(px(14.))
                .py(px(9.))
                .cursor_pointer()
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .bg(c(if primary { "accent" } else { "raised" }))
                .text_color(c(if primary { "accent_foreground" } else { "foreground" }))
                .hover(|s| s.opacity(0.8))
                .child(label)
        };
        let content = div().size_full().flex().items_center().justify_center().p(px(20.)).child(
            div()
                .w_full()
                .max_w(px(475.))
                .flex()
                .flex_col()
                .gap(px(16.))
                .rounded(px(14.))
                .bg(c("surface"))
                .border_1()
                .border_color(c("border"))
                .p(px(26.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_size(px(13.))
                        .text_color(c("muted"))
                        .child(div().size(px(8.)).rounded_full().bg(c(if title.ends_with('…') {
                            "working"
                        } else {
                            "blocked"
                        })))
                        .child(crate::brand::DISPLAY)
                        .child(" / ")
                        .child(div().flex_1().truncate().child(name)),
                )
                .child(div().text_size(px(21.)).font_weight(FontWeight::SEMIBOLD).child(title))
                .child(div().text_size(px(14.)).line_height(px(21.)).text_color(c("muted")).child(detail))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(8.))
                        .pt(px(4.))
                        .when(!p.busy(), |d| {
                            d.child(
                                button("retry-remote", "Retry", true)
                                    .on_click(cx.listener(|this, _, _, cx| this.retry_startup(cx))),
                            )
                        })
                        .when(!local && !matches!(p.phase, Phase::Opening(_)), |d| {
                            d.child(
                                button("startup-local", "Use this computer", false)
                                    .on_click(cx.listener(|this, _, w, cx| this.use_local(w, cx))),
                            )
                            .child(button("startup-settings", "Machines…", false).on_click(
                                cx.listener(|this, _, w, cx| {
                                    this.startup.pending = None;
                                    this.startup.selected = true;
                                    this.run("app.settings", json!({"section":"machines"}), w, cx);
                                    cx.notify();
                                }),
                            ))
                        }),
                ),
        );
        div()
            .size_full()
            .track_focus(&self.focus)
            .bg(c("background"))
            .text_color(c("foreground"))
            .font_family(settings::get().ui_font_family.clone())
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "enter" {
                    this.retry_startup(cx);
                }
                cx.stop_propagation();
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, w, _| this.drag_window(ev, w)))
            .child(self.window_frame(content.into_any_element(), window, cx))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Pending, leased};
    use serde_json::{json, Value};

    #[test]
    fn startup_is_bound_to_a_permanent_id_not_an_alias() {
        assert!(Pending::target(&Value::Null).is_none());
        assert!(Pending::target(&json!({"name":"box"})).is_none());
        let mut p = Pending::target(&json!({"id":"a","name":"box"})).unwrap();
        for m in [
            json!({"name":"box","id":"b","state":"connected"}),
            json!({"name":"box","id":"a","temporary":true,"state":"connected"}),
            json!({"name":"box","id":"a","network":true,"state":"connected"}),
            json!({"name":"","id":"a","state":"connected"}),
        ] {
            p.observe(&json!({"machines":[m]}));
            assert_eq!(p.state, "missing");
        }
        p.observe(&json!({"machines":[{"id":"a","name":"new","state":"connected"}]}));
        assert_eq!(p.name, "new");
        assert_eq!(p.state, "connected");
    }

    #[test]
    fn startup_claim_expires_and_only_applies_to_its_layout_version() {
        let doc = json!({"value":{"layout":4,"until":85}});
        assert!(leased(&doc, 4, 40));
        assert!(!leased(&doc, 5, 40));
        assert!(!leased(&doc, 4, 85));
        assert!(!leased(&json!({"value":{"layout":4,"until":10000}}), 4, 40));
    }
}
