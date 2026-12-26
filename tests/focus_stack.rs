use cellblit::{FocusKeyBinding, FocusStack, KeyCode, KeyEvent};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pane {
    Main,
    Sidebar,
    Overlay,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Submit,
    Close,
    Help,
}

#[test]
fn current_empty_returns_none() {
    let stack: FocusStack<Pane> = FocusStack::new();

    assert!(stack.current().is_none());
    assert!(stack.previous().is_none());
    assert!(stack.is_empty());
}

#[test]
fn push_pop_restores_previous_focus() {
    let mut stack = FocusStack::new();

    stack.push(Pane::Main);
    stack.push(Pane::Sidebar);
    stack.push(Pane::Overlay);

    assert_eq!(stack.current(), Some(&Pane::Overlay));
    assert_eq!(stack.previous(), Some(&Pane::Sidebar));
    assert_eq!(stack.pop(), Some(Pane::Overlay));
    assert_eq!(stack.current(), Some(&Pane::Sidebar));
    assert_eq!(stack.pop(), Some(Pane::Sidebar));
    assert_eq!(stack.current(), Some(&Pane::Main));
}

#[test]
fn pop_empty_is_safe_and_returns_none() {
    let mut stack: FocusStack<Pane> = FocusStack::new();

    assert_eq!(stack.pop(), None);
    assert_eq!(stack.current(), None);
    assert!(stack.is_empty());
}

#[test]
fn route_key_uses_current_focus_only() {
    let mut stack = FocusStack::new();
    let enter = KeyEvent::key(KeyCode::Enter);
    let bindings = [
        FocusKeyBinding::new(Pane::Main, enter, Action::Submit),
        FocusKeyBinding::new(Pane::Overlay, enter, Action::Close),
    ];

    stack.push(Pane::Main);
    assert_eq!(stack.route_key(enter, &bindings), Some(&Action::Submit));

    stack.push(Pane::Overlay);
    assert_eq!(stack.route_key(enter, &bindings), Some(&Action::Close));
}

#[test]
fn route_key_after_overlay_pop_routes_to_restored_focus() {
    let mut stack = FocusStack::new();
    let enter = KeyEvent::key(KeyCode::Enter);
    let bindings = [
        FocusKeyBinding::new(Pane::Sidebar, enter, Action::Help),
        FocusKeyBinding::new(Pane::Overlay, enter, Action::Close),
    ];

    stack.push(Pane::Sidebar);
    stack.push(Pane::Overlay);
    assert_eq!(stack.route_key(enter, &bindings), Some(&Action::Close));

    assert_eq!(stack.pop(), Some(Pane::Overlay));
    assert_eq!(stack.route_key(enter, &bindings), Some(&Action::Help));
}

#[test]
fn tab_cycle_can_push_restore_overlay() {
    let mut stack = FocusStack::new();

    stack.push(Pane::Main);
    stack.pop();
    stack.push(Pane::Sidebar);
    assert_eq!(stack.current(), Some(&Pane::Sidebar));

    stack.push(Pane::Overlay);
    assert_eq!(stack.current(), Some(&Pane::Overlay));

    stack.pop();
    assert_eq!(stack.current(), Some(&Pane::Sidebar));
}
