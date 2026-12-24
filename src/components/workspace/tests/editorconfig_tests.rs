use std::fs;
use std::path::{Path, PathBuf};

use crate::components::editor::{Editor, IndentKind, IndentPrefs, IndentStyle, TabWidth};
use crate::components::workspace::{SaveHygiene, Workspace};

/// A project folder with `.editorconfig` holding `rules` and the file `name` holding `text`.
fn project(rules: &str, name: &str, text: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    // The temporary folder may sit under a folder with an `.editorconfig` of its own.
    fs::write(
        dir.path().join(".editorconfig"),
        format!("root = true\n{rules}"),
    )
    .unwrap();
    let path = dir.path().join(name);
    fs::write(&path, text).unwrap();
    (dir, path)
}

fn opened(path: &Path) -> Workspace {
    let mut workspace = Workspace::new(Editor::default());
    workspace.open_path(path).unwrap();
    workspace
}

/// The indentation of the document in front: what an edit gives its view.
fn indent(workspace: &Workspace) -> IndentStyle {
    let id = workspace.active_document_id().unwrap();
    workspace.documents[&id].indent
}

fn tab_width(workspace: &Workspace) -> usize {
    workspace.active_editor().view().tab_width().get()
}

#[test]
fn the_project_decides_the_indentation_of_a_file_over_its_own_style_and_the_settings() {
    let (_dir, path) = project(
        "[*.rs]\nindent_style = space\nindent_size = 2\n",
        "a.rs",
        "fn f() {\n\treturn;\n}\n",
    );

    let workspace = opened(&path);

    assert_eq!(
        indent(&workspace),
        IndentStyle::Spaces(2),
        "not the tabs the file shows"
    );
}

#[test]
fn tabs_and_their_width_come_from_the_project() {
    let (_dir, path) = project(
        "[Makefile]\nindent_style = tab\ntab_width = 8\n",
        "Makefile",
        "all:\n    true\n",
    );

    let workspace = opened(&path);

    assert_eq!(indent(&workspace), IndentStyle::Tabs);
    assert_eq!(tab_width(&workspace), 8);
}

#[test]
fn only_an_indent_size_changes_the_width_and_keeps_the_kind_of_the_settings() {
    let (_dir, path) = project("[*]\nindent_size = 3\n", "a.txt", "x\n");

    let workspace = opened(&path);

    assert_eq!(indent(&workspace), IndentStyle::Spaces(3));
    assert_eq!(tab_width(&workspace), 3, "tab_width follows indent_size");
}

#[test]
fn a_file_the_project_says_nothing_about_keeps_what_it_had() {
    let (_dir, path) = project("[*.rs]\nindent_style = tab\n", "a.txt", "x\n  y\n");

    let workspace = opened(&path);

    assert_eq!(
        indent(&workspace),
        IndentStyle::Spaces(2),
        "detected, as before"
    );
    assert_eq!(tab_width(&workspace), TabWidth::default().get());
}

#[test]
fn what_the_project_leaves_out_comes_from_the_settings() {
    let (_dir, path) = project("[*]\nindent_style = space\n", "a.txt", "x\n");
    let mut workspace = Workspace::new(Editor::default());
    workspace.set_indent_prefs(IndentPrefs {
        kind: IndentKind::Tabs,
        size: TabWidth::new(6).unwrap(),
        detect: true,
    });
    workspace.open_path(&path).unwrap();

    assert_eq!(
        indent(&workspace),
        IndentStyle::Spaces(6),
        "the width is the setting's"
    );
}

#[test]
fn a_project_that_says_trim_wins_over_a_setting_that_is_off() {
    let (dir, path) = project(
        "[*]\ntrim_trailing_whitespace = true\ninsert_final_newline = true\n",
        "a.txt",
        "a  \nb",
    );
    let mut workspace = opened(&path);
    workspace.set_save_hygiene(SaveHygiene::default());
    workspace.with_editor(|editor| editor.insert_text("x").unwrap());

    workspace.save_active().unwrap();

    assert_eq!(
        fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "xa\nb\n"
    );
}

#[test]
fn a_project_that_says_false_wins_over_a_setting_that_is_on() {
    let (dir, path) = project(
        "[*.md]\ntrim_trailing_whitespace = false\n",
        "a.md",
        "a  \nb",
    );
    let mut workspace = opened(&path);
    workspace.set_save_hygiene(SaveHygiene {
        trim_trailing_whitespace: true,
        insert_final_newline: true,
    });
    workspace.with_editor(|editor| editor.insert_text("x").unwrap());

    workspace.save_active().unwrap();

    assert_eq!(
        fs::read_to_string(dir.path().join("a.md")).unwrap(),
        "xa  \nb\n",
        "two spaces at the end of a Markdown line are a line break; the final newline is the setting's"
    );
}

#[test]
fn the_indent_settings_read_again_what_the_project_says() {
    let (dir, path) = project("[*]\nindent_size = 2\n", "a.txt", "x\n");
    let mut workspace = opened(&path);
    assert_eq!(indent(&workspace), IndentStyle::Spaces(2));

    fs::write(
        dir.path().join(".editorconfig"),
        "root = true\n[*]\nindent_size = 8\n",
    )
    .unwrap();
    workspace.set_indent_prefs(IndentPrefs {
        size: TabWidth::new(5).unwrap(),
        ..IndentPrefs::default()
    });

    assert_eq!(indent(&workspace), IndentStyle::Spaces(8));
    assert_eq!(tab_width(&workspace), 8);
}

#[test]
fn a_text_with_no_file_has_no_rules() {
    let workspace = Workspace::new(Editor::default());

    assert_eq!(indent(&workspace), IndentStyle::default());
}

/// What is in the file after `text` was typed into the one at `path` and saved.
fn typed_and_saved(path: &Path, text: &str) -> Vec<u8> {
    let mut workspace = opened(path);
    let id = workspace.active_document_id().unwrap();
    workspace
        .edit_document(id, |editor| editor.insert_text(text))
        .unwrap()
        .unwrap();
    workspace.save_active().unwrap();
    fs::read(path).unwrap()
}

#[test]
fn an_empty_file_gets_the_line_ending_and_encoding_of_the_project() {
    let (_dir, path) = project(
        "[*]\nend_of_line = crlf\ncharset = utf-8-bom\n",
        "a.txt",
        "",
    );

    assert_eq!(
        opened(&path).active_format_label().unwrap(),
        "UTF-8 BOM  CRLF"
    );
    let written = typed_and_saved(&path, "a");
    assert_eq!(written, b"\xEF\xBB\xBFa");
}

#[test]
fn a_file_that_does_not_exist_yet_gets_them_too_and_new_lines_end_that_way() {
    let (dir, _) = project("[*]\nend_of_line = crlf\ncharset = utf-16le\n", "a.txt", "");
    let path = dir.path().join("new.txt");
    let mut workspace = Workspace::new(Editor::default());
    workspace.open_buffer(crate::buffer::Buffer::open_or_new(&path).unwrap());

    let id = workspace.active_document_id().unwrap();
    workspace
        .edit_document(id, |editor| {
            editor.insert_text("a")?;
            editor.insert_newline()
        })
        .unwrap()
        .unwrap();
    workspace.save_active().unwrap();

    assert_eq!(fs::read(&path).unwrap(), b"\xFF\xFEa\0\r\0\n\0");
}

#[test]
fn a_file_with_text_keeps_its_own_line_ending_and_encoding() {
    let (_dir, path) = project(
        "[*]\nend_of_line = crlf\ncharset = utf-16le\n",
        "a.txt",
        "a\nb\n",
    );

    assert_eq!(opened(&path).active_format_label().unwrap(), "UTF-8  LF");
    assert_eq!(typed_and_saved(&path, "x"), b"xa\nb\n");
}

#[test]
fn an_empty_file_with_a_byte_order_mark_keeps_it() {
    let (_dir, path) = project("[*]\ncharset = utf-16be\n", "a.txt", "\u{feff}");

    assert_eq!(
        opened(&path).active_format_label().unwrap(),
        "UTF-8 BOM  LF"
    );
}

#[test]
fn latin1_is_written_as_single_bytes_and_cr_is_ignored() {
    let (_dir, path) = project("[*]\ncharset = latin1\nend_of_line = cr\n", "a.txt", "");

    assert_eq!(
        opened(&path).active_format_label().unwrap(),
        "windows-1252  LF"
    );
    assert_eq!(typed_and_saved(&path, "é"), b"\xE9");
}

#[test]
fn a_recovered_new_file_is_still_written_in_the_charset_of_the_project() {
    let (dir, _) = project("[*]\ncharset = utf-16le\n", "a.txt", "");
    let path = dir.path().join("new.txt");
    let mut workspace = Workspace::new(Editor::default());

    let item = crate::persist::recovery::Recovery::new(dir.path(), Some(&path), "a".to_owned());
    workspace.open_recovered(&item);
    workspace.save_active().unwrap();

    assert_eq!(fs::read(&path).unwrap(), b"\xFF\xFEa\0");
}

#[test]
fn an_empty_file_that_is_reloaded_keeps_the_format_of_the_project() {
    let (dir, _) = project(
        "[*]\nend_of_line = crlf\ncharset = utf-8-bom\n",
        "a.txt",
        "",
    );
    let path = dir.path().join("new.txt");
    let mut workspace = Workspace::new(Editor::default());
    workspace.open_buffer(crate::buffer::Buffer::open_or_new(&path).unwrap());

    fs::write(&path, "").unwrap();
    workspace.check_disk(std::slice::from_ref(&path));

    assert_eq!(workspace.active_format_label().unwrap(), "UTF-8 BOM  CRLF");
}
