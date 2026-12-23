use std::path::Path;

use crate::components::workspace::tab_names::distinguishing_tails;

fn tails(paths: &[Option<&str>]) -> Vec<Option<String>> {
    let paths: Vec<Option<&Path>> = paths.iter().map(|path| path.map(Path::new)).collect();
    distinguishing_tails(&paths)
}

#[test]
fn names_that_differ_need_nothing() {
    assert_eq!(tails(&[Some("/p/a.rs"), Some("/p/b.rs")]), [None, None]);
}

#[test]
fn the_same_name_in_two_folders_gets_the_parent_folder() {
    assert_eq!(
        tails(&[
            Some("/p/foo/mod.rs"),
            Some("/p/bar/mod.rs"),
            Some("/p/x.rs")
        ]),
        [
            Some("foo/mod.rs".to_owned()),
            Some("bar/mod.rs".to_owned()),
            None
        ]
    );
}

#[test]
fn only_as_many_folders_as_it_takes() {
    assert_eq!(
        tails(&[
            Some("/p/a/x/mod.rs"),
            Some("/p/b/x/mod.rs"),
            Some("/p/c/mod.rs")
        ]),
        [
            Some("a/x/mod.rs".to_owned()),
            Some("b/x/mod.rs".to_owned()),
            Some("c/mod.rs".to_owned())
        ]
    );
}

#[test]
fn two_tabs_of_one_file_are_one_file() {
    assert_eq!(
        tails(&[Some("/p/foo/mod.rs"), Some("/p/foo/mod.rs")]),
        [None, None]
    );
}

#[test]
fn a_tab_without_a_path_is_left_alone() {
    assert_eq!(
        tails(&[None, Some("/p/mod.rs"), Some("/q/mod.rs")]),
        [
            None,
            Some("p/mod.rs".to_owned()),
            Some("q/mod.rs".to_owned())
        ]
    );
}
