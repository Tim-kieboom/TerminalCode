use crate::editorconfig::glob::Glob;

fn matches(pattern: &str, path: &str) -> bool {
    Glob::new(pattern)
        .unwrap_or_else(|| panic!("{pattern} is a glob"))
        .matches(path)
}

#[test]
fn a_glob_without_a_slash_matches_the_name_in_any_folder() {
    assert!(matches("*.rs", "main.rs"));
    assert!(matches("*.rs", "src/deep/main.rs"));
    assert!(!matches("*.rs", "main.rs.bak"));
    assert!(matches("Makefile", "sub/Makefile"));
}

#[test]
fn a_glob_with_a_slash_is_matched_from_the_folder_of_the_file() {
    assert!(matches("src/*.rs", "src/main.rs"));
    assert!(!matches("src/*.rs", "src/deep/main.rs"));
    assert!(!matches("src/*.rs", "other/src/main.rs"));
    assert!(
        matches("/src/*.rs", "src/main.rs"),
        "a leading slash only says so"
    );
}

#[test]
fn a_double_star_crosses_folders_and_a_single_one_does_not() {
    assert!(matches("src/**.rs", "src/a/b/main.rs"));
    assert!(matches("**.rs", "a/b/main.rs"));
    assert!(matches("a/**/b.txt", "a/x/y/b.txt"));
    assert!(!matches("a/*/b.txt", "a/x/y/b.txt"));
}

#[test]
fn a_question_mark_is_one_character_but_not_a_slash() {
    assert!(matches("?.c", "a.c"));
    assert!(!matches("?.c", "ab.c"));
    assert!(!matches("a?b", "a/b"));
}

#[test]
fn a_set_names_characters_and_an_exclamation_mark_turns_it_around() {
    assert!(matches("[ab].c", "a.c"));
    assert!(!matches("[ab].c", "c.c"));
    assert!(matches("[!ab].c", "c.c"));
    assert!(!matches("[!ab].c", "a.c"));
    assert!(matches("[a-c].c", "b.c"));
    assert!(
        matches("a[.c", "a[.c"),
        "a set that is never closed is text"
    );
}

#[test]
fn braces_list_words_and_may_nest() {
    assert!(matches("*.{py,js}", "x.js"));
    assert!(matches("*.{py,js}", "x.py"));
    assert!(!matches("*.{py,js}", "x.rs"));
    assert!(matches("a{b,c{d,e}}f", "acef"));
    assert!(matches("{a,b}", "a"));
}

#[test]
fn braces_with_one_word_are_text() {
    assert!(matches("{single}", "{single}"));
    assert!(!matches("{single}", "single"));
    assert!(matches("a{b", "a{b"), "an unclosed brace is text");
}

#[test]
fn braces_with_a_range_of_numbers_match_those_numbers() {
    assert!(matches("file{1..3}.txt", "file2.txt"));
    assert!(!matches("file{1..3}.txt", "file4.txt"));
    assert!(matches("{-2..0}", "-1"));
    assert!(matches("{3..1}", "2"), "the range may be written backwards");
}

#[test]
fn a_backslash_makes_the_next_character_text() {
    assert!(matches("a\\*b", "a*b"));
    assert!(!matches("a\\*b", "axb"));
}

#[test]
fn what_a_regular_expression_means_is_text_in_a_glob() {
    assert!(matches("a.b", "a.b"));
    assert!(!matches("a.b", "axb"));
    assert!(matches("a+b(c)", "a+b(c)"));
}
