//! Cycle 17 upstream parity tests for `anomalyco/opentui` `#2204` and `#2205`
//! (`cellblit::slot`: hierarchical dot-path plugin slot tree and resolver).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use cellblit::slot::{
    self, ClaimId, Kind, Mount, MountError, Owner, Placement, Slot, SlotPart, Tree, WeakSlot,
};
use serde_json::{Value, json};

type TestResult = Result<(), Box<dyn std::error::Error>>;
type EventLog = Rc<RefCell<Vec<String>>>;
type SetInputFn = Box<dyn Fn(&String) -> bool>;

struct TrackedMount {
    label: RefCell<String>,
    log: EventLog,
    detached: Cell<bool>,
    nested: RefCell<Option<Slot<String, Self>>>,
    on_drop: RefCell<Option<Box<dyn FnOnce()>>>,
    on_input: Option<SetInputFn>,
}

impl TrackedMount {
    fn new(log: &EventLog, label: impl Into<String>) -> Self {
        let label = label.into();
        log.borrow_mut().push(format!("+{label}"));
        Self {
            label: RefCell::new(label),
            log: log.clone(),
            detached: Cell::new(false),
            nested: RefCell::new(None),
            on_drop: RefCell::new(None),
            on_input: None,
        }
    }

    fn text(&self) -> String {
        self.label.borrow().clone()
    }
}

impl Mount<String> for TrackedMount {
    fn set_input(&self, input: &String) -> bool {
        self.on_input.as_ref().is_some_and(|hook| hook(input))
    }

    fn on_detach(&self) {
        self.detached.set(true);
    }
}

impl Drop for TrackedMount {
    fn drop(&mut self) {
        self.log
            .borrow_mut()
            .push(format!("-{}", self.label.borrow()));
        if let Some(callback) = self.on_drop.borrow_mut().take() {
            callback();
        }
    }
}

type TestTree = Tree<String, TrackedMount>;
type TestSlot = Slot<String, TrackedMount>;
type TestWeakSlot = WeakSlot<String, TrackedMount>;

fn make_claim(
    log: &EventLog,
    label: &'static str,
) -> impl Fn(&String, TestWeakSlot) -> TrackedMount + 'static {
    let log = log.clone();
    move |_, _| TrackedMount::new(&log, label)
}

fn take_log(log: &EventLog) -> Vec<String> {
    std::mem::take(&mut *log.borrow_mut())
}

fn render_slot(slot: &TestSlot, content_label: Option<&str>) -> Vec<String> {
    let mut rows = Vec::new();
    slot.visit_parts(|part| match part {
        SlotPart::Content => {
            if let Some(label) = content_label {
                rows.push(label.to_owned());
            }
        }
        SlotPart::Mount(mount) => {
            if let Some(child) = mount.nested.borrow().as_ref() {
                let child_rows = render_slot(child, None);
                if child_rows.is_empty() {
                    rows.push(mount.text());
                } else {
                    rows.push(format!("{} {}", mount.text(), child_rows.join(" ")));
                }
            } else {
                rows.push(mount.text());
            }
        }
    });
    rows
}

fn resolution_to_json(resolution: &slot::Resolution) -> Value {
    let mut placed = serde_json::Map::new();
    for (path, slotted) in &resolution.placed {
        let mut entry = serde_json::Map::new();
        for (kind, list) in [
            ("before", &slotted.before),
            ("prepend", &slotted.prepend),
            ("append", &slotted.append),
            ("after", &slotted.after),
        ] {
            if !list.is_empty() {
                entry.insert(kind.into(), json!(list));
            }
        }
        if let Some(replace) = slotted.replace {
            entry.insert("replace".into(), json!(replace));
        }
        placed.insert(path.clone(), entry.into());
    }
    json!({
        "placed": placed,
        "suppressed": resolution.suppressed,
        "degraded": resolution.degraded,
    })
}

#[test]
fn t1_resolver_passes_upstream_conformance_table() -> TestResult {
    let table: Value = serde_json::from_str(include_str!("fixtures/slots_conformance.json"))?;

    let contains_rows = table["contains"]
        .as_array()
        .ok_or("missing contains array")?;
    assert_eq!(contains_rows.len(), 6);
    for row in contains_rows {
        let ancestor = row[0].as_str().ok_or("ancestor string")?;
        let path = row[1].as_str().ok_or("path string")?;
        let expected = row[2].as_bool().ok_or("expected bool")?;
        assert_eq!(slot::contains(ancestor, path), expected, "{row}");
    }
    // Negative control: sibling prefix without dot boundary must not match.
    assert!(!slot::contains("side", "sidebar"));
    assert!(slot::contains("side", "side.child"));

    let rows = table["rows"].as_array().ok_or("missing rows array")?;
    assert_eq!(rows.len(), 22);
    for row in rows {
        let name = row[0].as_str().ok_or("row name")?;
        let path_set = row[1].as_str().ok_or("path set")?;
        let path_values = table["paths"][path_set]
            .as_array()
            .ok_or("missing path set")?;
        let mut paths = Vec::with_capacity(path_values.len());
        for value in path_values {
            paths.push(value.as_str().ok_or("path string")?);
        }

        let claim_values = row[2].as_array().ok_or("claims array")?;
        let mut claims = Vec::with_capacity(claim_values.len());
        for claim in claim_values {
            let kind = match claim[0].as_str().ok_or("kind string")? {
                "before" => Kind::Before,
                "prepend" => Kind::Prepend,
                "append" => Kind::Append,
                "after" => Kind::After,
                "replace" => Kind::Replace,
                other => return Err(format!("unexpected kind {other}").into()),
            };
            let target = claim[1].as_str().ok_or("target string")?;
            claims.push(Placement::new(kind, target));
        }

        let actual = resolution_to_json(&slot::resolve(&paths, &claims));
        assert_eq!(actual, row[3], "conformance vector `{name}`");
    }

    // Negative control: unmounted replace is suppressed, never degraded or placed.
    let unmounted_replace = slot::resolve(
        &["prompt.footer"],
        &[Placement::replace("prompt.footer.missing")],
    );
    assert_eq!(unmounted_replace.placed.len(), 0);
    assert_eq!(unmounted_replace.suppressed, vec![(0, None)]);
    assert_eq!(unmounted_replace.degraded.len(), 0);
    Ok(())
}

#[test]
fn t2_slot_composition_order_replace_hot_reload_and_ranking() -> TestResult {
    let log = EventLog::default();
    let tree = TestTree::new();
    let a = tree.owner("a");
    let b = tree.owner("b");

    let c_a0 = a.claim(Placement::append("footer"), make_claim(&log, "a0"))?;
    let c_a1 = a.claim(Placement::before("footer"), make_claim(&log, "a1"))?;
    let _c_b0 = b.claim(Placement::prepend("footer"), make_claim(&log, "b0"))?;
    let _c_b1 = b.claim(Placement::after("footer"), make_claim(&log, "b1"))?;
    let _c_b2 = b.claim(Placement::append("footer"), make_claim(&log, "b2"))?;
    assert_eq!(c_a0.raw(), 0);
    assert_eq!(c_a1.raw(), 1);

    let footer = tree.mount("footer", String::new())?;
    assert_eq!(footer.path(), "footer");
    assert!(!footer.is_empty());
    assert_eq!(
        render_slot(&footer, Some("content")),
        vec!["a1", "b0", "content", "a0", "b2", "b1"]
    );
    assert_eq!(take_log(&log), vec!["+a1", "+b0", "+a0", "+b2", "+b1"]);

    // Verify `parts()` agrees with `visit_parts`, then release the owned snapshot
    // handles so replaced mounts drop immediately on the next settle.
    {
        let parts = footer.parts();
        assert_eq!(parts.len(), 6);
        assert!(matches!(parts[2], SlotPart::Content));
    }

    // Replace suppresses content and interior claims; outside anchors keep their mounts.
    let c = tree.owner("c");
    let replace_id = c.claim(Placement::replace("footer"), make_claim(&log, "c0"))?;
    tree.settle();
    assert_eq!(
        render_slot(&footer, Some("content")),
        vec!["a1", "c0", "b1"]
    );
    assert_eq!(take_log(&log), vec!["-b0", "-a0", "-b2", "+c0"]);
    assert_eq!(
        tree.resolution()
            .placed
            .get("footer")
            .and_then(|placed| placed.replace),
        Some(replace_id)
    );

    c.reset();
    tree.settle();
    assert_eq!(
        render_slot(&footer, Some("content")),
        vec!["a1", "b0", "content", "a0", "b2", "b1"]
    );
    assert_eq!(take_log(&log), vec!["-c0", "+b0", "+a0", "+b2"]);

    // Hot reload keeps owner `a`'s position; `order` moves owners in place without remounting.
    a.reset();
    let _ = a.claim(Placement::append("footer"), make_claim(&log, "A0"))?;
    tree.settle();
    assert_eq!(
        render_slot(&footer, Some("content")),
        vec!["b0", "content", "A0", "b2", "b1"]
    );
    tree.order(&["b", "a", "b"]);
    tree.settle();
    assert_eq!(
        render_slot(&footer, Some("content")),
        vec!["b0", "content", "b2", "A0", "b1"]
    );
    assert_eq!(take_log(&log), vec!["-a1", "-a0", "+A0"]);

    // `each` visits mounted claims without mutating composition.
    let mut visited = Vec::new();
    footer.each(|mount| visited.push(mount.text()));
    assert_eq!(visited, vec!["b1", "b0", "b2", "A0"]);

    // Pre-open ranking, stale removed handles, `unclaim`, and `clear`.
    tree.clear();
    tree.settle();
    assert!(footer.is_empty());
    assert_eq!(render_slot(&footer, Some("content")), vec!["content"]);
    // Stale handle `a` from before `clear` is a no-op.
    let _ = a.claim(Placement::append("footer"), make_claim(&log, "stale"))?;
    tree.settle();
    assert!(footer.is_empty());

    // Ranking `["b", "a"]` survived `clear`; opening `c`, `a`, `b` orders them `c`, `b`, `a`.
    let c2 = tree.owner("c");
    let a2 = tree.owner("a");
    let b2 = tree.owner("b");
    let id_c = c2.claim(Placement::append("footer"), make_claim(&log, "C"))?;
    let id_a = a2.claim(Placement::append("footer"), make_claim(&log, "A"))?;
    let _id_b = b2.claim(Placement::append("footer"), make_claim(&log, "B"))?;
    tree.settle();
    assert_eq!(render_slot(&footer, None), vec!["C", "B", "A"]);

    assert!(a2.unclaim(id_a));
    assert!(!a2.unclaim(id_a));
    assert!(!b2.unclaim(id_c));
    tree.settle();
    assert_eq!(render_slot(&footer, None), vec!["C", "B"]);

    let b2_stale = b2;
    tree.owner("b").remove();
    let _ = b2_stale.claim(Placement::append("footer"), make_claim(&log, "ghost"))?;
    tree.settle();
    assert_eq!(render_slot(&footer, None), vec!["C"]);
    Ok(())
}

#[test]
fn t3_mount_input_updates_reentrancy_and_panic_recovery() -> TestResult {
    // 1. In-place `set_input` retention vs re-render (new mount created before old drops).
    let log = EventLog::default();
    let tree = TestTree::new();
    let a = tree.owner("a");
    let e = tree.owner("e");
    let _ = a.claim(Placement::append("footer"), make_claim(&log, "a"))?;
    let logged = log.clone();
    let seen_input = Rc::new(RefCell::new(String::new()));
    let seen_hook = seen_input.clone();
    let _ = e.claim(Placement::append("footer"), move |input, _| {
        let mut mount = TrackedMount::new(&logged, input.clone());
        let seen_hook = seen_hook.clone();
        mount.on_input = Some(Box::new(move |next| {
            *seen_hook.borrow_mut() = next.clone();
            true
        }));
        mount
    })?;

    let footer = tree.mount("footer", "v1".into())?;
    assert_eq!(take_log(&log), vec!["+a", "+v1"]);
    footer.set_input("v2".into());
    // `a` re-rendered (+a before -a); `e` accepted input in place without re-rendering.
    assert_eq!(take_log(&log), vec!["+a", "-a"]);
    assert_eq!(*seen_input.borrow(), "v2");
    // Identical input is a no-op.
    footer.set_input("v2".into());
    assert_eq!(take_log(&log), Vec::<String>::new());

    // 2. Callback re-entrancy: `each` mounting a slot or setting input, and render setting input.
    let log2 = EventLog::default();
    let tree2 = TestTree::new();
    let o2 = tree2.owner("o");
    for label in ["x", "y"] {
        let log_clone = log2.clone();
        let _ = o2.claim(Placement::append("footer"), move |input, slot| {
            if label == "x"
                && input.is_empty()
                && let Some(strong) = slot.upgrade()
            {
                strong.set_input("2".into());
            }
            TrackedMount::new(&log_clone, format!("{label}{input}"))
        })?;
    }
    let f2 = tree2.mount("footer", String::new())?;
    assert_eq!(render_slot(&f2, None), vec!["x2", "y2"]);

    // 3. A mount whose drop removes a pending claim prevents that claim from rendering.
    let log3 = EventLog::default();
    let tree3 = TestTree::new();
    let weak_tree = Rc::downgrade(&tree3);
    let log3_clone = log3.clone();
    let _ = tree3
        .owner("a")
        .claim(Placement::append("footer"), move |_, _| {
            let mount = TrackedMount::new(&log3_clone, "a");
            let weak_tree = weak_tree.clone();
            *mount.on_drop.borrow_mut() = Some(Box::new(move || {
                if let Some(t) = weak_tree.upgrade() {
                    t.owner("b").reset();
                }
            }));
            mount
        })?;
    let f3 = tree3.mount("footer", String::new())?;
    take_log(&log3);
    tree3.owner("a").reset();
    let _ = tree3
        .owner("b")
        .claim(Placement::append("footer"), make_claim(&log3, "b"))?;
    tree3.settle();
    assert_eq!(render_slot(&f3, None), Vec::<String>::new());
    assert_eq!(take_log(&log3), vec!["-a"]);

    // 4. Two claims setting each other's slot input stop at the pass bound without leaking mounts.
    let log4 = EventLog::default();
    let tree4 = TestTree::new();
    let o4 = tree4.owner("o");
    let next = Rc::new(Cell::new(0_u32));
    let slots: Rc<RefCell<Vec<TestWeakSlot>>> = Rc::default();
    for (label, at, other) in [("p_claim", "p", 1_usize), ("q_claim", "q", 0_usize)] {
        let slots = slots.clone();
        let next = next.clone();
        let log4 = log4.clone();
        let _ = o4.claim(Placement::append(at), move |_, _| {
            next.set(next.get() + 1);
            if let Some(target) = slots.borrow().get(other).and_then(WeakSlot::upgrade) {
                target.set_input(next.get().to_string());
            }
            TrackedMount::new(&log4, label)
        })?;
    }
    let p = tree4.mount("p", String::new())?;
    let q = tree4.mount("q", String::new())?;
    slots.borrow_mut().extend([p.downgrade(), q.downgrade()]);
    take_log(&log4);
    p.set_input("go".into());
    let events = take_log(&log4);
    let mounted = events.iter().filter(|e| e.starts_with('+')).count();
    let dropped = events.iter().filter(|e| e.starts_with('-')).count();
    assert!(
        mounted > 2,
        "expected multiple ping-pong passes: {events:?}"
    );
    assert_eq!(dropped, mounted, "every replaced mount must drop cleanly");
    o4.reset();
    tree4.settle();
    assert_eq!(take_log(&log4), vec!["-p_claim", "-q_claim"]);

    // 5. Caught panic inside `batch` still releases the settling guard so later settles work.
    let log5 = EventLog::default();
    let tree5 = TestTree::new();
    let f5 = tree5.mount("footer", String::new())?;
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        tree5.batch(|| {
            std::panic::resume_unwind(Box::new("simulated batch failure"));
        });
    }));
    assert!(caught.is_err());
    let _ = tree5
        .owner("o")
        .claim(Placement::append("footer"), make_claim(&log5, "recovered"))?;
    tree5.settle();
    assert_eq!(render_slot(&f5, None), vec!["recovered"]);
    Ok(())
}

#[test]
fn t4_deferred_settle_batch_nesting_degradation_and_mount_errors() -> TestResult {
    // 1. Deferred settle hook receives queued settle on external changes, not before flush.
    let log = EventLog::default();
    let pending_settles: Rc<RefCell<Vec<Rc<TestTree>>>> = Rc::default();
    let pending_hook = pending_settles.clone();
    let tree = TestTree::with_defer(move |t| pending_hook.borrow_mut().push(t));
    let flush = |queue: &Rc<RefCell<Vec<Rc<TestTree>>>>| {
        let items = std::mem::take(&mut *queue.borrow_mut());
        for t in items {
            t.settle();
        }
    };

    let side = tree.mount("side", String::new())?;
    let side_a = RefCell::new(Some(side.mount("side.a", String::new())?));
    let o: Owner<String, TrackedMount> = tree.owner("o");
    let _ = o.claim(Placement::append("side.a"), make_claim(&log, "a"))?;
    assert_eq!(take_log(&log), Vec::<String>::new(), "claim defers settle");
    assert_eq!(pending_settles.borrow().len(), 1);
    flush(&pending_settles);
    assert_eq!(take_log(&log), vec!["+a"]);

    // Dropping the last slot of `side.a` degrades its claim onto `side` at settle.
    drop(side_a.take());
    assert_eq!(pending_settles.borrow().len(), 1);
    flush(&pending_settles);
    assert!(!side.is_empty());
    assert_eq!(render_slot(&side, None), vec!["a"]);

    // 2. `batch` mounts parent and child without intermediate degradation onto the parent.
    for (batched, expected) in [(false, vec!["+s", "-s", "+s"]), (true, vec!["+s"])] {
        let blog = EventLog::default();
        let btree = TestTree::new();
        let _ = btree
            .owner("o")
            .claim(Placement::append("footer.status"), make_claim(&blog, "s"))?;
        let mount_pair = || -> Result<(TestSlot, TestSlot), MountError> {
            let footer = btree.mount("footer", String::new())?;
            let status = footer.mount("footer.status", String::new())?;
            Ok((footer, status))
        };
        let (_footer, status) = if batched {
            btree.batch(mount_pair)?
        } else {
            mount_pair()?
        };
        assert_eq!(render_slot(&status, None), vec!["s"]);
        assert_eq!(take_log(&blog), expected, "batched={batched}");
    }

    // 3. Nested slot mounted by a claim stays live across parent re-render, degrades when hidden.
    let nlog = EventLog::default();
    let ntree = TestTree::new();
    let nf = ntree.owner("f");
    let ns = ntree.owner("s");
    let nlog_f = nlog.clone();
    let _ = nf.claim(Placement::append("footer"), move |input, weak_slot| {
        let mount = TrackedMount::new(&nlog_f, "footer");
        if input != "hide"
            && let Ok(child) = weak_slot.mount("footer.status", input.clone())
        {
            *mount.nested.borrow_mut() = Some(child);
        }
        mount
    })?;
    let status_id: ClaimId = ns.claim(
        Placement::append("footer.status"),
        make_claim(&nlog, "status"),
    )?;
    let nfooter = ntree.mount("footer", String::new())?;
    assert_eq!(
        render_slot(&nfooter, Some("content")),
        vec!["content", "footer status"]
    );
    assert_eq!(take_log(&nlog), vec!["+footer", "+status"]);

    nfooter.set_input("hide".into());
    assert_eq!(
        render_slot(&nfooter, Some("content")),
        vec!["content", "footer", "status"]
    );
    assert_eq!(
        ntree.resolution().degraded,
        vec![(status_id, "footer".to_owned())]
    );

    nfooter.set_input("show".into());
    assert_eq!(
        render_slot(&nfooter, Some("content")),
        vec!["content", "footer status"]
    );

    // 4. Containment, invalid path, and unmounted weak-slot error contracts + Display messages.
    assert_eq!(
        nfooter.mount("footerx.status", String::new()).map(|_| ()),
        Err(MountError::NotContained {
            path: "footerx.status".into(),
            within: "footer".into(),
        })
    );
    assert_eq!(
        nfooter.mount("footer", String::new()).map(|_| ()),
        Err(MountError::NotContained {
            path: "footer".into(),
            within: "footer".into(),
        })
    );
    for bad in ["", "footer.", ".footer", "footer..x", "footerx..y"] {
        let expected = Err(MountError::InvalidPath { path: bad.into() });
        assert_eq!(
            slot::validate_path(bad),
            Err(MountError::InvalidPath { path: bad.into() })
        );
        assert_eq!(ntree.mount(bad, String::new()).map(|_| ()), expected);
        assert_eq!(nfooter.mount(bad, String::new()).map(|_| ()), expected);
        assert_eq!(
            ns.claim(Placement::append(bad), make_claim(&nlog, "bad"))
                .map(|_| ()),
            expected
        );
    }
    assert_eq!(slot::validate_path("footer.status"), Ok("footer.status"));

    // Multiple slots for the same path keep it mounted until the last drops.
    let first = ntree.mount("multi.a", String::new())?;
    let second = ntree.mount("multi.a", String::new())?;
    let multi = ntree.mount("multi", String::new())?;
    let _ = ns.claim(Placement::append("multi.a"), make_claim(&nlog, "m"))?;
    ntree.settle();
    assert!(multi.is_empty() && !first.is_empty() && !second.is_empty());
    drop(first);
    ntree.settle();
    assert!(multi.is_empty());
    drop(second);
    ntree.settle();
    assert!(!multi.is_empty());

    // WeakSlot checks InvalidPath before Unmounted and returns Unmounted once dropped.
    let weak_multi = multi.downgrade();
    assert!(weak_multi.upgrade().is_some());
    drop(multi);
    assert!(weak_multi.upgrade().is_none());
    let unmounted = MountError::Unmounted {
        path: "multi.x".into(),
        within: "multi".into(),
    };
    assert_eq!(
        weak_multi.mount("multi.x", String::new()).map(|_| ()),
        Err(unmounted.clone())
    );
    let invalid = MountError::InvalidPath {
        path: "multi..x".into(),
    };
    assert_eq!(
        weak_multi.mount("multi..x", String::new()).map(|_| ()),
        Err(invalid.clone())
    );
    assert!(unmounted.to_string().contains("no longer mounted"));
    assert!(invalid.to_string().contains("between dots is empty"));
    assert!(
        MountError::NotContained {
            path: "a".into(),
            within: "b".into(),
        }
        .to_string()
        .contains("does not extend it")
    );
    Ok(())
}
