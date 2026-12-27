use super::*;
use crate::{display, routing_tests};
#[test]
fn background_download_never_closes_or_rejoins_a_detached_session() {
    let mut root = App::empty(display::Preferences::default());
    let mut other = App::empty(root.prefs.clone());
    let _a = routing_tests::add(&mut root, 1);
    let _b = routing_tests::add(&mut other, 2);
    other.detached = true;
    let id = iced::window::Id::unique();
    root.windows.insert(id, other);
    root.updates.state = State::Downloading;
    let tmp = Arc::new(tempfile::tempdir().unwrap());
    let _ = root.update(Message::Updates(Action::Staged(
        0,
        Ok((feed::tests::sample(), tmp)),
    )));
    assert!(root.updates.badge());
    assert_eq!(root.all_tabs().count(), 2);
    assert_eq!(root.windows[&id].active, 2);
    let _ = root.update(Message::Exit);
    assert!(root.confirm.is_some());
    let _ = root.update(Message::ConfirmExit(false));
    root.tabs.clear();
    root.finish_updates();
    assert!(root.updates.package.is_some());
    assert_eq!(root.all_tabs().count(), 1);
    root.windows.clear();
    root.prefs.updates.on_exit = false;
    root.finish_updates();
    assert!(root.updates.package.is_some());
    let _ = root.update(Message::Updates(Action::Discard));
    assert!(root.updates.package.is_none());
}
#[test]
fn obsolete_callbacks_cannot_stage_another_channel() {
    let mut root = App::empty(display::Preferences::default());
    root.updates.state = State::Downloading;
    root.updates.invalidate();
    let _ = root.update_action(Action::Staged(
        0,
        Ok((
            feed::tests::sample(),
            Arc::new(tempfile::tempdir().unwrap()),
        )),
    ));
    assert!(root.updates.package.is_none());
    assert!(!root.updates.badge());
    let prefs: display::Preferences = serde_json::from_str("{}").unwrap();
    assert!(prefs.updates.automatic && prefs.updates.on_exit && prefs.updates.github);
}
