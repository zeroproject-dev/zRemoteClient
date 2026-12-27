//! Deterministic keyboard prototype. Synthetic events only, no global hooks.
#![cfg(test)]
use std::collections::BTreeMap;

const CTRL: u16 = 0x1d;
const ALT: u16 = 0x38;
const RALT: u16 = 0x138;
const SHIFT: u16 = 0x2a;
const WIN: u16 = 0x15b;
const ENTER: u16 = 0x1c;
const F12: u16 = 0x58;
const N: u16 = 0x31;
const MODS: [u16; 8] = [CTRL, 0x11d, ALT, RALT, SHIFT, 0x36, WIN, 0x15c];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Action {
    Local,
    Remote(u8, u16, bool),
    Fullscreen,
    Toggle,
    Lock(u8),
    Swallow,
}
use Action::*;
#[derive(Default)]
struct Router {
    focus: Option<u8>,
    local_only: bool,
    // Swallow: consumed until release. Every press belongs to its original target.
    held: BTreeMap<u16, Action>,
}

impl Router {
    fn set_focus(&mut self, next: Option<u8>) -> Vec<Action> {
        let mut releases = Vec::new();
        if next != self.focus {
            for (&key, owner) in &mut self.held {
                match *owner {
                    Remote(id, ..) => {
                        releases.push(Remote(id, key, false));
                        *owner = Swallow;
                    }
                    Lock(id) => {
                        releases.push(Remote(id, key, false));
                        *owner = Local;
                    }
                    _ => {}
                }
            }
            self.focus = next;
        }
        releases
    }

    fn event(&mut self, key: u16, down: bool) -> Vec<Action> {
        if !down {
            let up = match self.held.remove(&key).unwrap_or(Local) {
                Remote(id, ..) => Remote(id, key, false),
                target => target,
            };
            return vec![up];
        }
        if let Some(&owner) = self.held.get(&key) {
            return vec![owner];
        }
        let held = |k| matches!(self.held.get(&k), Some(Local | Remote(..)));
        let chord = (held(CTRL) || held(0x11d)) && held(ALT);
        let local_mod = MODS.iter().any(|k| self.held.get(k) == Some(&Local));
        if key == F12 && chord && (held(SHIFT) || held(0x36)) && self.focus.is_some() {
            let old = self.focus;
            let mut actions = self.set_focus(None);
            self.focus = old;
            self.local_only = !self.local_only;
            self.held.insert(key, Swallow);
            actions.push(Toggle);
            return actions;
        }
        let target = match self.focus {
            Some(_) if !self.local_only && !local_mod && chord && key == ENTER => {
                self.held.insert(key, Swallow);
                return vec![Fullscreen];
            }
            Some(id) if !self.local_only && !local_mod => match key {
                0x3a | 0x45 | 0x46 => Lock(id),
                _ => Remote(id, key, true),
            },
            _ => Local,
        };
        self.held.insert(key, target);
        vec![target]
    }
}

fn active() -> Router {
    Router {
        focus: Some(1),
        ..Default::default()
    }
}
fn wheel(mut value: i32) -> Vec<i16> {
    let mut out = vec![];
    while value != 0 {
        let step = value.clamp(-256, 255);
        out.push(step as i16);
        value -= step
    }
    out
}
// Model a physical-key source plus the Windows-translated messages. Suppress the
// extra Ctrl pair only when an independent source confirmed it was synthetic.
fn altgr(
    seq: &[(u16, bool)],
    layout_has_altgr: bool,
    aux_ctrl_confirmed: bool,
) -> Vec<(u16, bool)> {
    if layout_has_altgr
        && aux_ctrl_confirmed
        && seq.starts_with(&[(CTRL, true), (RALT, true)])
        && seq.ends_with(&[(RALT, false), (CTRL, false)])
    {
        seq[1..seq.len() - 1].to_vec()
    } else {
        seq.to_vec()
    }
}

#[test]
fn local_modifiers_remain_local() {
    for key in MODS {
        let mut r = Router::default();
        r.event(key, true);
        r.set_focus(Some(2));
        assert_eq!(r.event(N, true), [Local]);
        assert_eq!(r.event(key, false), [Local]);
    }
}
#[test]
fn release_without_press_reaches_windows() {
    assert_eq!(active().event(WIN, false), [Local]);
}
#[test]
fn win_l() {
    let mut r = active();
    for k in [WIN, 0x26] {
        assert_eq!(r.event(k, true), [Remote(1, k, true)])
    }
}
#[test]
fn no_leaks_between_tabs() {
    for k in MODS.into_iter().chain([N, 0x26]) {
        let mut r = active();
        r.event(k, true);
        assert_eq!(r.set_focus(Some(2)), [Remote(1, k, false)]);
        assert_eq!(r.event(k, true), [Swallow]);
        assert_eq!(r.event(k, false), [Swallow]);
        assert_eq!(r.event(k, true), [Remote(2, k, true)]);
    }
}
#[test]
fn loss_of_foreground() {
    let mut r = active();
    r.event(WIN, true);
    assert_eq!(r.set_focus(None), [Remote(1, WIN, false)]);
    assert_eq!(r.event(N, true), [Local]);
}
#[test]
fn one_fullscreen_per_press() {
    let mut r = active();
    r.event(ALT, true);
    r.event(CTRL, true);
    assert_eq!(r.event(ENTER, true), [Fullscreen]);
    assert_eq!(r.event(ENTER, true), [Swallow]);
    r.set_focus(Some(3));
    assert_eq!(r.event(ENTER, false), [Swallow]);
}
#[test]
fn toggle_releases_before_suspend() {
    let mut r = active();
    for k in [CTRL, ALT, SHIFT] {
        r.event(k, true);
    }
    let out = r.event(F12, true);
    assert_eq!(out.len(), 4);
    assert_eq!(out.last(), Some(&Toggle));
    assert_eq!(r.event(F12, true), [Swallow]);
    for k in [F12, CTRL, ALT, SHIFT] {
        r.event(k, false);
    }
    assert_eq!(r.event(N, true), [Local]);
    r.event(N, false);
    for k in [CTRL, ALT, SHIFT] {
        r.event(k, true);
    }
    assert_eq!(r.event(F12, true), [Toggle]);
    assert_eq!(r.event(N, true), [Local]); // local chord still held
}
#[test]
fn extension_is_part_of_key() {
    let mut r = active();
    for k in [CTRL, 0x11d, ALT, RALT] {
        r.event(k, true);
    }
    assert_eq!(r.set_focus(None).len(), 4);
}
#[test]
fn altgr_n_keeps_extended_alt() {
    let seq = [
        (CTRL, true),
        (RALT, true),
        (N, true),
        (N, false),
        (RALT, false),
        (CTRL, false),
    ];
    assert_eq!(altgr(&seq, true, true), seq[1..5]);
    assert_eq!(altgr(&seq, true, false), seq);
    assert_eq!(altgr(&seq, false, true), seq);
}
#[test]
fn altgr_does_not_trigger_fullscreen() {
    let mut r = active();
    r.event(RALT, true);
    assert_eq!(r.event(ENTER, true), [Remote(1, ENTER, true)]);
}
#[test]
fn local_toggle_keys() {
    let mut r = active();
    assert_eq!(r.event(0x3a, true), [Lock(1)]);
    r.set_focus(None);
    assert_eq!(r.event(0x3a, false), [Local]);
}
#[test]
fn wheel_sum_and_limits() {
    for delta in [-32768, -512, -256, -1, 0, 1, 255, 256, 1200, 32767] {
        let steps = wheel(delta);
        assert!(steps.iter().all(|v| (-256..=255).contains(v)));
        assert_eq!(steps.iter().map(|v| i32::from(*v)).sum::<i32>(), delta);
    }
}
#[test]
fn same_focus_keeps_chord() {
    let mut r = active();
    r.event(WIN, true);
    assert!(r.set_focus(Some(1)).is_empty());
    assert_eq!(r.event(WIN, false), [Remote(1, WIN, false)]);
}
#[test]
fn closing_with_local_key() {
    let mut r = Router::default();
    r.event(CTRL, true);
    r.set_focus(Some(2));
    r.set_focus(None);
    assert_eq!(r.event(CTRL, false), [Local]);
}
#[test]
fn switching_100_times() {
    let mut r = active();
    for i in 0..100 {
        let a = i % 4 + 1;
        let b = (i + 1) % 4 + 1;
        assert_eq!(r.event(N, true), [Remote(a, N, true)]);
        assert_eq!(r.set_focus(Some(b)), [Remote(a, N, false)]);
        assert_eq!(r.event(N, false), [Swallow]);
    }
    assert!(r.held.is_empty());
}
