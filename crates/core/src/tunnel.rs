//! An SSH tunnel through the `ssh` program of the system. It uses the keys, the agent, the
//! `known_hosts` file, and the `~/.ssh/config` file of the user.

use std::{process::Stdio, time::Duration};

use tokio::{
    io::AsyncReadExt,
    net::{TcpListener, TcpStream},
    process::{Child, Command},
    time::{Instant, sleep},
};

use crate::{Error, Result, SshConfig};

const TIMEOUT: Duration = Duration::from_secs(15);

/// The tunnel closes when this value goes away.
pub struct Tunnel {
    _process: Child,
    pub port: u16,
}

impl Tunnel {
    pub async fn open(ssh: &SshConfig, host: &str, port: u16) -> Result<Self> {
        let tunnel_error = |error: std::io::Error| Error::Tunnel(error.to_string());
        let local = {
            let listener = TcpListener::bind("127.0.0.1:0")
                .await
                .map_err(tunnel_error)?;
            listener.local_addr().map_err(tunnel_error)?.port()
        };
        let mut process = Command::new("ssh")
            .args(arguments(ssh, local, host, port))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(tunnel_error)?;

        let started = Instant::now();
        loop {
            if process.try_wait().map_err(tunnel_error)?.is_some() {
                let mut message = String::new();
                if let Some(mut stderr) = process.stderr.take() {
                    let _ = stderr.read_to_string(&mut message).await;
                }
                return Err(Error::Tunnel(message.trim().into()));
            }
            if TcpStream::connect(("127.0.0.1", local)).await.is_ok() {
                return Ok(Self {
                    _process: process,
                    port: local,
                });
            }
            if started.elapsed() > TIMEOUT {
                return Err(Error::Tunnel("The SSH server did not answer.".into()));
            }
            sleep(Duration::from_millis(50)).await;
        }
    }
}

fn arguments(ssh: &SshConfig, local: u16, host: &str, port: u16) -> Vec<String> {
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
        "ServerAliveInterval=30",
        "-L",
    ]
    .map(Into::into)
    .to_vec();
    arguments.push(format!("127.0.0.1:{local}:{host}:{port}"));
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
        let arguments = arguments(&ssh, 5000, "::1", 5432);
        assert_eq!(
            arguments[arguments.len() - 2..],
            ["--", "-oProxyCommand=evil"]
        );
        assert!(arguments.contains(&"127.0.0.1:5000:[::1]:5432".into()));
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
