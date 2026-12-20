// Exercises the real AppWindow command and startup paths without a desktop session.
#[test]
fn startup_never_falls_back_or_steals_focus() {
    in_own_process("remote_selection");
}

#[gpui::test]
fn remote_selection(cx: &mut gpui::TestAppContext) {
    use serde_json::json;
    if !running_alone("remote_selection") {
        return;
    }
    let (view, cx) = open_window(cx, "unused", "", json!({"id":"test","type":"row","children":[]}));
    let (tx, events) = std::sync::mpsc::channel();
    let core = crate::hc::with_test_rpc(move |req| match req["method"].as_str()? {
        "machine.list" => Some(Ok(json!({"machines":[{"id":"vps-id","name":"renamed","state":"needs_login"}]}))),
        "machine.connect" => {
            tx.send(req["params"]["machine"].clone()).unwrap();
            Some(Ok(json!({"state":"connecting"})))
        }
        "terminal.run" => {
            tx.send(req["params"]["on"].clone()).unwrap();
            Some(Ok(json!({"address":"t1"})))
        }
        _ => Some(Ok(json!({}))),
    });
    view.update_in(cx, |w, window, cx| {
        w.core = core;
        let local = w.documents.entry(String::new()).or_default();
        local.available = true;
        local.connected = true;
        local.dirty = false;
        crate::mods::set_shared("remote.startup".into(), json!({"id":"vps-id","name":"old"}));
        w.startup = super::startup::Startup::new();
        for machine in [
            json!({"id":"other","name":"old","state":"connected"}),
            json!({"id":"vps-id","name":"renamed","state":"unreachable"}),
            json!({"id":"vps-id","name":"renamed","state":"needs_login"}),
        ] {
            w.documents_updated(Some(json!({"machines":[machine]})), vec![], window, cx);
            w.advance_startup(window, cx);
            assert!(w.startup.active());
            assert!(w.run_as("space.new", json!({}), true, window, cx)["error"].is_string());
            assert!(w.model.spaces.is_empty() && w.pending_launches.is_empty());
        }
        w.retry_startup(cx);
        w.retry_startup(cx);
    });
    cx.run_until_parked();
    assert_eq!(events.try_recv().unwrap(), "renamed");
    assert!(events.try_recv().is_err());
    view.update_in(cx, |w, window, cx| {
        w.advance_startup(window, cx);
        assert!(w.startup.active());
        w.use_local(window, cx);
        w.use_local(window, cx);
    });
    cx.run_until_parked();
    assert_eq!(events.try_recv().unwrap(), serde_json::Value::Null);
    view.update_in(cx, |w, window, cx| {
        w.advance_startup(window, cx);
        assert!(!w.startup.active());
        let current = w.model.active.clone().unwrap();
        assert!(w.model.active_space().unwrap().machine.is_none());

        // The original preference is still remote on the next start.
        let mut other = crate::model::Model::default();
        other.add_space("s", "", "", crate::model::Tab::new("a", "", "p", "t1"));
        let doc = crate::mirror::Document::capture(&other, None);
        other.spaces[0].machine = Some("renamed".to_string());
        other.spaces[0].id = "renamed/s".into();
        other.active = Some("renamed/s".into());
        w.initial_view = Some(crate::mirror::View::capture(&other));
        let list = json!({"machines":[{"id":"vps-id","name":"renamed","state":"connected"}]});
        w.documents_updated(Some(list.clone()), vec![], window, cx);
        w.documents_updated(None, vec![("renamed".into(), crate::mirror_sync::Outcome::Read(doc, 1))], window, cx);
        w.advance_startup(window, cx);
        assert_eq!(w.model.active.as_ref(), Some(&current));
        w.startup = super::startup::Startup::new();
        w.documents_updated(Some(list), vec![], window, cx);
        w.advance_startup(window, cx);
        assert_eq!(w.model.active.as_deref(), Some("renamed/s"));
        assert!(!w.startup.active());
    });
    assert!(events.try_recv().is_err());
}

#[test]
fn private_build_has_no_upstream_update_prompt() {
    in_own_process("private_update_prompt");
}

#[gpui::test]
fn private_update_prompt(cx: &mut gpui::TestAppContext) {
    if !running_alone("private_update_prompt") {
        return;
    }
    let (view, cx) = open_window(cx, "unused", "", serde_json::json!({"id":"test","type":"row","children":[]}));
    view.update_in(cx, |w, _, cx| {
        assert!(crate::brand::UPDATES.is_none());
        w.update_success = true;
        assert!(w.render_update_pill(cx).is_none());
        w.update_ready = Some("stale version".to_owned());
        assert!(w.render_update_pill(cx).is_none());
        assert!(crate::update_notes::spotlights().is_empty());
    });
}
