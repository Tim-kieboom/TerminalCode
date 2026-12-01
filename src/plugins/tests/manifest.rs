use std::fs;
use std::path::Path;

use trcode_plugin_api::{Abi, AbiError, Capability, RunPattern};

use crate::plugins::manifest::{Host, Installed, MANIFEST_FILE, ManifestError, read, scan};

const HOST: Host<'static> = Host {
    abi: Abi::new(1, 2),
    version: "0.7.1",
};

fn manifest_text(extra: &str) -> String {
    format!(
        "id = \"viewer\"\nname = \"Viewer\"\nversion = \"0.1.0\"\nabi = \"1.2\"\nwasm = \"viewer.wasm\"\n{extra}"
    )
}

/// A plugin folder called `folder` with `text` as its manifest and a module.
fn plugin(root: &Path, folder: &str, text: &str) -> std::path::PathBuf {
    let dir = root.join(folder);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(MANIFEST_FILE), text).unwrap();
    fs::write(dir.join("viewer.wasm"), b"\0asm").unwrap();
    dir
}

fn read_text(text: &str) -> Result<Installed, ManifestError> {
    let root = tempfile::tempdir().unwrap();
    let dir = plugin(root.path(), "viewer", text);
    read(&dir, HOST)
}

#[test]
fn a_good_manifest_is_read_with_its_capabilities_in_a_fixed_order() {
    let installed = read_text(&manifest_text(
        "capabilities = [\"git.write\", \"git.read\", \"git.write\"]\n[[action]]\nid = \"stage\"\ntitle = \"Stage\"\nkeys = \"s\"\n",
    ))
    .unwrap();

    assert_eq!(installed.id(), "viewer");
    assert_eq!(
        installed.capabilities,
        vec![Capability::GitRead, Capability::GitWrite],
        "each once, always in the same order"
    );
    assert_eq!(installed.manifest.actions.len(), 1);
}

#[test]
fn a_plugin_that_asks_for_nothing_asks_for_no_capability() {
    assert!(
        read_text(&manifest_text(""))
            .unwrap()
            .capabilities
            .is_empty()
    );
}

#[test]
fn the_module_is_read_from_the_plugins_folder() {
    let root = tempfile::tempdir().unwrap();
    let dir = plugin(root.path(), "viewer", &manifest_text(""));
    let installed = read(&dir, HOST).unwrap();

    assert_eq!(installed.module().unwrap(), b"\0asm");
}

#[test]
fn a_missing_module_is_told() {
    let root = tempfile::tempdir().unwrap();
    let dir = plugin(root.path(), "viewer", &manifest_text(""));
    fs::remove_file(dir.join("viewer.wasm")).unwrap();
    let installed = read(&dir, HOST).unwrap();

    assert!(matches!(
        installed.module(),
        Err(ManifestError::ModuleUnreadable(_))
    ));
}

#[test]
fn a_manifest_that_is_not_toml_or_lacks_a_part_is_invalid() {
    for text in ["", "id = ", "id = \"viewer\"\n", "not toml at all"] {
        assert!(
            matches!(read_text(text), Err(ManifestError::Invalid(_))),
            "{text:?}"
        );
    }
}

#[test]
fn a_manifest_that_cannot_be_read_is_told() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("viewer");
    fs::create_dir_all(&dir).unwrap();

    assert!(matches!(
        read(&dir, HOST),
        Err(ManifestError::Unreadable(_))
    ));
}

#[test]
fn an_id_that_is_not_the_name_of_the_folder_is_refused() {
    let root = tempfile::tempdir().unwrap();
    let dir = plugin(root.path(), "other-name", &manifest_text(""));

    assert_eq!(
        read(&dir, HOST),
        Err(ManifestError::IdIsNotTheFolder {
            id: "viewer".into(),
            folder: "other-name".into()
        })
    );
}

#[test]
fn an_id_that_would_confuse_a_name_is_refused() {
    for id in [
        "",
        "Has Capitals",
        "a:b",
        "a.b",
        "a/b",
        "-start",
        "ünï",
        "a b",
    ] {
        let root = tempfile::tempdir().unwrap();
        let text = manifest_text("").replace("id = \"viewer\"", &format!("id = \"{id}\""));
        let dir = plugin(root.path(), "viewer", &text);
        assert_eq!(
            read(&dir, HOST),
            Err(ManifestError::BadId(id.to_owned())),
            "{id:?}"
        );
    }
}

#[test]
fn a_module_path_that_leaves_the_folder_is_refused() {
    for path in ["../x.wasm", "/etc/passwd", "a/../../x.wasm"] {
        let text = manifest_text("").replace("viewer.wasm", path);
        assert_eq!(
            read_text(&text),
            Err(ManifestError::BadModulePath(path.to_owned())),
            "{path:?}"
        );
    }
}

#[test]
fn a_module_in_a_folder_of_the_plugin_is_fine() {
    let text = manifest_text("").replace("viewer.wasm", "bin/viewer.wasm");

    assert!(read_text(&text).is_ok());
}

#[test]
fn a_later_plugin_api_is_refused_with_what_to_do() {
    let text = manifest_text("").replace("abi = \"1.2\"", "abi = \"2.0\"");

    let error = read_text(&text).unwrap_err();

    assert!(matches!(error, ManifestError::Abi(AbiError::TooNew { .. })));
    assert!(error.to_string().contains("update TerminalCode"), "{error}");
}

#[test]
fn an_earlier_major_plugin_api_is_refused_and_an_earlier_minor_is_fine() {
    let old = Host {
        abi: Abi::new(2, 0),
        version: "0.7.1",
    };
    let root = tempfile::tempdir().unwrap();
    let dir = plugin(root.path(), "viewer", &manifest_text(""));
    assert!(matches!(
        read(&dir, old),
        Err(ManifestError::Abi(AbiError::TooOld { .. }))
    ));

    let text = manifest_text("").replace("abi = \"1.2\"", "abi = \"1.0\"");
    assert!(read_text(&text).is_ok());
}

#[test]
fn a_version_of_the_plugin_api_that_does_not_read_is_refused() {
    let text = manifest_text("").replace("abi = \"1.2\"", "abi = \"one\"");

    assert!(matches!(
        read_text(&text),
        Err(ManifestError::Abi(AbiError::Unreadable(_)))
    ));
}

#[test]
fn a_plugin_that_needs_a_newer_editor_is_refused_naming_both() {
    let error = read_text(&manifest_text("requires = \"0.8.0\"\n")).unwrap_err();

    assert_eq!(
        error,
        ManifestError::NeedsNewerEditor {
            required: "0.8.0".into(),
            have: "0.7.1".into()
        }
    );
}

#[test]
fn the_editor_version_a_plugin_needs_is_compared_as_numbers() {
    for (requires, fine) in [
        ("0.7.1", true),
        ("0.7.0", true),
        ("0.7", true),
        ("0", true),
        ("0.7.2", false),
        ("0.10.0", false),
        ("1", false),
    ] {
        let result = read_text(&manifest_text(&format!("requires = \"{requires}\"\n")));
        assert_eq!(result.is_ok(), fine, "{requires}");
    }
}

#[test]
fn a_requirement_that_is_not_a_version_is_invalid() {
    for requires in ["", "latest", "0.7.x", "1.2.3.4", ">=0.7"] {
        let result = read_text(&manifest_text(&format!("requires = \"{requires}\"\n")));
        assert!(
            matches!(result, Err(ManifestError::Invalid(_))),
            "{requires:?}: {result:?}"
        );
    }
}

#[test]
fn a_capability_this_version_does_not_have_is_refused_naming_it() {
    let error = read_text(&manifest_text(
        "capabilities = [\"git.read\", \"net.fetch\"]\n",
    ))
    .unwrap_err();

    assert_eq!(error, ManifestError::UnknownCapability("net.fetch".into()));
}

#[test]
fn actions_must_have_distinct_ids_without_a_colon() {
    let two = "[[action]]\nid = \"a\"\n[[action]]\nid = \"a\"\n";
    assert_eq!(
        read_text(&manifest_text(two)),
        Err(ManifestError::DuplicateAction("a".into()))
    );
    let colon = "[[action]]\nid = \"a:b\"\n";
    assert_eq!(
        read_text(&manifest_text(colon)),
        Err(ManifestError::BadActionId("a:b".into()))
    );
    let empty = "[[action]]\nid = \"\"\n";
    assert_eq!(
        read_text(&manifest_text(empty)),
        Err(ManifestError::BadActionId(String::new()))
    );
}

#[test]
fn scanning_lists_every_folder_with_a_manifest_good_or_not_in_order() {
    let root = tempfile::tempdir().unwrap();
    plugin(root.path(), "viewer", &manifest_text(""));
    plugin(root.path(), "broken", "nonsense");
    fs::create_dir_all(root.path().join("no-manifest")).unwrap();
    fs::write(root.path().join("a-file.txt"), "x").unwrap();
    let mut late = manifest_text("").replace("viewer", "zeta");
    late = late.replace("zeta.wasm", "viewer.wasm");
    plugin(root.path(), "zeta", &late);

    let found = scan(root.path(), HOST);

    let names: Vec<_> = found
        .iter()
        .map(|found| match found {
            Ok(installed) => (installed.id().to_owned(), true),
            Err((folder, _)) => (folder.clone(), false),
        })
        .collect();
    assert_eq!(
        names,
        vec![
            ("broken".to_owned(), false),
            ("viewer".to_owned(), true),
            ("zeta".to_owned(), true)
        ]
    );
}

#[test]
fn a_plugins_folder_that_is_not_there_has_no_plugins() {
    let root = tempfile::tempdir().unwrap();

    assert!(scan(&root.path().join("nothing"), HOST).is_empty());
}

#[test]
fn this_editor_is_what_it_says_it_is() {
    assert_eq!(Host::THIS.abi, Abi::CURRENT);
    assert_eq!(Host::THIS.version, env!("CARGO_PKG_VERSION"));
}

// --- process.run: the commands a plugin lists ---

#[test]
fn the_commands_of_a_plugin_that_runs_commands_are_read_as_patterns() {
    let installed = read_text(&manifest_text(
        "capabilities = [\"process.run\"]\nrun = [\"cargo nextest *\", \"git status\"]\n",
    ))
    .unwrap();

    assert_eq!(installed.capabilities, vec![Capability::ProcessRun]);
    let shown: Vec<&str> = installed.run.iter().map(RunPattern::as_str).collect();
    assert_eq!(shown, vec!["cargo nextest *", "git status"]);
}

#[test]
fn a_plugin_that_asks_to_run_commands_must_list_them() {
    let error = read_text(&manifest_text("capabilities = [\"process.run\"]\n")).unwrap_err();

    assert_eq!(error, ManifestError::RunWithoutCommands);
}

#[test]
fn a_plugin_that_lists_commands_must_ask_for_the_capability() {
    let error = read_text(&manifest_text("run = [\"cargo nextest *\"]\n")).unwrap_err();

    assert_eq!(error, ManifestError::CommandsWithoutCapability);
}

#[test]
fn a_command_that_is_not_a_pattern_names_itself_and_says_why() {
    let error = read_text(&manifest_text(
        "capabilities = [\"process.run\"]\nrun = [\"cargo nextest *\", \"/bin/sh -c *\"]\n",
    ))
    .unwrap_err();

    match error {
        ManifestError::BadRunPattern { pattern, reason } => {
            assert_eq!(pattern, "/bin/sh -c *");
            assert!(reason.contains("not a program name"), "{reason}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_plugin_without_commands_has_none() {
    assert!(read_text(&manifest_text("")).unwrap().run.is_empty());
}

// --- plugins that are a language (plugin API 1.12) ---

const LANGUAGE: &str = r#"id = "viewer"
name = "Sol"
version = "0.0.1"
abi = "1.2"

[language]
name = "Sol"
grammar = "viewer.wasm"
extensions = ["sol", "solc"]
comment = "//"
highlights = "(keyword) @keyword"
"#;

#[test]
fn a_language_has_no_module_of_its_own_no_pane_and_its_grammar_is_its_file() {
    let root = tempfile::tempdir().unwrap();
    let dir = plugin(root.path(), "viewer", LANGUAGE);
    let installed = read(&dir, HOST).unwrap();

    assert_eq!(installed.manifest.module_file(), "viewer.wasm");
    assert!(!installed.manifest.view, "there is no pane to place");
    assert!(installed.capabilities.is_empty());
    assert_eq!(
        installed.module().unwrap(),
        b"\0asm",
        "the grammar is what is read"
    );
}

#[test]
fn a_manifest_with_neither_a_module_nor_a_language_is_nothing() {
    let text = "id = \"viewer\"\nversion = \"0.1.0\"\nabi = \"1.2\"\n";

    assert_eq!(read_text(text), Err(ManifestError::NothingInIt));
}

#[test]
fn a_manifest_with_a_module_and_a_language_is_refused_for_now() {
    let text = format!("{LANGUAGE}\n").replace("version", "wasm = \"viewer.wasm\"\nversion");

    assert_eq!(read_text(&text), Err(ManifestError::LanguageAndModule));
}

#[test]
fn a_language_that_cannot_work_is_refused_with_why() {
    let bad = |from: &str, to: &str| {
        let text = LANGUAGE.replace(from, to);
        match read_text(&text) {
            Err(ManifestError::BadLanguage(reason)) => reason,
            other => panic!("{other:?} for {to}"),
        }
    };

    assert!(bad("name = \"Sol\"\ngrammar", "name = \"\"\ngrammar").contains("no name"));
    assert!(bad("grammar = \"viewer.wasm\"", "grammar = \"g.so\"").contains(".wasm"));
    assert!(bad("extensions = [\"sol\", \"solc\"]", "extensions = []").contains("no extensions"));
    assert!(bad("highlights = \"(keyword) @keyword\"", "highlights = \"  \"").contains("query"));
    assert!(bad("comment = \"//\"", "comment = \"\"").contains("comment"));
    assert!(
        bad(
            "name = \"Sol\"\ngrammar",
            "name = \"Sol\"\ngrammar_name = \"a-b\"\ngrammar"
        )
        .contains("grammar name")
    );
    assert_eq!(
        read_text(&LANGUAGE.replace("[\"sol\", \"solc\"]", "[\".sol\"]")),
        Err(ManifestError::BadFileType(".sol".to_owned()))
    );
    assert_eq!(
        read_text(&LANGUAGE.replace("\"viewer.wasm\"", "\"../x.wasm\"")),
        Err(ManifestError::BadModulePath("../x.wasm".to_owned()))
    );
}

// --- a debugger (plugin API 1.16) ---

const SUM: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// A manifest of a debugger, with `debugger` after the `[debugger]` header.
fn debugger_text(debugger: &str) -> String {
    manifest_text(&format!(
        "capabilities = [\"debug.adapter\"]\n[debugger]\nextensions = [\"go\"]\ncommand = [\"dlv\", \"dap\"]\nlaunch_keys = [\"mode\", \"program\"]\n{debugger}"
    ))
}

fn bad_debugger(debugger: &str) -> String {
    match read_text(&debugger_text(debugger)).unwrap_err() {
        ManifestError::BadDebugger(reason) => reason,
        other => panic!("{other}"),
    }
}

#[test]
fn a_debugger_is_read_and_asks_for_its_capability() {
    let found = read_text(&debugger_text("")).unwrap();
    assert_eq!(found.capabilities, [Capability::DebugAdapter]);
    let debugger = found.manifest.debugger.unwrap();
    assert_eq!(debugger.command, ["dlv", "dap"]);
}

#[test]
fn a_debugger_with_requirements_and_assets_is_good() {
    let text = debugger_text(&format!(
        "[[debugger.requires]]\ncommand = \"go\"\nargs = [\"version\"]\nexpect = \">=1.21\"\nmessage = \"Go\"\n\
         [[debugger.asset]]\nplatform = \"linux-x86_64\"\nfile = \"dlv-linux\"\nsha256 = \"{SUM}\"\n\
         [[debugger.asset]]\nplatform = \"macos-aarch64\"\nfile = \"dlv-mac\"\nsha256 = \"{SUM}\"\n"
    ));
    let debugger = read_text(&text).unwrap().manifest.debugger.unwrap();
    assert_eq!(debugger.requires.len(), 1);
    assert_eq!(debugger.assets.len(), 2);
}

#[test]
fn a_debugger_section_without_the_capability_is_refused() {
    let text = manifest_text(
        "[debugger]\nextensions = [\"go\"]\ncommand = [\"dlv\"]\nlaunch_keys = [\"program\"]\n",
    );
    assert_eq!(
        read_text(&text).unwrap_err(),
        ManifestError::DebuggerWithoutCapability
    );
}

#[test]
fn the_capability_without_a_debugger_section_is_refused() {
    let text = manifest_text("capabilities = [\"debug.adapter\"]\n");
    assert_eq!(
        read_text(&text).unwrap_err(),
        ManifestError::DebuggerWithoutDescription
    );
}

#[test]
fn a_debugger_needs_a_module() {
    let text = "id = \"viewer\"\nversion = \"0.1.0\"\nabi = \"1.2\"\ncapabilities = [\"debug.adapter\"]\n\
                [language]\nname = \"X\"\ngrammar = \"x.wasm\"\nextensions = [\"x\"]\nhighlights = \"(a) @b\"\n\
                [debugger]\nextensions = [\"x\"]\ncommand = [\"d\"]\nlaunch_keys = [\"program\"]\n";
    assert_eq!(
        read_text(text).unwrap_err(),
        ManifestError::DebuggerWithoutModule
    );
}

#[test]
fn a_debugger_that_names_no_file_has_nothing_to_debug() {
    let text = manifest_text(
        "capabilities = [\"debug.adapter\"]\n[debugger]\nextensions = []\ncommand = [\"dlv\"]\nlaunch_keys = [\"program\"]\n",
    );
    match read_text(&text).unwrap_err() {
        ManifestError::BadDebugger(reason) => assert!(reason.contains("no extensions")),
        other => panic!("{other}"),
    }
}

#[test]
fn the_adapter_is_a_name_and_never_a_path() {
    for program in ["/bin/sh", "../dlv", "bin/dlv", "C:\\\\dlv", ".hidden", ""] {
        let text = manifest_text(&format!(
            "capabilities = [\"debug.adapter\"]\n[debugger]\nextensions = [\"go\"]\ncommand = [{program:?}]\nlaunch_keys = [\"program\"]\n"
        ));
        assert!(
            matches!(read_text(&text), Err(ManifestError::BadDebugger(_))),
            "{program}"
        );
    }
    let text = manifest_text(
        "capabilities = [\"debug.adapter\"]\n[debugger]\nextensions = [\"go\"]\ncommand = []\nlaunch_keys = [\"program\"]\n",
    );
    assert!(bad_empty(&text).contains("`command` is empty"));
}

fn bad_empty(text: &str) -> String {
    match read_text(text).unwrap_err() {
        ManifestError::BadDebugger(reason) => reason,
        other => panic!("{other}"),
    }
}

#[test]
fn a_debugger_that_keeps_no_launch_key_could_give_no_settings() {
    let text = manifest_text(
        "capabilities = [\"debug.adapter\"]\n[debugger]\nextensions = [\"go\"]\ncommand = [\"dlv\"]\nlaunch_keys = []\n",
    );
    assert!(bad_empty(&text).contains("`launch_keys` is empty"));
}

#[test]
fn a_launch_key_is_a_plain_name_once() {
    for key in ["a.b", "a b", "", "$x"] {
        let text = manifest_text(&format!(
            "capabilities = [\"debug.adapter\"]\n[debugger]\nextensions = [\"go\"]\ncommand = [\"dlv\"]\nlaunch_keys = [{key:?}]\n"
        ));
        assert!(
            matches!(read_text(&text), Err(ManifestError::BadDebugger(_))),
            "{key}"
        );
    }
    let text = manifest_text(
        "capabilities = [\"debug.adapter\"]\n[debugger]\nextensions = [\"go\"]\ncommand = [\"dlv\"]\nlaunch_keys = [\"program\", \"program\"]\n",
    );
    assert!(bad_empty(&text).contains("twice"));
}

#[test]
fn a_requirement_is_a_program_name_and_a_version_that_reads() {
    let reason = bad_debugger("[[debugger.requires]]\ncommand = \"/usr/bin/python3\"\n");
    assert!(reason.contains("not a program name"), "{reason}");
    for expect in ["3.8", "<3", ">=", ">=a.b", ">=1.2.3.4", ""] {
        let reason = bad_debugger(&format!(
            "[[debugger.requires]]\ncommand = \"python3\"\nexpect = {expect:?}\n"
        ));
        assert!(
            reason.contains("is not a version to expect"),
            "{expect}: {reason}"
        );
    }
    assert!(
        read_text(&debugger_text(
            "[[debugger.requires]]\ncommand = \"python3\"\n"
        ))
        .is_ok()
    );
}

#[test]
fn the_version_to_expect_is_read_with_the_parts_that_are_left_out_as_zero() {
    use crate::plugins::manifest::expected_version;
    assert_eq!(expected_version(">=3.8"), Ok([3, 8, 0]));
    assert_eq!(expected_version(">= 1.21.4"), Ok([1, 21, 4]));
    assert_eq!(expected_version(">=2"), Ok([2, 0, 0]));
}

#[test]
fn an_asset_has_a_known_platform_a_plain_file_and_a_real_hash_and_is_there_once() {
    let asset = |platform: &str, file: &str, sum: &str| {
        format!("[[debugger.asset]]\nplatform = {platform:?}\nfile = {file:?}\nsha256 = {sum:?}\n")
    };
    assert!(bad_debugger(&asset("linux", "dlv", SUM)).contains("not a platform"));
    assert!(bad_debugger(&asset("beos-x86_64", "dlv", SUM)).contains("not a platform"));
    assert!(bad_debugger(&asset("linux-x86_64", "../dlv", SUM)).contains("not a file"));
    assert!(bad_debugger(&asset("linux-x86_64", "dlv", "abc")).contains("64 digits"));
    assert!(bad_debugger(&asset("linux-x86_64", "dlv", &SUM.to_uppercase())).contains("64 digits"));
    let twice = format!(
        "{}{}",
        asset("linux-x86_64", "a", SUM),
        asset("linux-x86_64", "b", SUM)
    );
    assert!(bad_debugger(&twice).contains("two assets"));
}

fn socket_debugger(command: &str, transport: &str) -> String {
    manifest_text(&format!(
        "capabilities = [\"debug.adapter\"]\n[debugger]\nextensions = [\"go\"]\ncommand = {command}\n{transport}launch_keys = [\"program\"]\n"
    ))
}

#[test]
fn a_debugger_that_connects_over_a_socket_has_the_address_in_its_command() {
    let text = socket_debugger(
        "[\"dlv\", \"dap\", \"--client-addr\", \"${client_addr}\"]",
        "transport = \"socket\"\n",
    );

    let debugger = read_text(&text).unwrap().manifest.debugger.unwrap();

    assert_eq!(debugger.transport, crate::plugin_api::Transport::Socket);
}

#[test]
fn the_address_may_be_part_of_an_argument() {
    let text = socket_debugger(
        "[\"dlv\", \"dap\", \"--client-addr=${client_addr}\"]",
        "transport = \"socket\"\n",
    );

    assert!(read_text(&text).is_ok());
}

#[test]
fn a_socket_debugger_without_the_address_or_with_it_twice_or_as_the_program_is_refused() {
    for (command, expect) in [
        ("[\"dlv\", \"dap\"]", "needs `${client_addr}`"),
        (
            "[\"dlv\", \"${client_addr}\", \"${client_addr}\"]",
            "more than once",
        ),
        ("[\"${client_addr}\"]", "needs `${client_addr}`"),
    ] {
        let text = socket_debugger(command, "transport = \"socket\"\n");
        let reason = bad_empty(&text);
        assert!(reason.contains(expect), "{command}: {reason}");
    }
}

#[test]
fn the_address_in_the_command_of_a_stdio_debugger_would_be_passed_as_it_is_and_is_refused() {
    let text = socket_debugger("[\"dlv\", \"dap\", \"${client_addr}\"]", "");

    let reason = bad_empty(&text);

    assert!(
        reason.contains("talks over its standard streams"),
        "{reason}"
    );
}

#[test]
fn a_command_of_a_system_is_judged_like_the_command_and_is_named_in_the_reason() {
    for (command, expect) in [
        ("[\"/usr/bin/python\"]", "not a program name"),
        ("[]", "is empty"),
        ("[\"python\", \"\"]", "has an empty word"),
        (
            "[\"python\", \"${client_addr}\"]",
            "talks over its standard streams",
        ),
    ] {
        let text = manifest_text(&format!(
            "capabilities = [\"debug.adapter\"]\n[debugger]\nextensions = [\"py\"]\ncommand = [\"python3\"]\nlaunch_keys = [\"program\"]\n[debugger.windows]\ncommand = {command}\n"
        ));

        let reason = bad_empty(&text);

        assert!(
            reason.contains("`[debugger.windows]` `command`"),
            "{command}: {reason}"
        );
        assert!(reason.contains(expect), "{command}: {reason}");
    }
}

#[test]
fn a_socket_debugger_needs_the_address_in_the_command_of_every_system_too() {
    let text = manifest_text(
        "capabilities = [\"debug.adapter\"]\n[debugger]\nextensions = [\"go\"]\ntransport = \"socket\"\ncommand = [\"dlv\", \"${client_addr}\"]\nlaunch_keys = [\"mode\"]\n[debugger.windows]\ncommand = [\"dlv.exe\", \"dap\"]\n",
    );

    let reason = bad_empty(&text);

    assert!(
        reason.contains("`[debugger.windows]` `command`")
            && reason.contains("needs `${client_addr}`"),
        "{reason}"
    );
}

#[test]
fn the_requirements_of_a_system_are_judged_like_the_others() {
    let text = manifest_text(
        "capabilities = [\"debug.adapter\"]\n[debugger]\nextensions = [\"py\"]\ncommand = [\"python3\"]\nlaunch_keys = [\"program\"]\n[[debugger.windows.requires]]\ncommand = \"C:\\\\python.exe\"\n",
    );

    assert!(bad_empty(&text).contains("not a program name"));
}

#[test]
fn a_debugger_with_a_command_for_windows_is_good() {
    let text = manifest_text(
        "capabilities = [\"debug.adapter\"]\n[debugger]\nextensions = [\"py\"]\ncommand = [\"python3\"]\nlaunch_keys = [\"program\"]\n[debugger.windows]\ncommand = [\"python\"]\n",
    );

    assert!(read_text(&text).is_ok());
}
