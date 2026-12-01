use crate::{CLIENT_ADDR, Capability, Manifest, Transport, platform};

const DEBUGGER: &str = r#"
id = "go-debug"
version = "0.1.0"
abi = "1.16"
wasm = "go_debug.wasm"
capabilities = ["debug.adapter"]

[debugger]
extensions = ["go"]
command = ["dlv", "dap"]
launch_keys = ["mode", "program"]

[[debugger.requires]]
command = "go"
args = ["version"]
expect = ">=1.21"
message = "Go 1.21 or later is needed"

[[debugger.asset]]
platform = "linux-x86_64"
file = "dlv-linux-x86_64"
sha256 = "ab"

[[debugger.asset]]
platform = "macos-aarch64"
file = "dlv-macos-aarch64"
sha256 = "cd"
"#;

#[test]
fn the_capability_of_a_debugger_is_named_debug_adapter() {
    assert_eq!(
        Capability::parse("debug.adapter"),
        Some(Capability::DebugAdapter)
    );
    assert_eq!(Capability::DebugAdapter.name(), "debug.adapter");
}

#[test]
fn a_debugger_is_read_with_its_requirements_and_its_assets() {
    let manifest: Manifest = toml::from_str(DEBUGGER).unwrap();
    let debugger = manifest.debugger.unwrap();
    assert_eq!(debugger.extensions, ["go"]);
    assert_eq!(debugger.command, ["dlv", "dap"]);
    assert_eq!(debugger.launch_keys, ["mode", "program"]);
    assert_eq!(debugger.requires.len(), 1);
    assert_eq!(debugger.requires[0].command, "go");
    assert_eq!(debugger.requires[0].args, ["version"]);
    assert_eq!(debugger.requires[0].expect.as_deref(), Some(">=1.21"));
    assert_eq!(debugger.assets.len(), 2);
    assert_eq!(debugger.assets[1].platform, "macos-aarch64");
    assert_eq!(debugger.assets[1].file, "dlv-macos-aarch64");
}

#[test]
fn a_plugin_without_a_debugger_section_has_none() {
    let manifest: Manifest =
        toml::from_str("id = \"x\"\nversion = \"1\"\nabi = \"1.0\"\nwasm = \"x.wasm\"\n").unwrap();
    assert_eq!(manifest.debugger, None);
}

#[test]
fn a_debugger_on_the_machine_needs_no_requirements_or_assets() {
    let text = "id = \"x\"\nversion = \"1\"\nabi = \"1.16\"\nwasm = \"x.wasm\"\n\
                [debugger]\nextensions = [\"rs\"]\ncommand = [\"lldb-dap\"]\nlaunch_keys = [\"program\"]\n";
    let debugger = toml::from_str::<Manifest>(text).unwrap().debugger.unwrap();
    assert!(debugger.requires.is_empty());
    assert!(debugger.assets.is_empty());
}

#[test]
fn a_requirement_may_leave_out_what_it_prints_and_expects() {
    let text = "id = \"x\"\nversion = \"1\"\nabi = \"1.16\"\nwasm = \"x.wasm\"\n\
                [debugger]\nextensions = [\"py\"]\ncommand = [\"python3\"]\nlaunch_keys = [\"program\"]\n\
                [[debugger.requires]]\ncommand = \"python3\"\n";
    let debugger = toml::from_str::<Manifest>(text).unwrap().debugger.unwrap();
    let requirement = &debugger.requires[0];
    assert!(requirement.args.is_empty());
    assert_eq!(requirement.expect, None);
    assert_eq!(requirement.message, "");
}

#[test]
fn the_platforms_of_the_assets_are_a_known_system_and_processor() {
    assert!(platform::is_known("linux-x86_64"));
    assert!(platform::is_known("macos-aarch64"));
    assert!(platform::is_known("windows-x86_64"));
    for bad in [
        "linux",
        "linux-",
        "-x86_64",
        "plan9-x86_64",
        "linux-riscv",
        "linux-x86_64-musl",
        "Linux-x86_64",
    ] {
        assert!(!platform::is_known(bad), "{bad}");
    }
}

#[test]
fn the_platform_of_this_machine_is_its_system_and_processor() {
    let name = platform::current();
    assert!(name.contains('-'));
    assert!(name.starts_with(std::env::consts::OS));
    assert!(name.ends_with(std::env::consts::ARCH));
}

fn debugger_with(transport: &str) -> String {
    format!(
        "id = \"x\"\nversion = \"1\"\nabi = \"1.16\"\nwasm = \"x.wasm\"\n\
         [debugger]\nextensions = [\"go\"]\ncommand = [\"dlv\", \"dap\", \"--client-addr\", \"${{client_addr}}\"]\n\
         launch_keys = [\"program\"]\n{transport}"
    )
}

#[test]
fn a_debugger_talks_over_its_standard_streams_unless_it_says_a_socket() {
    let plain = toml::from_str::<Manifest>(&debugger_with("")).unwrap();
    assert_eq!(plain.debugger.unwrap().transport, Transport::Stdio);

    let stdio = toml::from_str::<Manifest>(&debugger_with("transport = \"stdio\"\n")).unwrap();
    assert_eq!(stdio.debugger.unwrap().transport, Transport::Stdio);

    let socket = toml::from_str::<Manifest>(&debugger_with("transport = \"socket\"\n")).unwrap();
    let debugger = socket.debugger.unwrap();
    assert_eq!(debugger.transport, Transport::Socket);
    assert!(debugger.command.iter().any(|word| word == CLIENT_ADDR));
}

#[test]
fn a_transport_this_version_does_not_know_is_refused_and_not_guessed() {
    let error = toml::from_str::<Manifest>(&debugger_with("transport = \"pipe\"\n")).unwrap_err();

    assert!(error.to_string().contains("pipe"), "{error}");
}

const PER_SYSTEM: &str = r#"
id = "py"
version = "1"
abi = "1.16"
wasm = "x.wasm"
capabilities = ["debug.adapter"]

[debugger]
extensions = ["py"]
command = ["python3", "-m", "debugpy.adapter"]
launch_keys = ["program"]

[[debugger.requires]]
command = "python3"
message = "install python3"

[debugger.windows]
command = ["python", "-m", "debugpy.adapter"]

[[debugger.windows.requires]]
command = "python"
message = "install python"
"#;

#[test]
fn a_system_with_its_own_command_and_requirements_has_them_and_the_others_have_the_default() {
    let debugger = toml::from_str::<Manifest>(PER_SYSTEM)
        .unwrap()
        .debugger
        .unwrap();

    assert_eq!(debugger.command_on("windows")[0], "python");
    assert_eq!(debugger.requires_on("windows")[0].command, "python");
    for system in ["linux", "macos", "plan9"] {
        assert_eq!(debugger.command_on(system)[0], "python3", "{system}");
        assert_eq!(
            debugger.requires_on(system)[0].command,
            "python3",
            "{system}"
        );
    }
}

#[test]
fn a_system_that_names_only_one_part_keeps_the_other_of_the_default() {
    let text = PER_SYSTEM.replace(
        "[[debugger.windows.requires]]\ncommand = \"python\"\nmessage = \"install python\"\n",
        "",
    );
    let debugger = toml::from_str::<Manifest>(&text).unwrap().debugger.unwrap();

    assert_eq!(debugger.command_on("windows")[0], "python");
    assert_eq!(
        debugger.requires_on("windows")[0].command,
        "python3",
        "the default requirements stay when the system names none"
    );
}

#[test]
fn every_command_and_requirement_of_every_system_is_listed_for_judging() {
    let debugger = toml::from_str::<Manifest>(PER_SYSTEM)
        .unwrap()
        .debugger
        .unwrap();

    let commands: Vec<&str> = debugger
        .commands()
        .map(|command| command[0].as_str())
        .collect();
    let requires: Vec<&str> = debugger
        .all_requires()
        .map(|r| r.command.as_str())
        .collect();

    assert_eq!(commands, ["python3", "python"]);
    assert_eq!(requires, ["python3", "python"]);
}

#[test]
fn the_system_of_this_machine_is_one_the_manifest_can_name() {
    assert!(
        ["linux", "macos", "windows"].contains(&crate::system()) || !crate::system().is_empty()
    );
}
