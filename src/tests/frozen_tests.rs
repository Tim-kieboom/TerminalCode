//! The promise of 1.0 (`docs/design.md`, "Stability"): files written for 1.0 load in every 1.x
//! and mean the same. The files are in `frozen/1.0/` and are never edited: a change that makes
//! one of these tests fail breaks someone's files, so the fix is in the code, or the change
//! waits for 2.0. A setting, a key or an action may be added; the fixtures say what was there.
//!
//! Settings, layout, theme, saved state and plugin manifest are checked by what they parse to;
//! the keymap by what the keys do.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crossterm::event::{KeyCode, KeyModifiers};

use crate::components::editor::IndentKind;
use crate::config::load_keymap;
use crate::event::action::Action;
use crate::keymap::{Context, KeyChord, Keymap, Lookup};
use crate::settings::{RestoreSession, Settings};
use crate::terminal::KeyboardSupport;

fn frozen(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/tests/frozen/1.0")
        .join(name)
}

fn text(name: &str) -> String {
    std::fs::read_to_string(frozen(name)).unwrap()
}

// --- settings ---

#[test]
fn the_1_0_settings_file_loads_to_the_values_it_sets() {
    let parsed = Settings::parse(&text("settings.json")).unwrap();

    assert!(parsed.unknown.is_empty(), "{:?}", parsed.unknown);
    assert!(parsed.repeated.is_empty(), "{:?}", parsed.repeated);
    let settings = parsed.settings;
    assert_eq!(settings.theme.as_deref(), Some("my-theme"));
    assert_eq!(settings.shell.as_deref(), Some("/bin/zsh"));
    assert_eq!(
        settings.terminal,
        Some(vec!["alacritty".to_owned(), "-e".to_owned()])
    );
    assert!(!settings.mouse);
    assert_eq!(settings.tab_size.get(), 2);
    assert_eq!(settings.indent_style, IndentKind::Tabs);
    assert!(!settings.detect_indent);
    assert_eq!(settings.sequence_timeout, Some(Duration::from_millis(2500)));
    assert_eq!(settings.notification_lifetime, Duration::from_secs(9));
    assert!(settings.hide_ignored);
    assert!(!settings.auto_close_pairs);
    assert!(settings.wrap);
    assert!(settings.trim_trailing_whitespace);
    assert!(settings.insert_final_newline);
    assert_eq!(settings.restore_session, RestoreSession::Ask);
    assert_eq!(
        settings.plugin_sources,
        vec!["https://example.com/index.json".to_owned()]
    );
    assert_eq!(
        settings.plugin_file_types.get("markdown"),
        Some(&vec!["md".to_owned(), "markdown".to_owned()])
    );
}

#[test]
fn the_1_0_settings_file_changes_the_language_servers_as_it_says() {
    let settings = Settings::parse(&text("settings.json")).unwrap().settings;
    let servers = &settings.language_servers;

    let rust = servers.get("rust").expect("a default server stays");
    assert_eq!(rust.command, "rust-analyzer");
    assert!(!rust.format_on_save, "the field that was set");
    assert!(servers.get("nix").is_none(), "null turns a server off");
    let zig = servers.get("zig").expect("a server is added by its name");
    assert_eq!(zig.command, "zls");
    assert_eq!(zig.args, ["--debug"]);
    assert_eq!(zig.extensions, ["zig"]);
    assert_eq!(zig.root_files, ["build.zig"]);
    assert_eq!(
        zig.language_ids.get("build.zig.zon").map(String::as_str),
        Some("zon")
    );
    assert_eq!(zig.initialization_options["enable"], 1);
    assert!(zig.format_on_save);
}

#[test]
fn an_empty_settings_file_and_a_setting_of_a_later_version_load() {
    assert_eq!(
        Settings::parse("{}").unwrap().settings,
        Settings::default(),
        "every setting has a default"
    );

    let parsed = Settings::parse(r#"{ "wrap": true, "a_setting_of_2_5": 1 }"#).unwrap();

    assert!(parsed.settings.wrap, "the rest of the file still applies");
    assert_eq!(parsed.unknown, ["a_setting_of_2_5"]);
}

// --- keymap ---

fn chords(keys: &str) -> Vec<KeyChord> {
    keys.split(' ')
        .map(|chord| chord.parse().unwrap())
        .collect()
}

/// What the keymap does for `keys` in the editor: the action of the first context that knows
/// the sequence, and whether longer sequences begin with it.
fn pressed(keymap: &Keymap, keys: &str) -> Option<(Option<Action>, bool)> {
    match keymap.find(&[Context::Editor, Context::Global], &chords(keys)) {
        Lookup::NotFound => None,
        Lookup::Found { action, has_more } => Some((action.cloned(), has_more)),
    }
}

#[test]
fn the_1_0_keymap_file_binds_what_it_says_over_the_defaults() {
    let loaded = load_keymap(Some(&frozen("keymap.toml")), KeyboardSupport::Enhanced);
    assert!(loaded.warning.is_none(), "{:?}", loaded.warning);
    let keymap = loaded.keymap;

    assert_eq!(
        pressed(&keymap, "ctrl+alt+x"),
        Some((Some(Action::SaveAll), false))
    );
    assert_eq!(
        pressed(&keymap, "ctrl+k ctrl+b"),
        Some((Some(Action::ToggleWordWrap), false))
    );
    assert_eq!(
        pressed(&keymap, "ctrl+k").map(|(_, more)| more),
        Some(true),
        "`ctrl+k` begins sequences"
    );
    assert_eq!(
        pressed(&keymap, "alt+t"),
        Some((Some(Action::InsertText("todo".into())), false))
    );
    assert_eq!(
        pressed(&keymap, "alt+g"),
        Some((Some(Action::Plugin("git:refresh".into())), false))
    );
    assert!(matches!(
        pressed(&keymap, "alt+h"),
        Some((Some(Action::FocusPane(_)), false))
    ));
    assert!(matches!(
        pressed(&keymap, "alt+e"),
        Some((Some(Action::Move(_)), false))
    ));
    assert!(matches!(
        pressed(&keymap, "alt+shift+e"),
        Some((Some(Action::Select(_)), false))
    ));
}

#[test]
fn the_1_0_keymap_file_changes_and_removes_default_bindings() {
    let defaults = Keymap::defaults(KeyboardSupport::Enhanced);
    let user = load_keymap(Some(&frozen("keymap.toml")), KeyboardSupport::Enhanced).keymap;

    assert_eq!(
        pressed(&defaults, "ctrl+s"),
        Some((Some(Action::Save), false)),
        "the default this fixture changes"
    );
    assert_eq!(
        pressed(&user, "ctrl+s"),
        Some((Some(Action::Undo), false)),
        "a binding in the file wins"
    );
    assert_eq!(
        pressed(&defaults, "ctrl+q"),
        Some((Some(Action::Quit), false))
    );
    assert_eq!(
        pressed(&user, "ctrl+q").and_then(|(action, _)| action),
        None,
        "a binding with no action removes the default"
    );
}

#[test]
fn every_action_the_1_0_default_keymap_names_is_still_one() {
    // The file is the default keymap of the version before 1.0 was cut; its bindings are all
    // in the same form a user writes, so a renamed or removed action name fails here.
    let keymap = Keymap::from_toml(&text("default_keymap.toml")).unwrap();

    assert_eq!(
        pressed(&keymap, "ctrl+q"),
        Some((Some(Action::Quit), false))
    );
}

#[test]
fn a_user_can_still_press_the_chord_forms_of_1_0() {
    for chord in [
        "ctrl+s",
        "ctrl+shift+p",
        "alt+enter",
        "ctrl+alt+shift+f5",
        "super+k",
        "esc",
        "space",
        "tab",
        "up",
        "pagedown",
        "pageup",
        "return",
        "escape",
        "del",
        "ins",
        "home",
        "end",
        "backspace",
        "backtab",
        "ctrl+plus",
        "f12",
        "a",
        "ctrl+/",
    ] {
        assert!(chord.parse::<KeyChord>().is_ok(), "{chord}");
    }
    assert_eq!(
        "ctrl+s".parse::<KeyChord>().unwrap(),
        KeyChord::new(KeyCode::Char('s'), KeyModifiers::CONTROL)
    );
}

// --- layout ---

#[test]
fn the_1_0_layout_file_puts_the_components_where_it_says() {
    use crate::ui::ComponentKind;
    use crate::ui::PluginViewId;
    use crate::ui::layout::LayoutTree;
    use ratatui::layout::Rect;

    let tree = LayoutTree::from_ron(&text("layout.ron")).unwrap();

    let placed: Vec<(ComponentKind, Rect)> = tree
        .resolve(Rect::new(0, 0, 120, 40))
        .into_iter()
        .map(|placement| (placement.kind, placement.area))
        .collect();
    // A bar shows its first view; the others are behind its tabs.
    assert_eq!(
        placed,
        [
            (ComponentKind::MenuBar, Rect::new(0, 0, 120, 1)),
            (ComponentKind::Explorer, Rect::new(0, 1, 30, 39)),
            (ComponentKind::Editor, Rect::new(30, 1, 60, 26)),
            (ComponentKind::Terminal, Rect::new(30, 27, 60, 12)),
            (ComponentKind::StatusBar, Rect::new(30, 39, 60, 1)),
            (
                ComponentKind::Plugin(PluginViewId::new("git")),
                Rect::new(90, 1, 30, 39)
            ),
        ]
    );
}

// --- theme ---

#[test]
fn the_1_0_theme_file_styles_the_slots_it_names() {
    use crate::ui::theme::{Theme, ThemeVariant};
    use ratatui::style::{Color, Modifier, Style};

    let theme = Theme::layered_over(ThemeVariant::Dark, &text("theme.toml")).unwrap();

    assert_eq!(
        theme.style("pane.border"),
        Style::new().fg(Color::DarkGray),
        "`@muted` is a name of the palette"
    );
    assert_eq!(
        theme.style("tab.active"),
        Style::new()
            .fg(Color::Rgb(255, 136, 0))
            .bg(Color::Rgb(16, 16, 16))
            .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
    );
    assert_eq!(
        theme.style("syntax.keyword"),
        Style::new().fg(Color::Red).add_modifier(Modifier::ITALIC)
    );
    assert_eq!(
        theme.style("errors.place"),
        Style::new().fg(Color::Blue).bg(Color::Black),
        "`fg` and `bg` are what `text` and `background` were called"
    );
    assert!(
        theme.contains("list.selected"),
        "a slot the file leaves out is the built-in one"
    );
}

// --- saved state ---

#[test]
fn the_1_0_state_file_loads_to_what_it_remembers() {
    use crate::persist::saved_state::{self, Place};
    use crate::ui::ComponentKind;

    let dir = tempfile::tempdir().unwrap();
    std::fs::copy(frozen("state.json"), dir.path().join("state.json")).unwrap();

    let (state, warning) = saved_state::load(Some(dir.path()));

    assert!(warning.is_none(), "{warning:?}");
    assert_eq!(state.shown(&ComponentKind::Explorer), Some(false));
    assert_eq!(state.shown(&ComponentKind::Terminal), Some(true));
    assert_eq!(state.shown(&ComponentKind::StatusBar), Some(false));
    assert_eq!(state.shown(&ComponentKind::MenuBar), Some(true));
    assert_eq!(state.settings_version(), Some("0.29.0"));
    let git = state.plugin("git").expect("the record of a plugin");
    assert!(git.enabled && git.own_thread);
    assert_eq!(git.capabilities, ["git.read", "git.write", "editor.open"]);
    assert_eq!(git.file_types, ["md"]);
    assert_eq!(git.run, ["cargo test *"]);
    assert_eq!(git.adapter, "lldb-dap");
    assert_eq!(git.place, Some(Place::Side));
    let old = state.plugin("old").unwrap();
    assert!(!old.enabled && old.capabilities.is_empty() && old.place.is_none());
    assert!(state.is_trusted("/home/user/project"));
    assert!(!state.is_trusted("/home/user/other"));
    assert_eq!(state.side_percent(), Some(35));
    assert_eq!(state.side_shown(), Some(true));
    assert_eq!(state.active_run("/home/user/project"), Some("tests"));
    let breakpoints = state.breakpoints("/home/user/project");
    assert_eq!(breakpoints.len(), 2);
    assert_eq!(
        (
            breakpoints[0].file.as_str(),
            breakpoints[0].line,
            breakpoints[0].text.as_str()
        ),
        ("src/main.rs", 11, "let x = 1;")
    );
    assert_eq!(breakpoints[1].text, "", "the text is optional");
    assert_eq!(
        state.watches("/home/user/project"),
        ["a + b", "items.len()"]
    );
}

#[test]
fn a_state_file_of_a_later_version_keeps_what_this_one_knows() {
    use crate::persist::saved_state::SavedState;

    // The fixture has a key of a later version: it is left alone, and an empty file is a start.
    assert!(serde_json::from_str::<SavedState>(&text("state.json")).is_ok());
    assert_eq!(
        serde_json::from_str::<SavedState>("{}").unwrap(),
        SavedState::default()
    );
}

// --- plugin manifests ---

fn read_manifest(file: &str, id: &str) -> crate::plugins::manifest::Installed {
    use crate::plugins::manifest::{self, Host};

    let folder = tempfile::tempdir().unwrap();
    let dir = folder.path().join(id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(frozen(file), dir.join("manifest.toml")).unwrap();
    let installed =
        manifest::read(&dir, Host::THIS).unwrap_or_else(|error| panic!("{file}: {error}"));
    // The tempdir goes with the test: what is read stays.
    installed
}

#[test]
fn the_1_0_plugin_manifest_of_a_pane_loads_with_its_actions_and_capabilities() {
    use crate::plugin_api::Capability;

    let installed = read_manifest("plugin_git_manifest.toml", "git");

    assert_eq!(installed.id(), "git");
    assert_eq!(installed.manifest.name, "Git");
    assert_eq!(installed.manifest.wasm, "git.wasm");
    assert_eq!(installed.manifest.tags, ["git"]);
    // The set, not the order, is what a manifest says.
    assert_eq!(installed.capabilities.len(), 4);
    for capability in [
        Capability::GitRead,
        Capability::GitWrite,
        Capability::GitRemote,
        Capability::EditorOpen,
    ] {
        assert!(
            installed.capabilities.contains(&capability),
            "{capability:?}"
        );
    }
    let actions: Vec<&str> = installed
        .manifest
        .actions
        .iter()
        .map(|action| action.id.as_str())
        .collect();
    for id in [
        "up", "down", "diff", "open", "stage", "unstage", "discard", "changes", "history",
        "refresh",
    ] {
        assert!(actions.contains(&id), "{id} in {actions:?}");
    }
}

#[test]
fn the_1_0_manifest_of_a_language_and_the_smallest_manifest_load() {
    let language = read_manifest("plugin_language_manifest.toml", "sol-syntax");
    let declared = language.manifest.language.as_ref().expect("a [language]");
    assert_eq!(declared.name, "Sol");
    assert_eq!(declared.extensions, ["sol", "solc", "gol"]);
    assert_eq!(declared.grammar, "sol.wasm");

    let minimal = read_manifest("plugin_minimal_manifest.toml", "minimal");
    assert_eq!(minimal.manifest.version, "0.1.0");
    assert_eq!(
        minimal.manifest.abi, "1.0",
        "a plugin of the first API still loads"
    );
    assert!(minimal.capabilities.is_empty());
}
