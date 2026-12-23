use rsrdp_app::{State, app};
use rune::{Env, Runtime};

#[test]
fn split_divider_tracks_drag() {
    let mut rt = app().headless_runtime((1440., 900.), Env::new(false, 1.));
    rsrdp_app::split_scene(&mut rt.state);
    rt.frame(0.);
    let (x, y) = rt.find("splitter").unwrap();
    // Halfway across what is left of the window beside the 256px machine list.
    assert!((x - 848.).abs() < 5., "{x}");
    rt.pointer_down(x, y);
    rt.pointer_move(x + 160., y);
    rt.pointer_up(x + 160., y);
    rt.frame(0.016);
    let (after, _) = rt.find("splitter").unwrap();
    assert!((after - x - 160.).abs() < 5., "{x} -> {after}");
}

fn click(rt: &mut Runtime<State>, key: &str) {
    // Dialogs animate to their new size; click where things come to rest, as a person would.
    rt.frame(1.);
    rt.frame(1.);
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.016);
}

#[test]
fn add_group() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let mut rt = app().headless_runtime((960., 640.), Env::new(false, 1.));
    rt.state.load(path.clone());
    click(&mut rt, "sidebar/add-machine");
    click(&mut rt, "new-group");
    rt.state.fields[0] = rune::TextEdit::new("Lab");
    click(&mut rt, "save");
    let mut saved = State::default();
    saved.load(path);
    assert_eq!(saved.config.groups[2].name, "Lab");
}

#[test]
fn machine_persists() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let mut rt = app().headless_runtime((960., 640.), Env::new(false, 1.));
    rt.state.load(path.clone());
    click(&mut rt, "empty/new");
    rt.state.fields = ["Lab", "localhost:3390", "user"].map(rune::TextEdit::new);
    click(&mut rt, "save");
    assert!(rt.find("connect").is_some());
    let mut saved = State::default();
    saved.load(path);
    let machine = &saved.config.machines[0];
    assert_eq!((machine.address(), machine.username.as_str()), ("localhost:3390".into(), "user"));
}

#[test]
fn the_machine_list_collapses_and_stays_that_way() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let mut rt = app().headless_runtime((960., 640.), Env::new(false, 1.));
    rt.state.load(path.clone());
    click(&mut rt, "sidebar/toggle");
    assert!(rt.find("sidebar/add-machine").is_none());
    let mut saved = State::default();
    saved.load(path);
    assert!(saved.config.general.sidebar_collapsed);
    click(&mut rt, "sidebar/toggle");
    assert!(rt.find("sidebar/add-machine").is_some());
}

#[test]
fn the_top_bar_reaches_every_session() {
    let mut rt = app().headless_runtime((1440., 900.), Env::new(false, 1.));
    rsrdp_app::split_scene(&mut rt.state);
    let [first, second] = [10, 20].map(uuid::Uuid::from_u128);
    click(&mut rt, "machine/2");
    assert!(rt.find("connect").is_some(), "a machine without a session");
    assert!(rt.find(&format!("tab/{first}")).is_some());
    click(&mut rt, &format!("tab/{second}"));
    assert!(rt.find(&format!("desktop/{second}")).is_some() && rt.find("connect").is_none());
}

#[test]
fn the_window_size_is_saved_on_close() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let mut rt = app().headless_runtime((1000., 700.), Env::new(false, 1.));
    rt.state.load(path.clone());
    rt.frame(0.016);
    rt.frame(0.016);
    rt.request_close();
    let mut saved = State::default();
    saved.load(path);
    let window = saved.config.general.window.expect("no window saved");
    assert_eq!((window.width, window.height, window.maximized), (1000, 700, false));
}
