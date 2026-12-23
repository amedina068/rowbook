//! An SSH tunnel through the `ssh` program of the system. It uses the keys, the agent, the
//! `known_hosts` file, and the `~/.ssh/config` file of the user.
//!
//! `ssh` listens on a socket in a private directory, and Rowbook owns the local port. If `ssh`
//! opened the port, another program could take it first and read the password of the database.

use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use tokio::{
    io::{AsyncReadExt, copy_bidirectional},
    net::{TcpListener, UnixStream},
    process::{Child, Command},
    task::JoinHandle,
    time::{Instant, sleep},
};
use uuid::Uuid;

use crate::{Error, Result, SshConfig};

const TIMEOUT: Duration = Duration::from_secs(20);

/// The tunnel closes when this value goes away.
pub struct Tunnel {
    _process: Child,
    _directory: PrivateDirectory,
    server: JoinHandle<()>,
    pub port: u16,
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        self.server.abort();
    }
}

/// Only the user can open this directory.
struct PrivateDirectory(PathBuf);

impl PrivateDirectory {
    fn new() -> std::io::Result<Self> {
        // The path of a socket has a limit of 104 bytes on macOS, so the name is short.
        let name = format!("rowbook-{}", &Uuid::new_v4().simple().to_string()[..12]);
        let path = std::env::temp_dir().join(name);
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&path)?;
        Ok(Self(path))
    }
}

impl Drop for PrivateDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Tunnel {
    pub async fn open(ssh: &SshConfig, host: &str, port: u16) -> Result<Self> {
        let tunnel_error = |error: std::io::Error| Error::Tunnel(error.to_string());
        let directory = PrivateDirectory::new().map_err(tunnel_error)?;
        let socket = directory.0.join("s");
        let mut process = Command::new("ssh")
            .args(arguments(ssh, &socket, host, port))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(tunnel_error)?;

        let started = Instant::now();
        while !socket.exists() {
            if process.try_wait().map_err(tunnel_error)?.is_some() {
                let mut message = String::new();
                if let Some(mut stderr) = process.stderr.take() {
                    let _ = stderr.read_to_string(&mut message).await;
                }
                return Err(Error::Tunnel(explain(&message, &ssh.host)));
            }
            if started.elapsed() > TIMEOUT {
                return Err(Error::Tunnel("The SSH server did not answer.".into()));
            }
            sleep(Duration::from_millis(50)).await;
        }

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(tunnel_error)?;
        let port = listener.local_addr().map_err(tunnel_error)?.port();
        let server = tokio::spawn(async move {
            while let Ok((mut client, _)) = listener.accept().await {
                let socket = socket.clone();
                tokio::spawn(async move {
                    // If the tunnel is closed, the driver sees a closed connection.
                    if let Ok(mut remote) = UnixStream::connect(socket).await {
                        let _ = copy_bidirectional(&mut client, &mut remote).await;
                    }
                });
            }
        });
        Ok(Self {
            _process: process,
            _directory: directory,
            server,
            port,
        })
    }
}

/// Adds the next step to the messages that a user cannot solve in the app.
fn explain(message: &str, host: &str) -> String {
    let message = message.trim();
    let step = if message.contains("Host key verification failed") {
        format!("Run `ssh {host}` one time in a terminal to accept the key of the server.")
    } else if message.contains("Permission denied") {
        "Make sure that `ssh` can sign in with a key. Rowbook does not ask for an SSH password."
            .into()
    } else {
        return message.into();
    };
    format!("{message}\n{step}")
}

fn arguments(ssh: &SshConfig, socket: &Path, host: &str, port: u16) -> Vec<String> {
    let host = if host.contains(':') {
        format!("[{host}]")
    } else {
        host.into()
    };
    let mut arguments: Vec<String> = [
        "-N",
        "-T",
        "-o",
        "BatchMode=yes",
        "-o",
        "ExitOnForwardFailure=yes",
        "-o",
        "ServerAliveInterval=15",
        "-o",
        "ConnectTimeout=15",
        // A shared connection of the user must not take the forward and end this process.
        "-o",
        "ControlPath=none",
        "-L",
    ]
    .map(Into::into)
    .to_vec();
    arguments.push(format!("{}:{host}:{port}", socket.display()));
    if let Some(port) = ssh.port {
        arguments.extend(["-p".into(), port.to_string()]);
    }
    if !ssh.user.is_empty() {
        arguments.extend(["-l".into(), ssh.user.clone()]);
    }
    // After `--`, ssh cannot read a host name as an option.
    arguments.extend(["--".into(), ssh.host.clone()]);
    arguments
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_host_name_cannot_be_an_option() {
        let ssh = SshConfig {
            host: "-oProxyCommand=evil".into(),
            user: "me".into(),
            port: Some(22),
        };
        let arguments = arguments(&ssh, Path::new("/tmp/a/s"), "::1", 5432);
        assert_eq!(
            arguments[arguments.len() - 2..],
            ["--", "-oProxyCommand=evil"]
        );
        assert!(arguments.contains(&"/tmp/a/s:[::1]:5432".into()));
    }

    #[tokio::test]
    async fn reports_the_message_of_ssh() {
        let ssh = SshConfig {
            host: "host.invalid".into(),
            ..Default::default()
        };
        let error = Tunnel::open(&ssh, "localhost", 1).await.err().unwrap();
        assert!(error.to_string().contains("host.invalid"), "{error}");
    }
}
