# TerminalCode

A lightweight, keyboard-driven IDE for the terminal, built with Rust and [Ratatui](https://ratatui.rs).

![TerminalCode editing its own source, with the explorer on the left, a rust-analyzer hover popup and an integrated terminal below](screenshots/main_0_9_4.png)

*The background picture comes from the terminal emulator, not from TerminalCode.*

| | |
|---|---|
| ![The markdown viewer](screenshots/markdown_viewer_0_9_4.png) | ![The plugin manager](screenshots/plugin_manager_0_9_4.png) |
| *The markdown viewer* | *The plugin manager* |
| ![The test UI](screenshots/test_ui_0_9_4.png) | |
| *The test UI* | |

**Demo:** [watch a short video of TerminalCode in use](demos/trcode_demo.mp4) (37 MB).

## Status

**This is version 0.30.0.** What changed in each release is in the [CHANGELOG](CHANGELOG.md). The command is `trcode` (it was `terminal_code` before 0.2.1). Release builds for Linux (x86_64, and 64-bit ARM for a Raspberry Pi) and Windows (and macOS, best effort) are on the
[releases page](https://github.com/Tim-kieboom/TerminalCode/releases) with their checksums, or you can build from
source (see below). What is planned next is tracked in [docs/todo.md](docs/todo.md); the design is in
[docs/design.md](docs/design.md).

**Windows has been built and tested in CI only; nobody has tried it by hand in Windows Terminal yet.** The terminal
pane, key encoding, resize, paste and mouse reports there are the likeliest places for surprises. Please report what
you find. The Linux build is what the author uses. The Linux release binaries (x86_64 and the Raspberry Pi's 64-bit ARM) are built on Debian Bookworm and need
glibc 2.36 or newer (Debian 12, Ubuntu 22.04, Raspberry Pi OS Bookworm; see [Raspberry Pi](#raspberry-pi-and-other-linux-without-nix)),
except 0.24.0's x86_64 build, which needs 2.39. On an older system build from source.

## What it does

- **Editor:** tabs, split panes, undo and redo, smart indent, find and replace in a file, go to line, and the mouse
  (click, drag, double and triple click, the wheel, a right click menu, and a right click menu on a tab: close, close others, to the left or the right, close all, pin; a pinned tab stays at the left and is left alone by the close-many items). A file keeps the encoding and the line ending it was read with (see "Encodings" below).
- **Syntax colors** for Rust, TOML, JSON, JavaScript (`.js`, `.mjs`, `.cjs`, `.jsx`), TypeScript (`.ts`, `.mts`, `.cts`, `.tsx`), Markdown and Nix, and for any language a plugin brings (a tree-sitter grammar and a query: the Sol plugin is one; a language can hold another, as HTML holds JavaScript in `<script>` and CSS in `<style>`), computed on a background thread so typing never waits.
- **Explorer:** a project tree that shows what `.gitignore` leaves out dimmed (you can still open it), with create, rename, move (also by drag and drop), delete, copy, cut and paste (a copy of a folder is made on a thread), copy path / copy relative path, and open in the file manager, in a terminal tab, or in an external terminal (also in the tab menu and the palette).
- **Git:** the branch in the status bar, a color and a letter for changed files in the explorer and the tabs (folders take the strongest one inside), and a bar in the gutter for the lines that differ from what is staged (added, changed, removed). It uses your own `git` and only reads; a repository that is slow to answer is asked less often, and with no `git` or no repository it switches off with a message.
- **Plugins** (WebAssembly, sandboxed, early): open the manager with "Plugins: Manage" (palette or the View menu). It lists the official plugins from the official list, [trcode-plugins](https://github.com/Tim-kieboom/trcode-plugins) (fetched from GitHub when the manager opens and kept for the next time; offline the last copy is shown, and before the first fetch the list is empty), then those of your `plugin_sources`, and the ones you put in the `plugins` folder of the config folder yourself. Select one and press `enter` (install, update, turn on, or place), or `i` install/update, `I` (shift+i) update every plugin that has a newer version (after asking), `k` key: press the key that opens the plugin (with ctrl, alt or super, or a function key; one that is used already is refused), which is written to your `keymap.toml` as `{ open_plugin = "name" }` and works from then on, `d` about: what the plugin says about itself, from the `description.md` it ships with (a plugin may publish one next to its `manifest.toml`; it is installed with it), else the README its entry in the list links, `x` remove, `space` turn on or off, `p` place, `r` ask the index again, `/` search (below); `esc` stops a download. An install downloads the module over HTTPS from GitHub, checks it against the SHA-256 in the index, and only then puts it in the plugins folder; then you are asked what the plugin may do (once), then where its view goes: the bar next to the Explorer, the bar next to the Terminal, a pane right of the editor (for a preview; it needs a screen of 100 columns or more; drag the border between the editor and it to make it wider or narrower, or use "View: Wider Side Pane" and "View: Narrower Side Pane"; the width is remembered), or a popup (`plugins: open <name>` in the palette). Your choices are kept in `state.json`; the layout file is never changed (a plugin your `layout.ron` names stays where the file puts it). A plugin of your own is a folder with a `manifest.toml` and its module in the plugins folder; the manager leaves such folders alone. The manager shows each plugin's tags after its state (`#git`, `#rust`): what it is (`syntax`, `git`, `test`, `language-server`) and the language it is for (`c`, `c++`, `go`, `rust`, ...); a plugin lists them in its manifest (`tags = ["syntax", "rust"]`), the editor knows a fixed set of them and leaves out the others (they do not stop the plugin). `/` opens a search box: what you type limits the list as you type (words are looked for in the name, the id, the description and the tags, so `python` is enough), `tag:syntax` limits it to the plugins with that tag, and every word and tag has to hold. While the box has the keys it lists the tags (and, after `tag:` and a few letters, the ones that start with them); `enter` keeps the search and gives the keys back to the list (so `i`, `d` and the others work on what was found), `esc` forgets it (on the list, `esc` first clears a search and then closes). When what you search for is a language whose syntax the editor has built in (`rust`, `ts`, `md`), a line says so; a language with no grammar and no plugin says it is not available yet. A plugin can draw in a pane (the official list has a Git pane and a markdown preview that sits beside the editor), add actions to the palette and keys, and, if you allow it, read and change the state of the git repository. It runs apart from the editor with a budget, so a plugin that hangs or fails is stopped and cannot stop the editor.
- **Finder and project search:** open a file by name from anywhere (`ctrl+p`), and search the whole project (`alt+f`).
- **Integrated terminal:** a shell in a pane, with tabs, scrollback and mouse reporting, on Linux, macOS and Windows.
- **Command palette** (`f1`) for every action.
- **Everything is a file you can edit:** settings, key bindings, the layout and the themes are plain text files that
  are applied when you save them, with no restart.
- **Safe with your files:** a file changed on disk under your edits is never overwritten without asking, a deleted
  file stays open with a `[deleted]` note, and a read-only file is locked against edits. On Linux, `File: Edit Anyway (save as root)` in the palette unlocks such a file, and saving it (or saving a file in a folder you may not write to) asks for your password and has `sudo` write it: the password is never kept, every such save asks again.

## Build and run

Prebuilt binaries are on the [releases page](https://github.com/Tim-kieboom/TerminalCode/releases); on Linux, including a
Raspberry Pi, [`install.sh`](#raspberry-pi-and-other-linux-without-nix) installs one without Nix. To build from source,
you need a recent stable Rust toolchain (the project uses the 2024 edition) and `cmake` (plugins can bring a
language, and the WebAssembly support for their grammars builds a library that runs it; it is only used to copy
headers). On NixOS or with Nix, `nix develop` has both.

```bash
cargo build --release
./target/release/trcode [folder] [file ...]
```

The first folder you name is the project; the files are opened in tabs. With no arguments it opens the current
folder. `trcode -v` prints the version and `trcode -h` the usage (a file named like a flag opens with `--` before it).
The binary is `trcode.exe` on Windows.

Any terminal with true color works. A terminal that supports the
[kitty keyboard protocol](https://sw.kovidgoyal.net/kitty/keyboard-protocol/) (kitty and foot, for example)
reports every key combination; others get fallbacks for the combinations they lose.

### Nix and NixOS

The repository is a flake. Try it without installing, or install it into your profile:

```bash
nix run github:Tim-kieboom/TerminalCode -- [folder] [file ...]
nix profile install github:Tim-kieboom/TerminalCode
```

On NixOS, add it as an input and put `inputs.trcode.packages.${pkgs.stdenv.hostPlatform.system}.default` in
`environment.systemPackages` (the input's name is yours to choose; the package is `trcode`, and
`terminal_code`, its name before 1.0, builds the same package). On Linux the package puts `wl-clipboard` and `xclip` on the program's `PATH` for the
clipboard; `rust-analyzer` is not included, install it yourself for the language server. `nix develop` gives a shell
with the Rust toolchain to work on the code.

### Raspberry Pi and other Linux, without Nix

Every release has a build for 64-bit ARM (`aarch64-unknown-linux-gnu`: a Raspberry Pi 3 or newer with the 64-bit Raspberry Pi OS)
and one for x86_64, and an `install.sh` that installs the one for your machine. Run the `install.sh` of the release you want
(the script knows its own version, so what runs is what that release ships). For 0.30.0:

```bash
curl -fsSL https://github.com/Tim-kieboom/TerminalCode/releases/download/v0.30.0/install.sh | sh
```

For another version, put its tag in the address (`vX.Y.Z`; every release's page lists its `install.sh`).

It downloads the release's archive, checks it against the release's `SHA256SUMS`, and puts `trcode` in `~/.local/bin` (no
`sudo`; `TRCODE_INSTALL_DIR` picks another folder, and it says when that folder is not on your `PATH`). Running the
`install.sh` of a newer release updates the program; to remove it, delete `~/.local/bin/trcode` (and, if you want, the
config folder). Nothing else has to be installed: the clipboard works from the program itself, and over SSH through the
terminal (OSC 52, if your terminal allows it).

Limits:

- **glibc 2.36 or newer** (Debian 12, Ubuntu 22.04, the 64-bit Raspberry Pi OS **Bookworm** or newer), on a Pi 3 or newer or
  on x86_64. `install.sh` checks it. Alpine and other musl systems are refused. (0.24.0's x86_64 build needs glibc 2.39 and
  `install.sh` of that release did not check for it: on a system with 2.36 to 2.38 it installs a binary that does not
  start with `GLIBC_2.39 not found`; use 0.24.1 or newer.)
- **32-bit Raspberry Pi OS (armv7)** is not supported, because the plugin runtime has no 32-bit ARM support: use the
  64-bit OS.
- The Pi build is made and its plugin tests are run on a real ARM machine in the release workflow, and a failure there stops
  the release, but it has not been run on a Pi by hand yet: please report what you find.

**`.envrc` and `direnv`:** when the project folder (or a folder above it) has an `.envrc` and `direnv` is installed,
`trcode` loads its environment (`direnv export json`) before it starts, so test runs, the debugger, the terminal and the
plugins see the tools of the project's dev shell (`use flake` and the like). It says `direnv: loading ...` while it
works (the first load of a flake can take a while) and tells you in the status bar when it loaded or why it did not;
an `.envrc` that `direnv` has not been told to trust needs `direnv allow` in the folder first.

## Keys

Press `f1` for the command palette, which lists every action with its key. In every one-line input (the palette, the file finder, the project search, the find bar and its replacement, and the name prompts) `left`, `right`, `home`, `end` and `ctrl+left` / `ctrl+right` (by word) move the text cursor, `delete` and backspace edit at it, and `ctrl+u` clears the line. The defaults:

| Keys | Action |
|---|---|
| `ctrl+q` | Quit (asks first when something is unsaved) |
| `ctrl+s` / `ctrl+k a` | Save / save all |
| `f5` | Run: save all, build the active binary or example (or a command of `.trcode/launch.toml`) and start it in its terminal tab; in the explorer `f5` refreshes the tree |
| `f9` | Set a breakpoint on the line of the cursor or take it away (a click on the last column of the gutter does the same); they are remembered for the project |
| (`${file}`, `${workspaceFolder}`) | In `.trcode/launch.toml`, `args`, the values of `env`, `cwd` and `open` may use `${file}` (the active tab's file, whole path) and `${workspaceFolder}` (the project folder), as in VS Code. With `${file}` and an untitled buffer nothing runs |
| palette: "Run: Open Launch File" | Opens `.trcode/launch.toml` for editing, made from a template of commented examples when the project has none |
| (`open` in `launch.toml`) | `[[run]]` with `name = "Preview"` and `open = "${file}"` opens the file of the active tab with the system's program for it (a browser for `.html`), without a terminal tab; `open = "docs/index.html"` opens a fixed path from the project. An untitled buffer is refused: save it first |
| `ctrl+k c` | Git: open a diff of the file in front: a tab with the file as it is in `HEAD` on the left and the file itself on the right, which you edit as usual. Changes line up row for row (blank rows pad the shorter side), and the comparison follows what you type. `ctrl+click` on the bar of a changed line in the gutter does the same (a plain click there sets a breakpoint) |
| `alt+f8`, `shift+alt+f8` | Go to the next change, the previous change: in a diff tab the changes against `HEAD`, in a plain tab the lines with a bar in the gutter (against the index, so a staged change is not one). After the last it goes round to the first and says so. If your window manager takes `alt+f8`, use the palette ("Git: Next Change") or bind another key |
| `ctrl+k r` | Choose which binary, example or command `f5` runs (and run it); it is remembered for the project and shown in the status bar |
| `ctrl+k g` | Debug: start the file in front, or the binary or example chosen with the Run picker, under the debugger that is a plugin for it (the Rust one ships with the editor and needs `lldb-dap` from LLVM, or the program named by `TRCODE_DEBUG_ADAPTER`; Python and Go ones are separate plugins), stopping at the breakpoints; the Debug pane names the plugin and the adapter that run; `f5` goes on while a session runs. With no debugger turned on for the kind of file it says where to get one (Plugins: Manage) |
| `f10`, `f11`, `shift+f11`, `shift+f5`, `ctrl+shift+f5` | Debug, as in VS Code: step over, step into, step out, stop, restart |
| `ctrl+k n`, `ctrl+k i`, `ctrl+k u`, `ctrl+k x` | Debug: step over, step into, step out, stop |
| `ctrl+k v` | Show or hide the Debug pane (call stack and variables; in it: arrows, `enter`, `right` and `left` to open or close, `tab` between the three lists, `esc` to leave) |
| (toolbar) | While a debug session goes a small bar sits in the middle of the first line of the editor: `paused`, `running` or `starting`, and a button for continue `▶`, step over `↷`, into `↓`, out `↑`, restart `↻` and stop `■` (which closes the debugger). The step buttons are dim while the program runs |
| right click on a name | "Add to Watch" in the editor's menu (inside a selection the selection is watched, else the name under the click); "Remove from Watch" when it is watched already. It works before a session too: the value shows at the next stop. The palette has "Debug: Toggle Watch" for the name at the cursor |
| `w` | In the Debug pane (the keyboard is in it with `ctrl+k v`) or in a kept hover box: pins the selected variable as a watch, the third list of the pane. A watch shows what its expression comes to at each stop and opens like a variable; `delete` takes it away; they are remembered for the project. Watches use the safe hover evaluation (variable paths only, no calls or calculations) |
| mouse pointer, `f6` | While a program is stopped: rest the pointer on a variable (or select an expression first) to see its value in a box; a struct or list opens like in the Debug pane. A click in the box or `f6` keeps it (then arrows, `right`, `left`, `enter`, `esc`); stepping updates it. `lldb-dap` reads variable paths on hover (no calls, no calculations) and says so when it refuses |
| `ctrl+z`, `ctrl+y` | Undo, redo |
| `ctrl+c`, `ctrl+x`, `ctrl+v` | Copy, cut, paste (also `ctrl+insert`, `shift+delete`, `shift+insert`) |
| `ctrl+a` | Select all |
| `tab`, `shift+tab` | Indent, outdent (a selection over several lines indents each line) |
| `ctrl+/` | Toggle line comment on the cursor line, every selected line or each cursor's line: `//` for Rust, JavaScript, TypeScript and JSON, `#` for TOML and Nix, `<!-- -->` for Markdown (`ctrl+7` on a terminal without the kitty keyboard protocol) |
| `ctrl+]`, `ctrl+[` | Move the whole line (every selected line, each cursor's line once) one level in or out, with the cursor staying on its text. Without the kitty keyboard protocol `ctrl+[` is the escape key, so there `ctrl+]` (also `alt+]`) indents and `alt+\` outdents |
| arrows, `home`, `end`, `ctrl+home`, `ctrl+end` | Move; add `shift` to select |
| `ctrl+o` | Open a file by its path (relative to the project, absolute, or from `~`). Under the path the entries of the folder typed so far are listed (folders first, matched by the letters you type in order: `src/cmp` finds `src/components/`; names with a dot wait for a dot): `up` and `down` move the highlight, `tab` completes the name (what the matches share, then the highlighted one), `enter` goes into a highlighted folder or opens a highlighted file, `ctrl+enter` takes exactly what is typed, backspace after a `/` goes up a folder, `..` and `~` work, and a click on a row is `enter` on it; `page up`/`page down` and the wheel scroll a long list, and `ctrl+b` swaps the list for a tree of the folder (the explorer's, with `right` and `left` to open and close, `left` on the top going up a folder, `.` for dot names, `enter` to choose, `ctrl+b` to go back to typing); `ctrl+e` opens the system's own file dialog instead (Explorer on Windows, Finder, the desktop's dialog on Linux) and opens what it gives; "File: Open Folder..." in the menu or the palette asks for a folder the same way (only folders are listed; `enter` on a part goes in, `enter` on the whole name or on a folder already shown opens it) and starts the editor again in it (the open tabs are closed; unsaved ones are asked about first) |
| `ctrl+k m` | Open the main menu (the `≡` icon in the top row opens it too; the row also shows the path of the open file, from the project folder): File (new, open a file or a folder, open recent, save), View, Settings and Quit, each group opens a menu to its right with the keys its items have; `esc` closes it and the keyboard stays where it was |
| `ctrl+k f r`, `ctrl+k f s`, `ctrl+k f l`, `ctrl+k f c` | Read the file again with another encoding, save it with another, convert its line endings to LF or to CRLF (also in the File menu) |
| `ctrl+k d` | Show the list of problems the language servers report (errors first; files that are not open are listed too, when the server reports on the whole project as rust-analyzer's `cargo check` does), in the bottom bar next to the terminal; `enter` or a click opens one (`ctrl+click` or a double click also goes to where the word there is defined), `esc` goes back to the editor. The selected problem stays selected while the servers say the list again (it is followed by what it says, not by its row), and `[copy]` on the title row copies it as `file:line:column message`; it is dimmed while none is selected. A right click on a problem selects it and opens a menu: Copy Full (the same), Copy Message (what the server said) and Copy Path and Place (`file:line:column`) |
| `alt+up`, `alt+down` | Move the line (or the selected lines) up or down |
| `ctrl+up`, `ctrl+down` | Move to the previous or next blank line (a line of only spaces counts as blank); add `shift` to select up to it |
| `ctrl+alt+up`, `ctrl+alt+down` | Add a cursor on the line above or below (typing, deleting, moving and selecting then act on every cursor; `alt+click` adds one at the pointer, `alt+drag` a selection; `esc` or a plain click goes back to one cursor; copy, paste and indent use the main cursor only) |
| `ctrl+d` | Select the word at the cursor, and each time again the next place the selected text is (round to the start of the file), as one more cursor; typing then changes every one of them at once. A word only matches whole words, other text matches wherever it is. Enter (with the smart indent after a bracket), a closing bracket, `tab` and `shift+tab` act on every cursor too |
| `ctrl+shift+l` | Select every place the selected text (or the word at the cursor) is, as cursors |
| `ctrl+k ctrl+d` | Move the newest cursor on to the next place of its text, leaving the current one out |
| `ctrl+u` | Take the newest cursor back |
| `ctrl+f`, `ctrl+r` | Find in the file, replace: every match is highlighted and the current one selected. The bar stays open while you use the editor (a click in the text, or moving on with the keys, takes the keys back from it): the matches stay highlighted and follow what you type, `f3` and `shift+f3` go to the next and previous match from the cursor wherever you moved it, `ctrl+f` brings the keys back to the bar, `esc` closes it. In the bar: `enter`/`down` next, `shift+enter`/`up` previous, `alt+c`, `alt+w`, `alt+r` case, whole word and regex |
| `ctrl+g` | Go to line (`line` or `line:column`) |
| `ctrl+p` | Find a file by name (`name:42` opens it at line 42; `alt+enter` opens it beside this pane) |
| `alt+f` | Search the project; `f4` and `shift+f4` step through the results |
| `f8`, `shift+f8` | Go to the next, previous diagnostic (errors and warnings a language server found, written after the code of their line and underlined) |
| `f12`, `ctrl+click` | Go to where the word at the cursor (or under the pointer, for `ctrl+click`) is defined, opening the file when it is not open; a file outside the project (the source of the standard library) opens read-only and stays with the same language server; `alt+,` goes back |
| `shift+f12` | Find references: lists where the word at the cursor is used, the declaration included, grouped by file; `enter` or a click goes to one (`alt+,` goes back); after the list is closed `f4` and `shift+f4` step through the places, as through the results of a project search (the newer list is the one stepped) |
| `alt+o` | Go to symbol in the file: the language server's outline as a list (nested symbols are indented, the one the cursor is in is selected), narrowed by typing with a fuzzy match; `enter` or a click goes to the name and `alt+,` goes back |
| `alt+t` | Go to symbol in the project: a search over the symbols of the whole project, sent to the language server as you type (after a short pause); with rust-analyzer only types are found unless its setting `workspace.symbol.search.kind` is `all_symbols` |
| (by itself) | Highlight occurrences: rest the cursor on a variable (or any name the language server knows) and every place it is used in the file is marked; it follows scopes, so another variable of the same name is not marked. The theme slot is `editor.occurrence` |
| `ctrl+shift+space` | Signature help: the signature of the call the cursor is in, in a box above it with the parameter being typed marked and its documentation below when there is room; it also shows by itself after `(` and `,` (the characters the language server names), follows the cursor from parameter to parameter, and `esc` or leaving the call (a `)`) closes it. Terminals that cannot tell `ctrl+shift+space` apart from `ctrl+space` need the typed trigger or a key of your own for "Signature Help: Show Parameters of the Call" |
| `f2` | Rename the symbol at the cursor everywhere it is used (a language server finds the places): a prompt takes the new name; files that are not open are written, open ones get the edit as one undo step and stay unsaved; nothing changes if any file does not fit the server's answer, a file is outside the project, or the server asks to move a file |
| `ctrl+.` (`alt+enter` where the terminal cannot tell `ctrl+.` apart) | What the language server offers to do at the cursor or the selection (a quick fix for a problem there, such as importing a missing name, or a refactoring), in a box: `enter` or a number picks one. The edit is made in the open files as one undo step each and left unsaved; a file the edit names that is not open is opened in a tab first |
| `alt+shift+f` | Format the open document with its language server (palette: "Language: Format Document"), without saving; "Language: Format Selection" formats the lines of the selection. See `format_on_save` under `language_servers` to format when saving |
| `f6` | What the language server says about the word at the cursor (its type, signature and documentation), with any problem it reports for that spot shown first, in a box under it. The same box comes up by itself when the mouse pointer rests on a word for about half a second and goes when the pointer moves on; `f6` with that box up keeps it until a key (the arrow and page keys scroll it, `esc` or `f6` closes it, any other key closes it and does its work). The wheel over the box scrolls it |
| `f7` | The whole text of the diagnostics on the cursor's line in a box (for a message that is cut after the code; arrows and page keys scroll, any other key closes) |
| `ctrl+space` | Show the suggestions of the language server at the cursor without typing a letter first (palette "Language: Show Completions"); inside a word it narrows to it. The box then works as below |
| `tab`, `up`, `down`, `esc` | While the box of suggestions is open (it appears as you type, from a language server): a name matches when what you typed starts it, starts a word in it (`string` finds `to_string`), is inside it, or has its letters in it in order (`tstr`), best matches first; `tab` writes the highlighted one (a call with its brackets and the first argument selected, and the `use` line it needs, as one undo step), `up` and `down` move the highlight, `esc` closes the box; `enter` writes the highlighted one too once you have moved the highlight with `up` or `down` (so typing and pressing `enter` never inserts a suggestion by accident), and otherwise closes the box and is a newline; a line at the bottom of the box says where the highlighted one comes from (`use std::collections::HashMap`, so two items of the same name can be told apart) or else its whole signature; a small box above shows the documentation of the highlighted one (`pgup` and `pgdn`, or the wheel over it, scroll it when it is longer) |
| `alt+,`, `alt+.` | Back to where the last jump left, and forward again (the places are recorded by go to line, a search or finder hit, `f8`, another file coming to the front and a mouse click more than a screen away; plain movement, typing and paging record nothing; the list keeps 100 places and moves them with your edits) |
| `ctrl+shift+\` (`ctrl+4` in a terminal without the kitty keyboard protocol) | Moves the cursor to the bracket that matches the one next to it, to the same side of it, so pressing it again comes back; a message when there is none. The bracket next to the cursor and its match are drawn in their own style (theme slot `editor.bracket`). Only `()`, `[]` and `{}` count, and brackets inside strings and comments count like any other. The highlight looks a screenful away, the jump 10,000 lines |
| `ctrl+n`, `ctrl+w` | New file, close tab |
| `ctrl+tab`, `ctrl+shift+tab` | Next, previous tab (the wheel over the tab strip steps through the tabs too) |
| `ctrl+shift+page down`, `ctrl+shift+page up` | Move the tab in front one place right, left (a drag of the tab with the mouse does the same, and so does "Move Left" and "Move Right" in its right-click menu); a pinned tab stays among the pinned ones, a loose tab among the loose |
| `ctrl+k e`, `ctrl+k w`, `ctrl+k z` | Close other tabs, close all tabs, reopen the closed tab |
| `ctrl+k right`, `ctrl+k down` | Split the pane |
| `alt+h`, `alt+j`, `alt+k`, `alt+l` | Move to the pane on the left, below, above, on the right |
| `ctrl+b` | Move to the explorer (inside the explorer: `a` new file, `shift+a` new folder, `r` or `f2` rename, `m` move, `ctrl+c` / `ctrl+x` / `ctrl+v` copy, cut and paste a file or folder, `delete`, `.` show or hide dotfiles, `f5` refresh) |
| `ctrl+k b`, `ctrl+k s`, `ctrl+k p` | Show or hide the explorer, the status bar, the side pane (the pane right of the editor: a plugin's preview) |
| `` ctrl+` `` | Show, focus or hide the terminal |
| `alt+m` | Mouse on or off for this run (off lets the terminal select text) |
| `alt+z` | Word wrap on or off for this run (the setting `wrap`; up and down then move by row, `home` and `end` go to the ends of the row first) |

Inside the terminal pane every key goes to the shell except `ctrl+b`, which starts a short chord: `ctrl+b e`
returns to the editor, `ctrl+b x` to the explorer, `ctrl+b t` hides the pane, `ctrl+b c` opens a new terminal tab,
`ctrl+b n` and `ctrl+b p` step through the tabs, `ctrl+b 1` to `9` pick one, `ctrl+b w` closes it, and
`ctrl+b ctrl+b` sends a real `ctrl+b` to the shell. `shift+page up` and `shift+page down` scroll its history.

To copy from the terminal, drag over the text with the mouse: letting go copies it (a double click takes a word, a triple click a line), and `ctrl+shift+c` (or `ctrl+b y`, for a terminal that sends `ctrl+shift+c` as `ctrl+c`) copies it again; "Terminal: Copy Selection" in the palette does too. A press, typing, another tab or the history moving drops the selection. When a program in the pane has asked for the mouse (vim, htop, `less`), a plain drag belongs to it and `shift`+drag selects.

To open a path in the output, hold `ctrl` over it (`src/main.rs`, `src/main.rs:12:5`, rustc's `--> src/lib.rs:3:9`, a `file:line` of a stack trace, an absolute path): it is underlined, and `ctrl+click` opens the file at that line and column (a folder is shown in the explorer). Only files and folders that are there are links, a relative path is the project's (or, on Linux, the folder the shell is in; failing both, the one file of the project that ends with it, such as `mod.rs:3` from a build run in another folder), a right click on one offers to open it or copy its path, and a path that wraps onto the next row of the screen is one link. A program that asked for the mouse keeps the click; `shift+ctrl+click` is for the editor.

## Configuration

The files live in the `trcode` folder of your config directory (`~/.config/trcode` on Linux,
`~/Library/Application Support/trcode` on macOS, `%APPDATA%\trcode` on Windows). Every one is optional,
and TerminalCode applies a file as soon as you save it. From the command palette, `Config: Open Settings`, `Open
Keymap`, `Open Layout` and `Open Theme` open the file, making it from the built-in default first when it is missing.
`Config: Reset Settings to Default` (and the same for the keymap, layout and theme) asks first, keeps the file you have as
`NAME.bak` (an older backup is replaced) and puts the built-in default in its place; `Config: Forget Hidden and Shown Panes`
does the same for `state.json`.

**Coming from before 1.0:** the folder was called `terminalcode`. The first time a new version starts and finds that folder,
it **copies** its files into `trcode` (a note says how many), and from then on only `trcode` is read and written. The old folder is
left as it was, so going back to an older version still finds its files, but what an older version writes there afterwards is not
picked up, and a file you change in `trcode` is the one that counts. If a file cannot be copied (the note says which), the copy is
tried again at the next start and nothing already copied is overwritten. The Nix package was `terminal_code`; it is `trcode` now
and the old name keeps building the same package for every 1.x release.

- **`settings.json`** (comments and trailing commas are allowed). A setting you leave out keeps its default. When a new version adds a setting, trcode adds it to this file for you at the next start or reload, with its default value and its comments after your last entry (nothing of yours is changed, and a setting you delete later stays deleted). It does not touch a file that does not parse, one with a comment after its last entry, one that is open in a tab with unsaved changes, or one it cannot write: it says so, and the defaults apply.

  | Setting | Default | Meaning |
  |---|---|---|
  | `theme` | `null` | The name of a file in `themes/` (without `.toml`). `null` is the built-in fallback theme, which is not listed as a theme to choose |
  | `shell` | `null` | The program the terminal runs; `null` is your own shell. Applies to new terminal tabs |
| `terminal` | `null` | The program "Open in External Terminal" starts, as a list with `${folder}` for the folder, for example `["kitty", "--directory", "${folder}"]`; `null` tries `$TERMINAL` and the usual terminals of the system |
  | `mouse` | `true` | Whether the mouse is on at the start |
  | `tab_size` | `4` | Columns a tab character draws (1 to 16) and columns of one level of space indentation |
  | `indent_style` | `"spaces"` | What the Tab key inserts: `"spaces"` or `"tabs"` |
  | `detect_indent` | `true` | A file that already has indentation keeps its own; the two settings above are for files with none |
  | `sequence_timeout` | `1000` | Milliseconds (200 to 5000) a half-typed key sequence such as `ctrl+k ctrl+i` waits for its next key; then it is dropped, and the status bar shows the keys while it waits. `0` waits for ever |
  | `notification_seconds` | `4` | Seconds (1 to 60) a plain message stays on screen. Errors stay until you press a key or click (a click on the `[copy]` button on a message's top edge copies its whole text to the clipboard instead, and leaves the message) |
  | `hide_ignored` | `false` | `true` leaves the entries your ignore rules skip (`target/`, `node_modules/`) out of the explorer instead of listing them dimmed. The file finder and project search never list them |
  | `wrap` | `false` | `true` cuts long lines into rows at the width of the editor, at a space when one fits (the rows after the first are indented like the line); `false` shows each line on one row and scrolls sideways. `alt+z` (palette: "View: Toggle Word Wrap") switches it until the settings are read again. Up and down move by row, `home` and `end` go to the ends of the row first and of the line on the second press. A line over 100 KB is not cut. In a diff the shorter side is padded so the two stay in step |
  | `trim_trailing_whitespace` | `false` | `true` takes the spaces and tabs off the end of every line when you save. It is one undo step, made after the language server's formatting, and every cursor stays where it was in the text |
  | `insert_final_newline` | `false` | `true` ends a file that is not empty with a line ending when you save (the one the file uses, `\n` or `\r\n`); an empty file stays empty |
  | `render_whitespace` | `"none"` | Which spaces (`·`) and tabs (`→`) are drawn with a mark: `"none"`, `"tabs"`, `"trailing"` (those at the end of a line) or `"all"`. The theme slot is `editor.whitespace` |
  | `line_numbers` | `"on"` | `"relative"` numbers the other lines by how far they are from the cursor's; `"off"` leaves only the column of the marks |
  | `rulers` | `[]` | Columns after which a faint line is drawn, for example `[80, 100]`, only where there is no text. The theme slot is `editor.ruler` |
  | `auto_close_pairs` | `true` | Typing `(`, `[`, `{` or a quote also writes the closer (when what follows is a space, a closer or the end of the line, and a quote not right after a word, so `don't` stays); typing the closer steps over it, an opener typed over a selection wraps it, Backspace between an empty pair takes both, and `enter` between brackets opens a line for the cursor. The pairs depend on the language (Rust has no `'`, Markdown has the backtick). `false` types only what you type |
  | `restore_session` | `"always"` | What starting in a project folder does without a file named: `"always"` brings back the tabs of the last run there (cursor, scroll, pinned tabs and the split panes), `"ask"` asks first, `"never"` keeps nothing. A file that is gone is skipped, and a file named on the command line is opened instead |
  | `plugin_sources` | `[]` | More places to install plugins from: URLs of plugin indexes (an `index.json` like the one of [trcode-plugins](https://github.com/Tim-kieboom/trcode-plugins)), for example `["https://raw.githubusercontent.com/you/trcode-plugins/main/index.json"]`. Their plugins appear in "Plugins: Manage" beside the official ones, marked with where they come from (`you/trcode-plugins`), and installing one asks first, showing the source and the module's hash. Only https addresses of github.com and githubusercontent.com work. A source cannot take the name of an official plugin, and a plugin that came from a source is updated only from that source. A source's index is not cached: offline, its plugins are not listed (the ones installed stay) |
  | `plugin_file_types` | `{}` | For a plugin that gets the text of the files you open (the capability `files.text`, for example a markdown preview), by plugin id, which kinds of file it may get: extensions without the dot, `{ "markdown": ["md"] }`. The plugin's manifest names the most it can get (`file_types`) and this only narrows that (`[]` gives it none); a plugin not named here gets what its manifest names and you allowed when you turned it on. Only the saved text of the file in front is sent, never more than 1 MB |
  | `language_servers` | Rust (`rust-analyzer`), Nix (`nil`), JSON (`vscode-json-language-server`) and JavaScript and TypeScript (`typescript-language-server`, one entry named `javascript` for `.js`, `.mjs`, `.cjs`, `.jsx`, `.ts`, `.mts`, `.cts` and `.tsx`) | Language servers by name: `command`, `args`, `extensions`, `root_files`, raw `initialization_options`, `language_ids` (what the server is told a file is, by file name: `{ "settings.json": "jsonc" }`; see below) and `format_on_save`. The defaults are in `defaults/settings.jsonc`; your entry for one of them overrides only the fields you write (`"rust": { "format_on_save": true }`), `null` turns a server off, and another name adds one. A server needs to be installed. `format_on_save` (on for Rust by default, off for the others): `true` formats a file with its server before saving it (for Rust, `rust-analyzer` runs `rustfmt` with your `rustfmt.toml`); saving never waits for a server that is not ready for more than 10 seconds, or for a format for more than 2, and the file is then saved as it is with a message saying why. Quitting waits for the saves, `ctrl+q` again skips the formatting and `esc` gives up the quit |

  An `.editorconfig` in the project (or a folder above it) is read too: `indent_style`, `indent_size`, `tab_width`, `trim_trailing_whitespace` and `insert_final_newline` for the files its sections name. For those files it wins over `settings.json` (and over the indentation the file already has); what it leaves out comes from the settings. It is read when a file is opened, so reopen a file after you change it. `end_of_line` (`lf` or `crlf`) and `charset` are used for a new or empty file only: a file with text keeps its own line ending and encoding ("Edit: Convert Line Endings" and "File: Save with Encoding..." change them).

  `language_ids` is for JSON files that allow comments: a JSON language server flags comments and trailing commas in a file it is
  told is `json`. Files that are known to allow them are sent as `jsonc` already (`settings.json` in the config folder,
  `.vscode/*.json`, `tsconfig*.json`, `jsconfig.json`, `devcontainer.json`); an entry of `language_ids` goes by the bare file
  name, so `"settings.json"` matches every file with that name, and it wins over the built-in names. A change restarts the
  servers.

  A mistake in the file (wrong type, a value out of range) is reported as a notification that names the setting,
  and the settings you had stay in force.
- **`keymap.toml`** adds to or removes from the default key bindings.
  [defaults/default_keymap.toml](defaults/default_keymap.toml) lists every action and key name.
- **`layout.ron`** says which panes there are and how they are arranged: see
  [crates/ui/defaults/default_layout.ron](crates/ui/defaults/default_layout.ron). A `SideBar`, `BottomBar` or `RightBar` holds a list of views (the
  explorer, the terminal, plugin views) and shows one at a time, with their names in its title row; click a name to
  switch, or use `Bar: Next View` from the palette. A `RightBar` sits to the right of the editor (`hidden: true` starts it hidden; `ctrl+k p` shows and hides it, and what you did last time is remembered; for example
  `Row([Pane(view: Editor), Percent(40, RightBar(views: [Plugin("markdown")]))])`) and is left out on a screen narrower
  than 100 columns.
  Drag the right edge of the explorer, or the top edge of the terminal's bar, to make them bigger or smaller: the size holds while the editor runs and is not saved (the layout file stays what you wrote, and wins again when you change it; `View: Reset Pane Sizes` puts the file's sizes back).
  A pane can say `hidden: true` to start hidden. What you hide or show while working is remembered in `state.json` in the same
  folder, written at every change, and wins over the layout at the next start; delete that file to go back to the layout.
- **`recent.json`** is the list behind File > Open Recent, written by the editor (the last 10 files and 10 folders); delete it to forget them, or use Clear Recent.
- **`themes/NAME.toml`** is a theme: a palette of colors and the style of every part of the screen. Choose one with
  `"theme": "NAME"`. The built-in Dark, Light, SolDark and SolLight are only templates: `Theme: New...` in the palette
  makes a theme from one, names it, chooses it and opens it. A built-in theme still stands behind every theme file and
  is the fallback when `theme` is `null`; an old `"theme": "dark"` with no `themes/dark.toml` gives one warning and the fallback.
  A pane can have its own background colour: `[background.editor]`, `explorer`, `terminal`, `statusbar` and `popup` (every
  box) take the same keys as `[background]`, and a key left out is the screen's, so a darker terminal pane is
  `[background.terminal]` with `color = "#181818"`.

## Closing the terminal without quitting

If the terminal window is closed (or the process is told to end) while a file has unsaved changes, trcode keeps the text in the `recovery` folder of its config folder and exits. The next time you start it in the same project folder it asks whether to bring the text back: `y` recovers it, `n` throws it away, `esc` asks again next time. A file that changed on disk in the meantime is not overwritten: its text opens in a new tab named "recovered: ...". This covers a closed terminal and a `kill`, not a crash or a power cut.

## Coming back to your tabs

When you start trcode in a project folder without naming a file, the tabs and panes of the last run there come back: the files in their order, the tab in front, pinned tabs, the split panes, and each cursor and scroll position. A file that is gone is skipped, with one message. A file you name on the command line is opened instead (`trcode src/main.rs`), and the `restore_session` setting (`"always"`, `"ask"` or `"never"`) decides whether this happens at all. The session is kept when you quit and when the terminal is closed.

## Stability

From 1.0, a file or a command that works in one 1.x release works in every later one. The settings in `settings.json`, the
keymap (its format, the key spellings and the action names), `layout.ron`, `theme.toml` and its slot names, the files in the
state folder, the command line flags, the config folder (`trcode`) and the plugin API (`1.x`, which only grows) are kept: things
are added, not renamed or removed. A thing that has to go is deprecated first (it keeps working, says so when it is used, and is in
the [CHANGELOG](CHANGELOG.md)) and is removed in 2.0 at the earliest. Not promised: the titles in the command palette, the look
of the boxes, the text of messages, the colors of the built-in themes, and how fast anything is. Files written for 1.0 are in
the tests, so a change that breaks them fails CI. The details are in [docs/design.md](docs/design.md), "Stability".

## Known limits

- A single line of plain ASCII (a minified bundle, a one-line JSON dump) is fine up to 10 MB (about 13 ms per key). A
  single line with other characters in it (accents, CJK, emoji, a tab) is walked character by character and gets slower
  than 50 ms at about 500 KB (100 ms at 1 MB). Files made of many ordinary lines are fine: 10 MB opens in about 10 ms.
- Encodings: UTF-8 (with or without a BOM), UTF-16 with a BOM and the legacy encodings in the list of "File: Reopen with Encoding..." are read and written; nothing guesses beyond the BOM and the UTF-8 check, so a legacy file is opened by choosing its encoding. `.editorconfig`'s `charset` and `end_of_line` apply to new and empty files only.
- Undo is linear (no undo tree), and cursors beyond the first only take part in typing, deleting and moving.
- **Language server commands** (palette): "LSP: Show Server of This File" says which server the file has, "LSP: Restart Server of This File" and "LSP: Restart All Servers" end the servers and start them again (also one that was switched off), and "LSP: Show Server Log of This File" opens what the server said (its error output, log messages, and when it started, ended or was restarted) in a tab that cannot be edited. "Editor: Restart" ends the editor and starts it again in the project folder (the project's `.envrc` is read again; open files are closed, and unsaved ones asked about first).
- **Suggestions without `std`, or no suggestions from the standard library:** `rust-analyzer` finds the standard library by running `rustc --print sysroot`, so `rustc` has to be on the `PATH` the editor was started with (an editor started from a launcher, not from a shell with your toolchain, may not have it; on NixOS the system `cargo` comes without `rustc`). The editor shows what the server says about it ("rust: Workspace ... has sysroot errors") when it is a warning or an error. Put `rustc` on the `PATH`, or give the server its sysroot in `settings.jsonc`: `"language_servers": { "rust": { "initialization_options": { "cargo": { "sysroot": "/path/to/the/toolchain" } } } }`.
- Language servers are set up in `settings.json` under `language_servers` (Rust through `rust-analyzer` works out of the box);
  they give diagnostics, suggestions, hover, go to definition, code actions, rename and format on save. A server that only
  checks open files (such as `pylsp`) shows problems for open files only, and says so in the Errors view.
- Run configurations and the debugger are built in, but a debug adapter (other than Rust's) and a language beyond the built-in ones come from a plugin: install it in the plugin manager.
- There is no vim layer yet; the editor works like an IDE. It is not planned for 1.0 (see the backlog in
  [docs/todo.md](docs/todo.md)).
- On macOS the terminal pane's timing tests are flaky in CI, and the manual test pass on Windows Terminal is still
  to be done.

## License

Licensed under either of

- [Apache License, Version 2.0](LICENSE-APACHE)
- [MIT license](LICENSE-MIT)

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this project by you,
as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
