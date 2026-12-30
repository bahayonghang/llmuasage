use std::{
    collections::{BTreeMap, VecDeque},
    io::{BufRead, BufReader, Read},
    process::{Child, Command, ExitStatus, Stdio},
    sync::atomic::{AtomicU8, Ordering},
    thread,
    time::{Duration, Instant},
};

use tokio_util::sync::CancellationToken;

use crate::{
    error::{LlmusageError, Result},
    store::Host,
};

const DEFAULT_SSH_CONNECT_TIMEOUT_SECS: u64 = 15;
const STDERR_LIMIT: usize = 4096;
const PROBE_STDOUT_LIMIT: usize = 4096;

/// Split a configured remote command on whitespace. Not passed through a shell.
pub fn split_remote_command(command: &str) -> Vec<String> {
    command.split_whitespace().map(str::to_string).collect()
}

/// Reject a destination that OpenSSH would parse as an option.
pub fn validate_ssh_target(ssh_target: &str) -> Result<()> {
    if ssh_target.starts_with('-') {
        return Err(LlmusageError::ConfigInvalid {
            detail: "ssh_target must not start with '-'. OpenSSH would treat it as an option"
                .into(),
        });
    }
    let value = ssh_target.strip_prefix("ssh://").unwrap_or(ssh_target);
    let (user, host) = value
        .split_once('@')
        .map_or((None, value), |(user, host)| (Some(user), host));
    if ssh_target.len() > 512
        || host.is_empty()
        || host.starts_with('-')
        || user.is_some_and(|user| user.is_empty() || user.contains(':'))
        || host.contains('@')
        || value.contains(['/', '\\'])
        || value.chars().any(|c| {
            c.is_control()
                || c.is_whitespace()
                || matches!(c, ';' | '|' | '&' | '`' | '$' | '"' | '\'')
        })
    {
        return Err(LlmusageError::ConfigInvalid {
            detail: "Use an SSH alias or user@host without a password.".into(),
        });
    }
    Ok(())
}

/// Local `ssh` argv. `--` precedes destination. Remote sshd still shells the command.
pub fn ssh_args(
    timeout_secs: u64,
    ssh_target: &str,
    remote_argv: &[String],
) -> Result<Vec<String>> {
    validate_ssh_target(ssh_target)?;
    let mut args = vec![
        "-o".to_string(),
        "BatchMode=yes".to_string(),
        "-o".to_string(),
        format!("ConnectTimeout={timeout_secs}"),
        "--".to_string(),
        ssh_target.to_string(),
    ];
    args.extend(remote_argv.iter().cloned());
    Ok(args)
}

#[derive(Debug, Clone)]
pub struct CommandOutput {
    pub status: i32,
    pub stdout: String,
    pub stderr: String,
}

impl CommandOutput {
    pub(super) fn stderr_suffix(&self) -> String {
        match self.stderr.trim() {
            "" => String::new(),
            detail => format!(": {detail}"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct RemoteCommandRequest {
    pub ssh_target: String,
    pub argv: Vec<String>,
}

pub trait RemoteCommandRunner: Send + Sync {
    fn run(&self, request: &RemoteCommandRequest) -> Result<CommandOutput>;
}

pub struct SshCommandRunner {
    pub connect_timeout_secs: u64,
}

impl Default for SshCommandRunner {
    fn default() -> Self {
        Self {
            connect_timeout_secs: DEFAULT_SSH_CONNECT_TIMEOUT_SECS,
        }
    }
}

impl RemoteCommandRunner for SshCommandRunner {
    fn run(&self, request: &RemoteCommandRequest) -> Result<CommandOutput> {
        let args = ssh_args(
            self.connect_timeout_secs,
            &request.ssh_target,
            &request.argv,
        )?;
        run_command(&args, &SshOperation::default())
    }
}

fn ssh_command(args: &[String]) -> Command {
    let mut command = Command::new("ssh");
    // Use existing trust and credentials. Do not prompt, learn a new key,
    // open a terminal or start configured port forwards for these requests.
    command
        .args([
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            "UpdateHostKeys=no",
            "-o",
            "ClearAllForwardings=yes",
            "-T",
        ])
        .args(args)
        .stdin(Stdio::null())
        // SSH diagnostics may include the destination, usernames and local key paths.
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    command
}

const PENDING: u8 = 0;
const CANCELLED: u8 = 1;
const COMMITTING: u8 = 2;

/// One bounded SSH operation. Cancellation and entry into the commit phase
/// race on the same state so a successful cancellation cannot publish a grant.
pub struct SshOperation {
    state: AtomicU8,
    deadline: Instant,
}

impl Default for SshOperation {
    fn default() -> Self {
        Self {
            state: AtomicU8::new(PENDING),
            deadline: Instant::now() + Duration::from_secs(20),
        }
    }
}

impl SshOperation {
    pub fn cancel(&self) -> bool {
        self.state
            .compare_exchange(PENDING, CANCELLED, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    pub(super) fn check(&self) -> Result<()> {
        if self.state.load(Ordering::Acquire) != PENDING {
            return Err(std::io::Error::from(std::io::ErrorKind::Interrupted).into());
        }
        if Instant::now() >= self.deadline {
            return Err(std::io::Error::from(std::io::ErrorKind::TimedOut).into());
        }
        Ok(())
    }

    pub(super) fn finish(&self) -> Result<()> {
        self.check()?;
        self.state
            .compare_exchange(PENDING, COMMITTING, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| std::io::Error::from(std::io::ErrorKind::Interrupted))?;
        Ok(())
    }
}

impl RemoteCommandRunner for SshOperation {
    fn run(&self, request: &RemoteCommandRequest) -> Result<CommandOutput> {
        let args = ssh_args(
            DEFAULT_SSH_CONNECT_TIMEOUT_SECS,
            &request.ssh_target,
            &request.argv,
        )?;
        run_command(&args, self)
    }
}

fn run_command(args: &[String], operation: &SshOperation) -> Result<CommandOutput> {
    operation.check()?;
    let mut child = ssh_command(args).stdout(Stdio::piped()).spawn()?;
    let mut stdout = child.stdout.take().expect("piped stdout");
    let out = thread::spawn(move || read_probe_stdout(&mut stdout));
    loop {
        let status = operation
            .check()
            .and_then(|()| child.try_wait().map_err(Into::into));
        match status {
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
            Ok(Some(status)) if out.is_finished() => {
                return Ok(CommandOutput {
                    status: status.code().unwrap_or(1),
                    stdout: out.join().unwrap_or_default(),
                    stderr: String::new(),
                });
            }
            _ => thread::sleep(Duration::from_millis(20)),
        }
    }
}

/// Scripted runner for `remote add` tests. Never calls `ssh`.
#[derive(Debug, Clone)]
pub struct ScriptedCommandRunner {
    pub version: CommandOutput,
    pub handshake: CommandOutput,
}

impl RemoteCommandRunner for ScriptedCommandRunner {
    fn run(&self, request: &RemoteCommandRequest) -> Result<CommandOutput> {
        if request.argv.iter().any(|arg| arg == "--version") {
            return Ok(self.version.clone());
        }
        if request.argv.iter().any(|arg| arg == "handshake") {
            return Ok(self.handshake.clone());
        }
        Err(LlmusageError::ConfigInvalid {
            detail: format!("unexpected remote argv: {:?}", request.argv),
        })
    }
}

pub trait ShardSession {
    fn reader(&mut self) -> &mut dyn BufRead;
    fn finish(self: Box<Self>) -> Result<CommandOutput>;
}

pub trait ShardSource: Send + Sync {
    fn open(&self, host: &Host, since: Option<&str>) -> Result<Box<dyn ShardSession>>;
}

pub struct SshShardSource {
    pub connect_timeout_secs: u64,
}

impl Default for SshShardSource {
    fn default() -> Self {
        Self {
            connect_timeout_secs: DEFAULT_SSH_CONNECT_TIMEOUT_SECS,
        }
    }
}

// read_line can block indefinitely before the first shard or after the trailer.
// Keep ownership of the actual process off the reader thread so cancellation
// can close the pipe. The reader joins the process before returning a result.
struct SshChild {
    stop: CancellationToken,
    waiter: Option<thread::JoinHandle<std::io::Result<ExitStatus>>>,
}

impl SshChild {
    fn new(mut child: Child, stop: CancellationToken) -> Self {
        let cancel = stop.clone();
        let waiter = thread::spawn(move || {
            while !cancel.is_cancelled() {
                match child.try_wait() {
                    Ok(Some(status)) => return Ok(status),
                    Ok(None) => thread::sleep(Duration::from_millis(20)),
                    Err(error) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(error);
                    }
                }
            }
            let _ = child.kill();
            child.wait()
        });
        Self {
            stop,
            waiter: Some(waiter),
        }
    }

    fn wait(mut self) -> std::io::Result<ExitStatus> {
        self.waiter
            .take()
            .expect("owned ssh process")
            .join()
            .map_err(|_| std::io::Error::other("ssh wait thread stopped"))?
    }
}

impl Drop for SshChild {
    fn drop(&mut self) {
        // A decoder error also closes the session. Stop this process only,
        // without cancelling the parent job or its remaining hosts.
        if let Some(waiter) = self.waiter.take() {
            self.stop.cancel();
            let _ = waiter.join();
        }
    }
}

struct SshShardSession {
    child: SshChild,
    stdout: BufReader<std::process::ChildStdout>,
}

impl ShardSession for SshShardSession {
    fn reader(&mut self) -> &mut dyn BufRead {
        &mut self.stdout
    }

    fn finish(self: Box<Self>) -> Result<CommandOutput> {
        drop(self.stdout);
        let status = self.child.wait().map_err(LlmusageError::from)?;
        Ok(CommandOutput {
            status: status.code().unwrap_or(1),
            stdout: String::new(),
            stderr: String::new(),
        })
    }
}

pub(crate) struct JobSshSource<'a>(pub(crate) &'a CancellationToken);

impl ShardSource for JobSshSource<'_> {
    fn open(&self, host: &Host, since: Option<&str>) -> Result<Box<dyn ShardSession>> {
        SshShardSource::default().open_stream(host, since, self.0.child_token())
    }
}

impl ShardSource for SshShardSource {
    fn open(&self, host: &Host, since: Option<&str>) -> Result<Box<dyn ShardSession>> {
        self.open_stream(host, since, CancellationToken::new())
    }
}

impl SshShardSource {
    fn open_stream(
        &self,
        host: &Host,
        since: Option<&str>,
        stop: CancellationToken,
    ) -> Result<Box<dyn ShardSession>> {
        let ssh_target =
            host.ssh_target
                .as_deref()
                .ok_or_else(|| LlmusageError::ConfigInvalid {
                    detail: format!("host {} has no ssh_target", host.host_id),
                })?;
        let mut remote_argv = split_remote_command(&host.command);
        if remote_argv.is_empty() {
            return Err(LlmusageError::ConfigInvalid {
                detail: "remote command is empty".to_string(),
            });
        }
        remote_argv.push("sync".to_string());
        remote_argv.push("--emit-shards".to_string());
        if let Some(since) = since {
            remote_argv.push("--since".to_string());
            remote_argv.push(since.to_string());
        }
        let args = ssh_args(self.connect_timeout_secs, ssh_target, &remote_argv)?;
        let mut child = ssh_command(&args)
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|source| LlmusageError::ConfigInvalid {
                detail: format!("failed to spawn ssh: {source}"),
            })?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| LlmusageError::ConfigInvalid {
                detail: "ssh stdout was not piped".to_string(),
            })?;
        Ok(Box::new(SshShardSession {
            child: SshChild::new(child, stop),
            stdout: BufReader::new(stdout),
        }))
    }
}

/// In-memory shard stream for tests. Never calls `ssh`.
#[derive(Debug, Clone)]
pub struct MemoryShardSource {
    pub stdout: String,
    pub stderr: String,
    pub status: i32,
}

struct MemoryShardSession {
    reader: BufReader<std::io::Cursor<Vec<u8>>>,
    stderr: String,
    status: i32,
}

impl ShardSession for MemoryShardSession {
    fn reader(&mut self) -> &mut dyn BufRead {
        &mut self.reader
    }

    fn finish(self: Box<Self>) -> Result<CommandOutput> {
        Ok(CommandOutput {
            status: self.status,
            stdout: String::new(),
            stderr: self.stderr,
        })
    }
}

impl ShardSource for MemoryShardSource {
    fn open(&self, _host: &Host, _since: Option<&str>) -> Result<Box<dyn ShardSession>> {
        Ok(Box::new(MemoryShardSession {
            reader: BufReader::new(std::io::Cursor::new(self.stdout.as_bytes().to_vec())),
            stderr: truncate_stderr(&self.stderr),
            status: self.status,
        }))
    }
}

/// Per-host shard streams for tests. Never calls `ssh`.
#[derive(Debug, Clone)]
pub struct ScriptedShardSource {
    /// Configured stream or error for a `host_id`.
    pub hosts: BTreeMap<String, std::result::Result<MemoryShardSource, String>>,
    /// Error used when `hosts` has no entry for the requested host.
    pub default_error: String,
}

impl Default for ScriptedShardSource {
    fn default() -> Self {
        Self {
            hosts: BTreeMap::new(),
            default_error: "remote host is unreachable".to_string(),
        }
    }
}

impl ShardSource for ScriptedShardSource {
    fn open(&self, host: &Host, since: Option<&str>) -> Result<Box<dyn ShardSession>> {
        match self.hosts.get(&host.host_id) {
            Some(Ok(source)) => source.open(host, since),
            Some(Err(detail)) => Err(LlmusageError::ConfigInvalid {
                detail: detail.clone(),
            }),
            None => Err(LlmusageError::ConfigInvalid {
                detail: self.default_error.clone(),
            }),
        }
    }
}

fn truncate_stderr(stderr: &str) -> String {
    let mut bytes = stderr.as_bytes();
    if bytes.len() <= STDERR_LIMIT {
        return stderr.to_string();
    }
    bytes = &bytes[..STDERR_LIMIT];
    let mut text = String::from_utf8_lossy(bytes).into_owned();
    text.push_str("...[truncated]");
    text
}

// A login banner can be arbitrarily long. Keep a bounded tail while
// draining the pipe, and never parse the suffix of a line as a new record.
fn read_probe_stdout(reader: &mut impl Read) -> String {
    let mut buf = VecDeque::<u8>::with_capacity(PROBE_STDOUT_LIMIT);
    let mut partial_line = false;
    let mut tmp = [0u8; 2048];
    while let Ok(n) = reader.read(&mut tmp) {
        if n == 0 {
            break;
        }
        let discard = (buf.len() + n).saturating_sub(PROBE_STDOUT_LIMIT);
        if discard != 0 {
            partial_line = buf[discard - 1] != b'\n';
            buf.drain(..discard);
        }
        buf.extend(&tmp[..n]);
    }
    let mut bytes: &[u8] = buf.make_contiguous();
    if partial_line {
        bytes = bytes
            .iter()
            .position(|&byte| byte == b'\n')
            .map_or(&[][..], |i| &bytes[i + 1..]);
    }
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_remote_command_does_not_use_a_shell() {
        assert_eq!(
            split_remote_command("docker exec c1 llmusage"),
            vec!["docker", "exec", "c1", "llmusage"]
        );
        let args = ssh_args(15, "me@devbox", &split_remote_command("llmusage; rm -rf /"))
            .expect("legal target");
        assert_eq!(args[0], "-o");
        assert_eq!(args[1], "BatchMode=yes");
        let dest = args
            .iter()
            .position(|arg| arg == "me@devbox")
            .expect("destination");
        assert_eq!(args[dest - 1], "--");
        assert!(args.contains(&"me@devbox".to_string()));
        assert!(args.iter().any(|arg| arg.contains("llmusage;")));
        assert!(!args.iter().any(|arg| arg.contains("sh -c")));
    }

    #[test]
    fn ssh_args_inserts_double_dash_before_legal_destinations() {
        for target in ["me@devbox", "devbox", "ssh://user@host"] {
            let args = ssh_args(15, target, &["llmusage".to_string()]).expect(target);
            let dest = args.iter().position(|arg| arg == target).expect(target);
            assert_eq!(args[dest - 1], "--", "{target}");
            assert_eq!(args[dest + 1], "llmusage", "{target}");
        }
        let args = ssh_args(15, "me@devbox", &["llmusage".to_string()]).unwrap();
        assert_eq!(
            args,
            [
                "-o",
                "BatchMode=yes",
                "-o",
                "ConnectTimeout=15",
                "--",
                "me@devbox",
                "llmusage",
            ]
        );
    }

    #[test]
    fn ssh_args_rejects_option_like_targets() {
        for target in ["-o", "-oProxyCommand=bash -c id"] {
            let err = ssh_args(15, target, &[]).expect_err(target);
            assert!(
                matches!(err, LlmusageError::ConfigInvalid { .. }),
                "{target}: {err}"
            );
            let text = err.to_string();
            assert!(text.contains("must not start with '-'"), "{target}: {text}");
        }
    }

    #[test]
    fn ssh_shard_source_rejects_option_like_target_without_spawning() {
        let host = Host {
            host_id: "devbox".to_string(),
            label: "devbox".to_string(),
            transport: "ssh".to_string(),
            ssh_target: Some("-oProxyCommand=true".to_string()),
            command: "llmusage".to_string(),
            added_at: "2026-08-20T00:00:00Z".to_string(),
            last_contacted_at: None,
            last_error: None,
            import_watermark: None,
        };
        let err = match SshShardSource::default().open(&host, None) {
            Ok(_) => panic!("option-like target should be rejected"),
            Err(err) => err,
        };
        assert!(matches!(err, LlmusageError::ConfigInvalid { .. }), "{err}");
        let text = err.to_string();
        assert!(
            text.contains("must not start with '-'"),
            "spawn failure must not count as rejection: {text}"
        );
    }
}
