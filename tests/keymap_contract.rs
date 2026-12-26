//! Behaviour tests for the keymap binding contract.
//!
//! The rules come from the keymap binding contract and the doc
//! comments in `src/input/keymap.rs`. The module is private, so the tests use
//! the re-exports in `cellblit::input`. The key type is `&'static str`
//! to show that the contract never compares or hashes keys.

use cellblit::input::{
    Binding, BindingConfig, BindingDefaults, BindingEvent, BindingItem, BindingLookup,
    BindingMetadata, BindingValue, CommandDefaults,
};

type TestBinding = Binding<(), &'static str>;
type TestConfig = BindingConfig<(), &'static str>;
type TestValue = BindingValue<(), &'static str>;
type TestLookup = BindingLookup<(), &'static str>;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn keys_of(bindings: &[TestBinding]) -> Vec<&'static str> {
    bindings.iter().map(|b| *b.key()).collect()
}

fn refs_keys(bindings: &[&TestBinding]) -> Vec<&'static str> {
    bindings.iter().map(|b| *b.key()).collect()
}

fn commands_of(bindings: &[TestBinding]) -> Vec<&str> {
    bindings.iter().map(TestBinding::command).collect()
}

fn sample_config() -> TestConfig {
    let mut config = TestConfig::new();
    config.set("save", TestValue::keys(["ctrl+s", "f2"]));
    config.set("quit", TestValue::key("ctrl+q"));
    config.set("open", TestValue::keys(["ctrl+o", "f3"]));
    config
}

// ADR 2: "the order of a lookup is the order commands were first configured".
#[test]
fn bindings_list_follows_configuration_order_of_commands() -> TestResult {
    let lookup = TestLookup::new(sample_config());
    assert_eq!(
        keys_of(lookup.bindings()),
        vec!["ctrl+s", "f2", "ctrl+q", "ctrl+o", "f3"]
    );
    Ok(())
}

// Doc: "One command's bindings, in the order they were configured."
#[test]
fn get_returns_one_commands_bindings_in_configured_order() -> TestResult {
    let lookup = TestLookup::new(sample_config());
    assert_eq!(keys_of(lookup.get("open")), vec!["ctrl+o", "f3"]);
    assert_eq!(keys_of(lookup.get("save")), vec!["ctrl+s", "f2"]);
    Ok(())
}

// ADR 5: "`get` returns an empty borrow for a command that is not configured".
#[test]
fn get_returns_empty_for_unknown_command() -> TestResult {
    let lookup = TestLookup::new(sample_config());
    assert_eq!(lookup.get("nothing"), []);
    Ok(())
}

// ADR 5: "`has` answers the existence question directly."
#[test]
fn has_is_true_for_configured_and_false_for_unknown_commands() -> TestResult {
    let lookup = TestLookup::new(sample_config());
    assert!(lookup.has("quit"));
    assert!(lookup.has("save"));
    assert!(!lookup.has("nothing"));
    assert!(!lookup.has("Quit"));
    assert!(!lookup.has(""));
    Ok(())
}

// ADR 2: "an empty item list removes the entry too."
#[test]
fn empty_item_list_removes_the_command_from_the_lookup() -> TestResult {
    let mut config = sample_config();
    config.set("quit", TestValue::keys([]));
    let lookup = TestLookup::new(config);
    assert!(!lookup.has("quit"));
    assert_eq!(lookup.get("quit"), []);
    assert_eq!(
        keys_of(lookup.bindings()),
        vec!["ctrl+s", "f2", "ctrl+o", "f3"]
    );
    Ok(())
}

// Doc: "A bare key. The command comes from the configuration entry."
#[test]
fn bare_key_takes_its_command_from_the_configuration_entry() -> TestResult {
    let lookup = TestLookup::new(sample_config());
    assert_eq!(
        commands_of(lookup.bindings()),
        vec!["save", "save", "quit", "open", "open"]
    );
    Ok(())
}

// Doc: "Its command is the configuration entry's command; the rest of its
// metadata is kept."
#[test]
fn binding_object_keeps_its_metadata_but_takes_the_entrys_command() -> TestResult {
    let object = TestBinding::new("ctrl+s", "wrong-name")
        .with_description("Write the file")
        .with_metadata(BindingMetadata {
            description: Some("Write the file".to_owned()),
            event: Some(BindingEvent::Release),
            prevent_default: Some(true),
            fallthrough: None,
        });
    let mut config = TestConfig::new();
    config.set("save", TestValue::binding(object));
    let lookup = TestLookup::new(config);
    let found = lookup.get("save");
    assert_eq!(found.len(), 1);
    let binding = found.first().ok_or("save has a binding")?;
    assert_eq!(binding.command(), "save");
    assert_eq!(binding.description(), Some("Write the file"));
    assert_eq!(binding.metadata().event, Some(BindingEvent::Release));
    assert_eq!(binding.metadata().prevent_default, Some(true));
    assert_eq!(binding.metadata().fallthrough, None);
    assert!(!lookup.has("wrong-name"));
    Ok(())
}

// Doc: "`T` is the renderable target a binding may be scoped to."
#[test]
fn binding_target_is_kept_through_the_lookup() -> TestResult {
    let scoped: Binding<u32, &'static str> = Binding::new("enter", "go").with_target(7);
    let mut config: BindingConfig<u32, &'static str> = BindingConfig::new();
    config.set("go", BindingValue::binding(scoped));
    let lookup = BindingLookup::new(config);
    let binding = lookup.get("go").first().ok_or("go has a binding")?;
    assert_eq!(binding.target(), Some(&7));
    Ok(())
}

// Doc: "A single bare key."
#[test]
fn value_key_produces_one_bare_key_item() -> TestResult {
    assert_eq!(
        TestValue::key("a"),
        BindingValue::Items(vec![BindingItem::Key("a")])
    );
    Ok(())
}

// Doc: "Several bare keys, tried in the order given."
#[test]
fn value_keys_produces_bare_key_items_in_the_order_given() -> TestResult {
    assert_eq!(
        TestValue::keys(["b", "a", "c"]),
        BindingValue::Items(vec![
            BindingItem::Key("b"),
            BindingItem::Key("a"),
            BindingItem::Key("c"),
        ])
    );
    Ok(())
}

// Doc: "A single binding object."
#[test]
fn value_binding_produces_one_binding_object_item() -> TestResult {
    let object = TestBinding::new("a", "cmd");
    assert_eq!(
        TestValue::binding(object.clone()),
        BindingValue::Items(vec![BindingItem::Binding(object)])
    );
    Ok(())
}

// Doc: "Remove the command's bindings."
#[test]
fn value_disabled_is_the_disabled_variant() -> TestResult {
    assert_eq!(TestValue::disabled(), BindingValue::Disabled);
    Ok(())
}

// ADR 2: "Setting a command that is already present replaces its value where
// it stands".
#[test]
fn config_set_replaces_value_in_place_and_keeps_insertion_order() -> TestResult {
    let mut config = sample_config();
    config.set("save", TestValue::key("ctrl+w"));
    assert_eq!(config.len(), 3);
    let names: Vec<&str> = config.entries().iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, vec!["save", "quit", "open"]);
    assert_eq!(config.get("save"), Some(&TestValue::key("ctrl+w")));
    let lookup = TestLookup::new(config);
    assert_eq!(
        keys_of(lookup.bindings()),
        vec!["ctrl+w", "ctrl+q", "ctrl+o", "f3"]
    );
    Ok(())
}

// ADR 2: "`Disabled` removes the entry, and a command configured again after
// removal moves to the end."
#[test]
fn config_disabled_removes_entry_and_reconfigured_command_moves_to_end() -> TestResult {
    let mut config = sample_config();
    config.set("save", TestValue::disabled());
    assert_eq!(config.len(), 2);
    assert!(config.get("save").is_none());
    config.set("save", TestValue::key("ctrl+s"));
    let names: Vec<&str> = config.entries().iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, vec!["quit", "open", "save"]);
    Ok(())
}

// Doc: "Number of configured commands." and "Whether no command is configured."
#[test]
fn config_len_and_is_empty_count_configured_commands() -> TestResult {
    let mut config = TestConfig::new();
    assert!(config.is_empty());
    assert_eq!(config.len(), 0);
    assert!(config.get("save").is_none());
    config.set("save", TestValue::key("ctrl+s"));
    assert!(!config.is_empty());
    assert_eq!(config.len(), 1);
    Ok(())
}

// ADR 2: "one entry per command" and the FromIterator impl applies `set` in order.
#[test]
fn config_from_iterator_keeps_one_entry_per_command_in_first_seen_order() -> TestResult {
    let config: TestConfig = vec![
        ("a".to_owned(), TestValue::key("1")),
        ("b".to_owned(), TestValue::key("2")),
        ("a".to_owned(), TestValue::key("3")),
    ]
    .into_iter()
    .collect();
    let names: Vec<&str> = config.entries().iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, vec!["a", "b"]);
    assert_eq!(config.get("a"), Some(&TestValue::key("3")));
    Ok(())
}

// ADR 4: "`CommandDefaults` is the common case: a command-to-description table."
#[test]
fn command_defaults_fill_descriptions_for_bindings_without_one() -> TestResult {
    let mut table = CommandDefaults::new();
    table.set("save", "Save the file");
    let lookup = TestLookup::with_defaults(sample_config(), &table);
    for binding in lookup.get("save") {
        assert_eq!(binding.description(), Some("Save the file"));
    }
    // No default for "quit", so its description stays unset.
    let quit = lookup.get("quit").first().ok_or("quit has a binding")?;
    assert_eq!(quit.description(), None);
    Ok(())
}

// ADR 4: "the binding's own values win field by field."
#[test]
fn binding_own_description_wins_over_the_default() -> TestResult {
    let mut table = CommandDefaults::new();
    table.set("save", "Default text");
    let own = TestBinding::new("ctrl+s", "save").with_description("Own text");
    let mut config = TestConfig::new();
    config.set(
        "save",
        BindingValue::Items(vec![BindingItem::Binding(own), BindingItem::Key("f2")]),
    );
    let lookup = TestLookup::with_defaults(config, &table);
    let found = lookup.get("save");
    assert_eq!(found.len(), 2);
    assert_eq!(
        found.first().and_then(TestBinding::description),
        Some("Own text")
    );
    assert_eq!(
        found.get(1).and_then(TestBinding::description),
        Some("Default text")
    );
    Ok(())
}

// ADR 4: "Defaults fill only what a binding leaves unset" and "The contract also
// accepts any matching closure."
#[test]
fn closure_defaults_fill_only_the_fields_a_binding_leaves_unset() -> TestResult {
    let defaults = |_command: &str, _binding: &TestBinding| BindingMetadata {
        description: Some("from defaults".to_owned()),
        event: Some(BindingEvent::Press),
        prevent_default: Some(true),
        fallthrough: Some(true),
    };
    let own = TestBinding::new("x", "act").with_metadata(BindingMetadata {
        description: None,
        event: Some(BindingEvent::Release),
        prevent_default: None,
        fallthrough: Some(false),
    });
    let mut config = TestConfig::new();
    config.set("act", TestValue::binding(own));
    config.set("plain", TestValue::key("y"));
    let lookup = TestLookup::with_defaults(config, &defaults);
    let binding = lookup.get("act").first().ok_or("act has a binding")?;
    let meta = binding.metadata();
    assert_eq!(meta.description.as_deref(), Some("from defaults"));
    assert_eq!(meta.event, Some(BindingEvent::Release));
    assert_eq!(meta.prevent_default, Some(true));
    assert_eq!(meta.fallthrough, Some(false));
    // A bare key sets nothing, so every field comes from the defaults.
    let plain = lookup.get("plain").first().ok_or("plain has a binding")?;
    let meta = plain.metadata();
    assert_eq!(meta.description.as_deref(), Some("from defaults"));
    assert_eq!(meta.event, Some(BindingEvent::Press));
    assert_eq!(meta.prevent_default, Some(true));
    assert_eq!(meta.fallthrough, Some(true));
    Ok(())
}

// ADR 4: "`BindingDefaults` is asked once per resolved binding".
#[test]
fn defaults_are_asked_once_per_resolved_binding_with_its_command() -> TestResult {
    let calls = std::cell::RefCell::new(Vec::<String>::new());
    let defaults = |command: &str, _binding: &TestBinding| {
        calls.borrow_mut().push(command.to_owned());
        BindingMetadata::default()
    };
    let _lookup = TestLookup::with_defaults(sample_config(), &defaults);
    assert_eq!(
        calls.into_inner(),
        vec!["save", "save", "quit", "open", "open"]
    );
    Ok(())
}

// Doc: `BindingLookup::new` builds without defaults, so nothing is filled.
#[test]
fn lookup_without_defaults_leaves_descriptions_unset() -> TestResult {
    let lookup = TestLookup::new(sample_config());
    assert!(lookup.bindings().iter().all(|b| b.description().is_none()));
    Ok(())
}

// Doc: `CommandDefaults::set` "replacing one already set. Holds at most one
// entry per command."
#[test]
fn command_defaults_set_replaces_the_description_and_keeps_one_entry() -> TestResult {
    let mut table = CommandDefaults::new();
    assert!(table.is_empty());
    assert_eq!(table.description("save"), None);
    table.set("save", "first");
    table.set("save", "second");
    assert_eq!(table.len(), 1);
    assert!(!table.is_empty());
    assert_eq!(table.description("save"), Some("second"));
    assert_eq!(table.description("other"), None);
    Ok(())
}

// Doc: `CommandDefaults` as `BindingDefaults` supplies only a description.
#[test]
fn command_defaults_supply_a_description_and_no_other_metadata() -> TestResult {
    let mut table = CommandDefaults::new();
    table.set("save", "Save");
    let binding = TestBinding::new("ctrl+s", "save");
    let supplied = BindingDefaults::<(), &'static str>::defaults(&table, "save", &binding);
    assert_eq!(
        supplied,
        BindingMetadata {
            description: Some("Save".to_owned()),
            ..BindingMetadata::default()
        }
    );
    Ok(())
}

// ADR 3: "`gather` itself follows the requested command order, not
// configuration order".
#[test]
fn gather_follows_the_requested_command_order() -> TestResult {
    let lookup = TestLookup::new(sample_config());
    let group = lookup.gather(&["open", "save"]);
    assert_eq!(
        refs_keys(group.bindings()),
        vec!["ctrl+o", "f3", "ctrl+s", "f2"]
    );
    assert_eq!(group.len(), 4);
    assert!(!group.is_empty());
    Ok(())
}

// Doc: "A command that is not configured contributes nothing".
#[test]
fn gather_skips_commands_that_are_not_configured() -> TestResult {
    let lookup = TestLookup::new(sample_config());
    let group = lookup.gather(&["nothing", "quit", "missing"]);
    assert_eq!(refs_keys(group.bindings()), vec!["ctrl+q"]);
    assert_eq!(group.len(), 1);
    Ok(())
}

// Doc: "a command named twice contributes its bindings twice."
#[test]
fn gather_repeats_bindings_of_a_command_named_twice() -> TestResult {
    let lookup = TestLookup::new(sample_config());
    let group = lookup.gather(&["quit", "quit"]);
    assert_eq!(refs_keys(group.bindings()), vec!["ctrl+q", "ctrl+q"]);
    Ok(())
}

// ADR 3: "`pick` takes the bindings whose command is named, ordered by the
// command list given".
#[test]
fn pick_orders_bindings_by_the_command_list_given() -> TestResult {
    let lookup = TestLookup::new(sample_config());
    let group = lookup.gather(&["save", "quit", "open"]);
    let picked = group.pick(&["open", "save"]);
    assert_eq!(refs_keys(&picked), vec!["ctrl+o", "f3", "ctrl+s", "f2"]);
    Ok(())
}

// Doc: pick takes "gathered bindings"; a command absent from the group, or from
// the configuration, picks nothing.
#[test]
fn pick_ignores_commands_that_are_absent_from_the_group() -> TestResult {
    let lookup = TestLookup::new(sample_config());
    let group = lookup.gather(&["save", "quit"]);
    // "open" is configured but was not gathered; "nothing" is not configured.
    let picked = group.pick(&["open", "nothing", "quit"]);
    assert_eq!(refs_keys(&picked), vec!["ctrl+q"]);
    assert_eq!(
        group.pick(&[]),
        [] as [&cellblit::input::Binding<(), &str>; 0]
    );
    Ok(())
}

// ADR 3: "`omit` takes the rest, keeping gather order."
#[test]
fn omit_keeps_the_rest_in_gather_order() -> TestResult {
    let lookup = TestLookup::new(sample_config());
    let group = lookup.gather(&["open", "save", "quit"]);
    let rest = group.omit(&["save", "nothing"]);
    assert_eq!(refs_keys(&rest), vec!["ctrl+o", "f3", "ctrl+q"]);
    Ok(())
}

// ADR 3: "`omit` with an empty list keeps everything."
#[test]
fn omit_with_an_empty_list_keeps_every_gathered_binding() -> TestResult {
    let lookup = TestLookup::new(sample_config());
    let group = lookup.gather(&["quit", "open"]);
    let rest = group.omit(&[]);
    assert_eq!(refs_keys(&rest), vec!["ctrl+q", "ctrl+o", "f3"]);
    Ok(())
}

// ADR 3: "`pick` and `omit` for the same command list partition the group".
#[test]
fn pick_and_omit_for_the_same_list_partition_the_group() -> TestResult {
    let lookup = TestLookup::new(sample_config());
    let group = lookup.gather(&["save", "quit", "open"]);
    let list = ["quit", "open"];
    let picked = group.pick(&list);
    let rest = group.omit(&list);
    assert_eq!(picked.len() + rest.len(), group.len());
    assert!(picked.iter().all(|b| list.contains(&b.command())));
    assert!(rest.iter().all(|b| !list.contains(&b.command())));
    Ok(())
}

// ADR 5: "it is `Send` and `Sync` when `T` and `K` are".
#[test]
fn lookup_can_be_read_from_several_threads_at_once() -> TestResult {
    let lookup = TestLookup::new(sample_config());
    let found = std::thread::scope(|scope| {
        let first = scope.spawn(|| lookup.has("save"));
        let second = scope.spawn(|| lookup.get("open").len());
        (first.join(), second.join())
    });
    assert!(found.0.map_err(|_| "first thread panicked")?);
    assert_eq!(found.1.map_err(|_| "second thread panicked")?, 2);
    Ok(())
}
