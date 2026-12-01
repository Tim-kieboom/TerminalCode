use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use super::{
    StepOutcome, TabSink, adapter_command, adapter_command_on, default_adapter, outcome_of,
    override_adapter,
};
use crate::event::Event;
use crate::plugins::BuildCommand;
use crate::plugins::exec::{self, Control, Spec};
use crate::plugins::index::Entry;
use crate::plugins::install::{ADAPTER_DIR, MARKER_FILE, Marker, hex};
use crate::plugins::manifest::{Host, Installed, read};
use crate::pty::Session;

fn manifest(debugger: &str) -> String {
    format!(
        "id = \"go-debug\"\nversion = \"0.1.0\"\nabi = \"1.16\"\nwasm = \"go.wasm\"\ncapabilities = [\"debug.adapter\"]\n\
         [debugger]\nextensions = [\"go\"]\ncommand = [\"dlv\", \"dap\"]\nlaunch_keys = [\"program\"]\n{debugger}"
    )
}

fn asset(sum: &str) -> String {
    let here = crate::plugin_api::platform::current();
    format!("[[debugger.asset]]\nplatform = \"{here}\"\nfile = \"dlv-here\"\nsha256 = \"{sum}\"\n")
}

fn entry() -> Entry {
    Entry {
        id: "go-debug".into(),
        name: "Go".into(),
        description: String::new(),
        version: "0.1.0".into(),
        manifest: "http://x/manifest.toml".into(),
        module: "http://x/go.wasm".into(),
        sha256: "0".repeat(64),
        abi: "1.16".into(),
        requires: None,
        tags: Vec::new(),
        readme: None,
        source: None,
    }
}

/// A plugin folder named `go-debug` in `root`: with the program `installed` in `adapter/` as the
/// installer would put it, and a marker that says it has the hash of `marked`.
fn plugin(
    root: &Path,
    debugger: &str,
    installed: Option<&[u8]>,
    marked: Option<&[u8]>,
) -> Installed {
    let dir = root.join("go-debug");
    fs::create_dir_all(dir.join(ADAPTER_DIR)).unwrap();
    fs::write(dir.join("manifest.toml"), manifest(debugger)).unwrap();
    fs::write(dir.join("go.wasm"), b"\0asm").unwrap();
    if let Some(bytes) = installed {
        fs::write(dir.join(ADAPTER_DIR).join("dlv"), bytes).unwrap();
    }
    if let Some(bytes) = marked {
        let marker = Marker {
            entry: entry(),
            sha256: "0".repeat(64),
            adapter_sha256: Some(hex(&Sha256::digest(bytes))),
        };
        fs::write(
            dir.join(MARKER_FILE),
            serde_json::to_string(&marker).unwrap(),
        )
        .unwrap();
    }
    read(&dir, Host::THIS).unwrap()
}

#[test]
fn an_adapter_that_is_expected_on_the_machine_is_started_by_its_name() {
    let root = tempfile::tempdir().unwrap();

    let found = adapter_command(&plugin(root.path(), "", None, None)).unwrap();

    assert_eq!(found, ("dlv".to_owned(), vec!["dap".to_owned()]));
}

#[test]
fn an_adapter_that_was_downloaded_is_started_by_its_place_in_the_plugins_folder() {
    let root = tempfile::tempdir().unwrap();
    let program = b"adapter";
    let installed = plugin(
        root.path(),
        &asset(&"0".repeat(64)),
        Some(program),
        Some(program),
    );

    let (path, args) = adapter_command(&installed).unwrap();

    assert_eq!(
        Path::new(&path),
        root.path().join("go-debug").join(ADAPTER_DIR).join("dlv")
    );
    assert_eq!(args, ["dap"]);
}

#[test]
fn an_adapter_that_was_replaced_after_the_install_is_not_run() {
    let root = tempfile::tempdir().unwrap();
    let installed = plugin(
        root.path(),
        &asset(&"0".repeat(64)),
        Some(b"swapped for something else"),
        Some(b"adapter"),
    );

    let why = adapter_command(&installed).unwrap_err();

    assert!(why.contains("is not the file that was installed"), "{why}");
}

#[test]
fn an_adapter_nobody_installed_is_not_run_whatever_is_in_the_folder() {
    let root = tempfile::tempdir().unwrap();
    let installed = plugin(root.path(), &asset(&"0".repeat(64)), Some(b"adapter"), None);

    let why = adapter_command(&installed).unwrap_err();

    assert!(why.contains("not installed by the plugin manager"), "{why}");
}

#[test]
fn an_adapter_that_is_gone_from_the_folder_says_so() {
    let root = tempfile::tempdir().unwrap();
    let installed = plugin(root.path(), &asset(&"0".repeat(64)), None, Some(b"adapter"));

    let why = adapter_command(&installed).unwrap_err();

    assert!(why.contains("cannot be read"), "{why}");
}

// --- the build ---

fn session() -> (Session, crate::pty::Feeder) {
    Session::detached(24, 80, || {})
}

fn shell(script: &str) -> BuildCommand {
    BuildCommand {
        program: "sh".to_owned(),
        args: vec!["-c".to_owned(), script.to_owned()],
        cwd: std::env::current_dir().unwrap(),
    }
}

fn screen(session: &Session) -> String {
    session.with_screen(|screen| screen.contents())
}

/// Runs the build as the editor does (the runner of the commands of plugins, writing to a tab), and
/// says how it ended; `stop_after` stops it that long after it started.
fn run(
    build: &BuildCommand,
    session: &Session,
    feeder: crate::pty::Feeder,
    stop_after: Option<Duration>,
) -> StepOutcome {
    let _ = session;
    let (events, mut received) = tokio::sync::mpsc::channel(8);
    let control = std::sync::Arc::new(Control::default());
    let spec = Spec {
        program: build.program.clone(),
        args: build.args.clone(),
        cwd: build.cwd.clone(),
    };
    let sink = std::sync::Arc::new(TabSink {
        feeder,
        events,
        request: 7,
    });
    if let Err(error) = exec::start(spec, sink, std::sync::Arc::clone(&control)) {
        return StepOutcome::NotStarted(error.to_string());
    }
    if let Some(after) = stop_after {
        std::thread::sleep(after);
        control.cancel();
    }
    match received.blocking_recv() {
        Some(Event::DebuggerBuilt {
            request: 7,
            outcome,
        }) => outcome,
        other => panic!("the build did not end as expected: {other:?}"),
    }
}

#[cfg(unix)]
#[test]
fn both_streams_of_a_build_go_to_the_tab_and_a_good_end_is_done() {
    let (session, feeder) = session();

    let outcome = run(
        &shell("echo to the output; echo to the errors >&2"),
        &session,
        feeder,
        None,
    );

    assert_eq!(outcome, StepOutcome::Done);
    let shown = screen(&session);
    assert!(shown.contains("to the output"), "{shown}");
    assert!(shown.contains("to the errors"), "{shown}");
}

#[cfg(unix)]
#[test]
fn a_build_that_ends_badly_says_with_which_code() {
    let (session, feeder) = session();

    assert_eq!(
        run(&shell("exit 2"), &session, feeder, None),
        StepOutcome::Failed(Some(2))
    );
}

#[test]
fn how_a_build_ended_is_read_from_the_runner() {
    assert_eq!(outcome_of(Some(0), false), StepOutcome::Done);
    assert_eq!(outcome_of(Some(101), false), StepOutcome::Failed(Some(101)));
    assert_eq!(outcome_of(None, false), StepOutcome::Failed(None));
    // A stop is never a failure, whatever code the killed process left.
    assert_eq!(outcome_of(None, true), StepOutcome::Cancelled);
    assert_eq!(outcome_of(Some(1), true), StepOutcome::Cancelled);
}

#[cfg(unix)]
#[test]
fn a_build_that_is_stopped_is_killed_with_what_it_started_and_is_not_a_failure() {
    let (session, feeder) = session();
    let started = Instant::now();

    // The shell runs `sleep` as a child and waits: killing the shell alone would leave `sleep`
    // holding the pipes for thirty seconds.
    let outcome = run(
        &shell("sleep 30; echo done"),
        &session,
        feeder,
        Some(Duration::from_millis(200)),
    );

    assert_eq!(outcome, StepOutcome::Cancelled);
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
}

// --- TRCODE_DEBUG_ADAPTER ---

fn requirement(command: &str) -> crate::plugin_api::Requirement {
    toml::from_str(&format!("command = {command:?}\nargs = [\"--version\"]\n")).unwrap()
}

#[test]
fn the_named_adapter_is_started_and_looked_for_in_place_of_the_one_of_the_manifest() {
    let mut adapter = ("lldb-dap".to_owned(), vec!["--x".to_owned()]);
    let mut requirements = [requirement("lldb-dap"), requirement("python3")];

    override_adapter(&mut adapter, &mut requirements, "/opt/llvm/bin/lldb-dap-18");

    assert_eq!(
        adapter,
        (
            "/opt/llvm/bin/lldb-dap-18".to_owned(),
            vec!["--x".to_owned()]
        )
    );
    assert_eq!(requirements[0].command, "/opt/llvm/bin/lldb-dap-18");
    assert_eq!(
        requirements[1].command, "python3",
        "what is not the adapter stays"
    );
}

// --- how an adapter is started ---

/// An adapter that dials the address it is given and answers `initialize`.
const DIALING: &str = r#"
import socket, sys, json
address = sys.argv[1]
s = socket.socket(socket.AF_UNIX)
s.connect(address[5:])
data = b""
while b"\r\n\r\n" not in data:
    data += s.recv(1)
head, _, rest = data.partition(b"\r\n\r\n")
length = int([h for h in head.split(b"\r\n") if h.lower().startswith(b"content-length")][0].split(b":")[1])
body = rest
while len(body) < length:
    body += s.recv(length - len(body))
request = json.loads(body)
reply = json.dumps({"seq": 1, "type": "response", "request_seq": request["seq"], "success": True,
                    "command": request["command"], "body": {}}).encode()
s.sendall(b"Content-Length: " + str(len(reply)).encode() + b"\r\n\r\n" + reply)
import time; time.sleep(30)
"#;

#[test]
fn the_address_constant_of_the_client_is_the_one_of_the_manifest() {
    assert_eq!(crate::dap::CLIENT_ADDR, crate::plugin_api::CLIENT_ADDR);
}

#[cfg(unix)]
#[test]
fn an_adapter_with_a_socket_transport_is_given_the_address_and_dials_in() {
    let python_is_there = std::process::Command::new("python3")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    if !python_is_there {
        return;
    }
    let adapter = default_adapter(
        "python3".to_owned(),
        vec![
            "-c".to_owned(),
            DIALING.to_owned(),
            crate::dap::CLIENT_ADDR.to_owned(),
        ],
        std::env::temp_dir(),
        crate::plugin_api::Transport::Socket,
    );

    let client = adapter(Box::new(|| {})).unwrap();
    let answered = client
        .initialize(&crate::dap::InitializeArguments::new("test"))
        .unwrap()
        .wait(Duration::from_secs(20));

    assert!(answered.is_ok(), "{answered:?}");
}

#[cfg(unix)]
#[test]
fn an_adapter_with_the_standard_streams_is_started_as_it_was_and_is_not_given_an_address() {
    let adapter = default_adapter(
        "sh".to_owned(),
        vec!["-c".to_owned(), "exit 0".to_owned()],
        std::env::temp_dir(),
        crate::plugin_api::Transport::Stdio,
    );

    let client = adapter(Box::new(|| {})).unwrap();

    assert!(matches!(
        client.wait_update(Duration::from_secs(20)),
        Some(crate::dap::Update::Closed(_))
    ));
}

// --- a command of its own on one system ---

#[test]
fn the_adapter_is_the_command_of_the_system_and_the_default_on_the_others() {
    let root = tempfile::tempdir().unwrap();
    let installed = plugin(
        root.path(),
        "[debugger.windows]\ncommand = [\"dlv.exe\", \"dap\"]\n",
        None,
        None,
    );

    assert_eq!(
        adapter_command_on(&installed, "windows").unwrap(),
        ("dlv.exe".to_owned(), vec!["dap".to_owned()])
    );
    assert_eq!(
        adapter_command_on(&installed, "linux").unwrap(),
        ("dlv".to_owned(), vec!["dap".to_owned()])
    );
}

#[test]
fn a_downloaded_adapter_of_windows_is_the_file_with_the_name_of_its_command() {
    let root = tempfile::tempdir().unwrap();
    let program = b"adapter";
    let dir = root.path().join("go-debug");
    let installed = plugin(
        root.path(),
        &format!(
            "[debugger.windows]\ncommand = [\"dlv.exe\", \"dap\"]\n{}",
            asset(&"0".repeat(64))
        ),
        None,
        Some(program),
    );
    fs::write(dir.join(ADAPTER_DIR).join("dlv.exe"), program).unwrap();

    let (path, args) = adapter_command_on(&installed, "windows").unwrap();

    assert_eq!(Path::new(&path), dir.join(ADAPTER_DIR).join("dlv.exe"));
    assert_eq!(args, ["dap"]);
}
