//! An adapter that is only a server and dials in (delve's `--client-addr`): the editor listens, the
//! adapter is started with the address, and what is said over the connection is the protocol.
//! The adapters here are small scripts of Python, which dial in as a real one does.

#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::client::CLIENT_ADDR;
use crate::socket::Kind;
use crate::test_support::PATIENCE;
use crate::{Client, Update};

/// An adapter that dials the address it is given, answers the first request it reads (`initialize`)
/// with a success, tells its standard error where it dialed, and then waits to be ended.
const ADAPTER: &str = r#"
import socket, sys, json, time
address = sys.argv[1]
print("dialing " + address, file=sys.stderr, flush=True)
if address.startswith("unix:"):
    s = socket.socket(socket.AF_UNIX)
    s.connect(address[5:])
else:
    host, port = address.rsplit(":", 1)
    s = socket.create_connection((host, int(port)))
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
                    "command": request["command"], "body": {"supportsConfigurationDoneRequest": True}}).encode()
s.sendall(b"Content-Length: " + str(len(reply)).encode() + b"\r\n\r\n" + reply)
print("answered", file=sys.stderr, flush=True)
time.sleep(30)
"#;

fn python_is_there() -> bool {
    std::process::Command::new("python3")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
}

fn args(script: &str) -> Vec<String> {
    vec!["-c".to_owned(), script.to_owned(), CLIENT_ADDR.to_owned()]
}

/// What `python3 -c script address` printed first on its standard error.
fn dialed(client: &Client) -> String {
    let until = Instant::now() + PATIENCE;
    while Instant::now() < until {
        if let Some(line) = client
            .stderr_tail()
            .into_iter()
            .find(|line| line.starts_with("dialing "))
        {
            return line["dialing ".len()..].to_owned();
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the adapter never said where it dialed");
}

fn answers_initialize(kind: Kind) {
    let client = Client::spawn_dialing_with(
        "python3",
        &args(ADAPTER),
        || {},
        kind,
        Duration::from_secs(20),
    )
    .unwrap();

    let capabilities = client
        .initialize(&crate::InitializeArguments::new("test"))
        .unwrap()
        .wait(PATIENCE)
        .unwrap();

    assert!(capabilities.supports_configuration_done_request);
}

#[test]
fn an_adapter_that_dials_a_unix_socket_is_spoken_to_over_it() {
    if python_is_there() {
        answers_initialize(Kind::Unix);
    }
}

#[test]
fn an_adapter_that_dials_a_loopback_port_is_spoken_to_over_it() {
    if python_is_there() {
        answers_initialize(Kind::Tcp);
    }
}

#[test]
fn the_address_is_a_unix_socket_in_a_folder_only_the_user_can_use() {
    if !python_is_there() {
        return;
    }
    let client = Client::spawn_dialing_with(
        "python3",
        &args(ADAPTER),
        || {},
        Kind::Unix,
        Duration::from_secs(20),
    )
    .unwrap();

    let address = dialed(&client);

    let socket = PathBuf::from(address.strip_prefix("unix:").expect("a unix address"));
    let folder = socket.parent().unwrap();
    assert!(folder.is_dir());
    assert_eq!(
        std::fs::metadata(folder).unwrap().permissions().mode() & 0o777,
        0o700,
        "{}",
        folder.display()
    );
    assert!(socket.ends_with("dap.sock"));
}

#[test]
fn the_socket_is_gone_once_the_adapter_connected_so_nobody_else_can() {
    if !python_is_there() {
        return;
    }
    let client = Client::spawn_dialing_with(
        "python3",
        &args(ADAPTER),
        || {},
        Kind::Unix,
        Duration::from_secs(20),
    )
    .unwrap();
    let address = dialed(&client);
    let socket = PathBuf::from(address.strip_prefix("unix:").unwrap());
    client
        .initialize(&crate::InitializeArguments::new("test"))
        .unwrap()
        .wait(PATIENCE)
        .unwrap();

    assert!(
        !socket.exists(),
        "the socket file is removed after the connection"
    );
    assert!(std::os::unix::net::UnixStream::connect(&socket).is_err());
}

#[test]
fn the_private_folder_is_removed_when_the_client_is_dropped() {
    if !python_is_there() {
        return;
    }
    let client = Client::spawn_dialing_with(
        "python3",
        &args(ADAPTER),
        || {},
        Kind::Unix,
        Duration::from_secs(20),
    )
    .unwrap();
    let address = dialed(&client);
    let folder = PathBuf::from(address.strip_prefix("unix:").unwrap())
        .parent()
        .unwrap()
        .to_owned();

    drop(client);

    assert!(!folder.exists(), "{}", folder.display());
}

#[test]
fn an_adapter_that_never_dials_closes_the_session_saying_so() {
    let client = Client::spawn_dialing_with(
        "sh",
        &["-c".to_owned(), "sleep 30".to_owned()],
        || {},
        Kind::Unix,
        Duration::from_millis(300),
    )
    .unwrap();

    let update = client
        .initialize(&crate::InitializeArguments::new("test"))
        .map(|reply| reply.wait(PATIENCE));
    let closed = client.wait_update(PATIENCE);

    assert!(
        update.is_ok(),
        "a request is queued, not refused, while the adapter starts"
    );
    assert!(
        matches!(&closed, Some(Update::Closed(why)) if why.contains("did not connect")),
        "{closed:?}"
    );
}

#[test]
fn an_adapter_that_dies_before_it_dials_closes_the_session_with_its_last_words() {
    let client = Client::spawn_dialing_with(
        "sh",
        &[
            "-c".to_owned(),
            "echo 'cannot start: no such library' >&2; exit 2".to_owned(),
        ],
        || {},
        Kind::Unix,
        Duration::from_secs(20),
    )
    .unwrap();

    let closed = client.wait_update(PATIENCE);

    assert!(
        matches!(&closed, Some(Update::Closed(why)) if why.contains("ended before it connected")),
        "{closed:?}"
    );
    assert_eq!(client.stderr_tail(), ["cannot start: no such library"]);
}

#[test]
fn a_program_that_is_not_there_is_an_error_naming_it_and_leaves_no_folder_behind() {
    let base = tempfile::tempdir().unwrap();

    let error = Client::spawn_dialing_core(
        "trcode-no-such-adapter",
        &args(ADAPTER),
        None,
        || {},
        (Kind::Unix, base.path()),
        PATIENCE,
    )
    .err()
    .unwrap();

    assert!(
        error.to_string().contains("trcode-no-such-adapter"),
        "{error}"
    );
    assert_eq!(std::fs::read_dir(base.path()).unwrap().count(), 0);
}

#[test]
fn the_folder_is_made_where_it_is_told_and_goes_with_the_client() {
    if !python_is_there() {
        return;
    }
    let base = tempfile::tempdir().unwrap();
    let client = Client::spawn_dialing_core(
        "python3",
        &args(ADAPTER),
        None,
        || {},
        (Kind::Unix, base.path()),
        Duration::from_secs(20),
    )
    .unwrap();
    assert_eq!(std::fs::read_dir(base.path()).unwrap().count(), 1);

    drop(client);

    assert_eq!(std::fs::read_dir(base.path()).unwrap().count(), 0);
}
