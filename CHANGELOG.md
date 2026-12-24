# Changelog

What changed in each release of TerminalCode (the command is `trcode`). Dates are the day the tag was made. From 1.0.0 on,
the promises in the README's "Stability" section hold, and a thing that is deprecated or a default that changes is listed
here.

## Coming from 0.x

- **Settings:** no setting of 0.x was renamed or removed, so a `settings.json`, `keymap.toml`, `layout.ron` and
  `theme.toml` of any 0.x release load as they are. New settings are added to an existing `settings.json` for you.
- **The command** is `trcode` (it was `terminal_code` before 0.2.1). The Nix package is `trcode` too; `terminal_code` stays as an
  alias for all of 1.x.
- **The config folder** is `trcode` (it was `terminalcode`): `~/.config/trcode`, `~/Library/Application Support/trcode` or
  `%APPDATA%\trcode`. The first start copies each file the new folder lacks from the old one and never touches the old
  folder. If you keep `settings.json` in a dotfiles repo, link the new folder.
- **Plugins** of any plugin API 1.x run on 1.0.0 (a plugin names the version it needs in its manifest).

## Version 1.0.0 (not yet released)

A summary of 0.1.0 to 0.30.0, which is the editor 1.0.0 is made from.

- **An editor in the terminal:** tabs and panes, a file explorer with git colors and ignored files dimmed, a menu bar, the
  command palette, a file finder, project search, find and replace, several cursors, soft wrap, matching brackets and
  auto-closed pairs, jump list, session restore and recovery of unsaved text when the terminal window is closed.
- **Language servers:** diagnostics, completion, hover, go to definition, find references, go to symbol in a file and in the project, signature help, highlighting of every use of the name at the cursor, code actions, rename, format on save, and the
  server's log and restart commands. Rust works out of the box; others are set up in `settings.json`.
- **Plugins:** WebAssembly modules with a plugin API that only grows, consent per capability, a plugin manager with an
  official index and extra sources, language bundles, grammars and debug adapters as plugins. The Git pane (stage,
  commit, fetch, pull, push, changes, history) is a plugin.
- **Debugging and running:** run configurations and `.trcode/launch.toml`, breakpoints, stepping, watches, hover values and
  a toolbar, with adapters from plugins (Rust bundled; Python, Go, C, C++ and C# as plugins).
- **Files as they are:** a file keeps its encoding (UTF-8, UTF-8 with a BOM, UTF-16 with a BOM, and the legacy ones of
  "File: Reopen with Encoding...") and its line ending; the status bar shows both; a file that is not UTF-8 asks what to
  do; a character an encoding cannot hold refuses the save. Trailing whitespace and the final newline on save, and
  `.editorconfig` for indentation and those two.
- **The excerpt tab:** editable snippets of many files, used for the project-wide problems and changes, and read-only
  for a commit.
- **Everywhere:** Linux, Windows and macOS builds, 64-bit ARM for a Raspberry Pi, a Nix flake, and tests that measure
  big files and keep the editor under its time budgets.

## Version 0.30.0 (2026-12-23)

The last release before 1.0.0 that still changes names: the next ones keep what is promised under "Stability" in the README.

- **Names:** the Cargo package and the library are `trcode`, the Nix package is `trcode` (`terminal_code` stays as an alias), and
  the config folder is `trcode`: on the first start the files of the old `terminalcode` folder are copied across once and the
  old folder is left alone.
- **Files as they are:** a file keeps its encoding (UTF-8, UTF-8 with a BOM, UTF-16 with a BOM, and the legacy ones of
  "File: Reopen with Encoding...") and its line ending, and the status bar shows both. A file that is not UTF-8 asks what to
  do instead of only failing; a character an encoding cannot hold refuses the save. New palette commands: "File: Reopen with
  Encoding...", "File: Save with Encoding...", "Edit: Convert Line Endings to LF" and "to CRLF".
- **Saving:** the settings `trim_trailing_whitespace` and `insert_final_newline` (both off), made as one undo step with the
  cursors kept; and `.editorconfig` is read for `indent_style`, `indent_size`, `tab_width`, `trim_trailing_whitespace` and
  `insert_final_newline` (it wins over `settings.json` for the files it names). Its `end_of_line` and `charset` apply to new and empty files.
- **View:** the settings `render_whitespace`, `line_numbers` (`on`, `relative`, `off`) and `rulers`.
- **Language servers:** find references (`shift+f12`, a list grouped by file; `f4` and `shift+f4` step through the places).
- **Tabs** of files with the same name show the end of their path (`foo/mod.rs`, `bar/mod.rs`).
- **Fixed:** a view with many ranges to color (the Changes tab of a file with more than eight hunks) left the later hunks
  without syntax highlighting.
- **Kept for 1.0:** frozen copies of the files as 1.0 reads them, with tests that every 1.x must keep passing, and the stability
  policy in the README.

## Version 0.29.0 (2026-12-21)

Also covers the work of 0.28.0, which was never published.

- The excerpt tab: editable snippets of several files, with an error view of the problems the servers published, a
  Changes view of every file changed against `HEAD` (with revert hunk), scrolling through a snippet taller than the pane,
  and a click that makes a snippet the active one.
- Git history: a commit view in the editor, and in the Git plugin 0.7 a History button and key `h` that lists the commits
  (plugin API 1.18 and 1.19: `open_changes`, `git_log`, `open_commit`).
- The Errors view has an `[excerpt]` button on its title row; the problems of a closed tab stay in Errors.

## Version 0.27.1 (2026-12-18)

- Release builds are stripped and use fat LTO with one codegen unit.

## Version 0.27.0 (2026-12-08)

- Debug picks the cargo program of the file in front when the chosen Run is a command.
- Tests against the real C, C++ and C# debugger plugins.

## Version 0.26.0 (2026-12-04)

- Language bundles in the plugin manager: one row installs all the plugins of a language (Python, Rust, Go).

## Version 0.25.0 (2026-12-04)

- Debug messages go through the debugger plugin of the file's language (plugin API 1.17).
- Tests that waited for ever now give up and say what they looked for.

## Version 0.24.1 (2026-12-03)

- Shared test helpers; no change to the editor.

## Version 0.24.0 (2026-12-03)

- A release build for 64-bit ARM (Raspberry Pi) and a pinned `install.sh`.
- `[[debug]]` entries in `.trcode/launch.toml`; what a debug adapter said is shown when it ends before the first request.

## Version 0.23.0 (2026-12-02)

- Debug adapters come from plugins (plugin API 1.16): the Rust debugger is a bundled plugin, Python and Go (over a
  socket) follow, and the file in front chooses its debugger. Windows support is written and not yet run by hand.

## Version 0.22.0 (2026-11-27)

- Errors view: a copy button, a right-click menu, a double click and a selection that follows its problem.
- `alt+f8` and `shift+alt+f8` step to the next and previous change, in the diff tab and in the editor.
- The terminal survives a panic of its parser instead of losing its reader thread.

## Version 0.21.0 (2026-11-25)

- Tags for plugins (a closed set in the manifest and the index), searched with `/` and `tag:` in the plugin manager.
- Highlighting for Dockerfile, PowerShell and XML.

## Version 0.20.0 (2026-11-25)

- Soft word wrap (`alt+z`, the `wrap` setting), the matching bracket highlighted with "Go to Matching Bracket", and
  auto-closed brackets and quotes.

## Version 0.19.0 (2026-11-25)

- Session restore: the open tabs and panes of a project folder come back at the next start.
- A closed terminal no longer loses unsaved text: it is kept at the hangup and offered back at the next start.

## Version 0.18.0 (2026-11-22)

- A `[copy]` button on every notification.
- Open File and Open Folder: the list scrolls, `ctrl+b` browses the folder as a tree, `ctrl+e` opens the system's file chooser.

## Version 0.17.0 (2026-11-15)

- Completion matches a word inside a name, and says where the highlighted item comes from.
- The Errors view lists the problems of files that are not open.
- Select all occurrences (`ctrl+shift+l`), skip an occurrence, and the project path at the left of the menu bar.

## Version 0.16.1 (2026-11-10)

- Language server commands: restart, restart all, show the server's log, and "Editor: Restart".
- A warning or an error a server says (such as rust-analyzer's sysroot error) is shown, not dropped.

## Version 0.16.0 (2026-11-07)

- `ctrl+d` adds the next occurrence; Enter, a closing bracket, Tab and Shift+Tab act on every cursor.
- A click in the palette, the finder, the project search and the find bar puts the cursor there; the mouse works in the
  file finder, the project search and the plugin list.

## Version 0.15.0 (2026-11-07)

- A text cursor in the palette, the finder, the project search and the find bar.
- Open File and Open Folder list the folder typed so far; `ctrl+space` shows suggestions; the explorer copies, cuts and
  pastes files and folders; the pointer selects in every menu.

## Version 0.14.0 (2026-11-06)

- Move tabs by drag, keys and the tab menu; the menu bar shows the path of the open file.
- Open in the file manager or a terminal; a path in the terminal output has a right-click menu.
- TypeScript highlighting (ts, mts, cts, tsx).

## Version 0.13.0 (2026-11-03)

- The diff tab: a file next to its text in `HEAD`, live (plugin API 1.15); plugins can ask to discard the changes to a file
  after the editor asks you (plugin API 1.14).

## Version 0.12.3 (2026-11-02)

- JavaScript: functions, methods and constructors are highlighted before variables.

## Version 0.12.2 (2026-11-02)

- Launch entries: `${file}` and `${workspaceFolder}` in args, env values and cwd.

## Version 0.12.1 (2026-11-01)

- Launch file: `open` entries (a file with the system's program) and "Run: Open Launch File".

## Version 0.12.0 (2026-11-01)

- A language inside a language for plugins: an injection query in the manifest (plugin API 1.13).

## Version 0.11.0 (2026-10-31)

- Languages from plugins: a tree-sitter grammar as a plugin's data (plugin API 1.12). JavaScript highlighting and its
  language server entry. Building needs `cmake`.

## Version 0.10.2 (2026-10-30)

- The project's `.envrc` is loaded through direnv at startup.

## Version 0.10.1 (2026-10-26)

- `ctrl+click` on a path in the terminal output opens the file at its line and column.
- Plugin popups of text and programs under the debugger (plugin API 1.11).

## Version 0.10.0 (2026-10-25)

- The debugger: run configurations (`.trcode/launch.toml`), breakpoints, stepping, the Debug pane with watches, hover
  values as a tree, a debug toolbar, VS Code's keys (F5, F9, F10, F11).

## Version 0.9.5 (2026-10-24)

- Right-click menus for plugins (plugin API 1.10).

## Version 0.9.4 (2026-10-23)

- `open_file` takes a line and a column (plugin API 1.9).

## Version 0.9.3 (2026-10-23)

- `trcode --recent` opens the newest recent project; flags in any order, unknown flags refused.
- Plugins without a pane, and a budget that grows with the payload (plugin API 1.8).

## Version 0.9.2 (2026-10-22)

- Plugins call plugins and run commands (plugin API 1.6 and 1.7).
- Language server: renames of files, edits the server asks for, and a gutter mark for a line with code actions.
- Drag the explorer and the terminal to resize them; Find stays open while you edit.

## Version 0.9.1 (2026-10-22)

- Copy from the integrated terminal by dragging.

## Version 0.9.0 (2026-10-21)

- A pane right of the editor for plugins; `ctrl+k p` toggles it; the border beside the editor can be dragged.
- Plugins may run on a thread of their own with a budget that grows with the text (plugin API 1.5).

## Version 0.8.0 (2026-10-20)

- Plugin sources: extra indexes, asked first; a module is pinned by its hash on first install and refused if it changes.
- The official list is `Tim-kieboom/trcode-plugins`; plugins have a `description.md`, shown by `d`.

## Version 0.7.1 (2026-10-18)

- Git pane buttons: stage all, unstage all, commit, fetch, pull, push (plugin API 1.4, capability `git.remote`); buttons
  wrap in a narrow pane.

## Version 0.7.0 (2026-10-18)

- Plugins: a runtime, a manifest with consent, the plugin manager and the first plugin, Git, with git colors in the
  explorer and gutter marks for changed lines.

## Version 0.6.2 (2026-10-18)

- Format on save and Format Document, code actions (`ctrl+.`), rename symbol (`f2`), toggle line comment, indent and outdent.
- The repository became a Cargo workspace of crates.

## Version 0.6.1 (2026-10-17)

- The language server is rooted at a crate its project does not take in; the quit handshake reads the terminal's answer.

## Version 0.6.0 (2026-10-17)

- Several cursors, paragraph motion, move line (`alt+up`, `alt+down`), a menu bar, side and bottom bars with several views
  and the Errors view, Open Recent, and a background color per pane in the theme.

## Version 0.5.0 (2026-10-14)

- Settings: `sequence_timeout`, `notification_seconds`, `hide_ignored`; reset a config file to its default (a `.bak` is kept);
  hidden panes are remembered; the cursor follows focus.

## Version 0.4.0 (2026-10-13)

- Go to definition (`f12`, `ctrl+click`), the jump list (`alt+,` and `alt+.`), the tab right-click menu and Save as root on Linux.

## Version 0.3.0 (2026-10-13)

- Language server hover and completion (suggestions as you type, snippets, documentation), `-h` and `-v`, and ignored
  files dimmed in the explorer.

## Version 0.2.1 (2026-10-13)

- The command is renamed to `trcode`.

## Version 0.2.0 (2026-10-12)

- The language server client (diagnostics shown after the code, `f8` to step through them) and a Nix flake.

## Version 0.1.0 (2026-10-12)

- The first release: tabs, a file explorer, an integrated terminal, syntax highlighting, a keymap, a theme (SolDark and
  SolLight), settings, and a release workflow for Linux, Windows and macOS.
