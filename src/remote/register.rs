use crate::{
    error::{LlmusageError, Result},
    registry,
    store::{Host, Store},
};

use super::protocol::{HandshakeResponse, SHARD_PROTOCOL_VERSION, protocol_mismatch_error};
use super::transport::{
    RemoteCommandRequest, RemoteCommandRunner, split_remote_command, validate_ssh_target,
};

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum RegistrationFact {
    InvalidLabel {},
    InvalidTarget {},
    RetainedHistory {},
    Changed {},
    EmptyLabel {},
    SourceCollision { host: String, source: String },
    Duplicate { host: String },
    SshTarget { target: String },
    EmptyCommand {},
    Version { status: i32, detail: String },
    Handshake { status: i32, detail: String },
    Protocol { remote: u32, schema: u32 },
}

#[derive(Debug)]
pub(crate) struct RegistrationFailure {
    pub(crate) error: LlmusageError,
    pub(crate) fact: Option<RegistrationFact>,
}
impl RegistrationFailure {
    fn known(error: LlmusageError, fact: RegistrationFact) -> Self {
        Self {
            error,
            fact: Some(fact),
        }
    }
}
impl From<LlmusageError> for RegistrationFailure {
    fn from(error: LlmusageError) -> Self {
        Self { error, fact: None }
    }
}

/// Lowercase the label and replace characters outside `[a-z0-9_-]` with `-`.
pub fn normalize_host_id(label: &str) -> String {
    label
        .chars()
        .map(|ch| {
            let lower = ch.to_ascii_lowercase();
            if lower.is_ascii_alphanumeric() || lower == '_' || lower == '-' {
                lower
            } else {
                '-'
            }
        })
        .collect()
}

pub fn validate_new_host_id(store: &Store, host_id: &str) -> Result<()> {
    validate_new_host_id_with_facts(&store.hosts().list()?, host_id)
        .map_err(|failure| failure.error)
}

fn validate_new_host_id_with_facts(
    registrations: &[Host],
    host_id: &str,
) -> std::result::Result<(), RegistrationFailure> {
    if !host_id.bytes().any(|b| b.is_ascii_alphanumeric()) {
        return Err(RegistrationFailure::known(
            LlmusageError::ConfigInvalid {
                detail: "host label normalizes to an empty host_id".to_string(),
            },
            RegistrationFact::EmptyLabel {},
        ));
    }
    for descriptor in registry::registered_source_descriptors() {
        if descriptor.kind.as_str() == host_id
            || descriptor.kind.as_str().replace('_', "-") == host_id
        {
            return Err(RegistrationFailure::known(
                LlmusageError::ConfigInvalid {
                    detail: format!(
                        "host_id '{host_id}' collides with source name '{}'; choose a different label",
                        descriptor.kind.as_str()
                    ),
                },
                RegistrationFact::SourceCollision {
                    host: host_id.into(),
                    source: descriptor.kind.as_str().into(),
                },
            ));
        }
    }
    if host_id == crate::store::LOCAL_HOST_ID
        || registrations.iter().any(|host| host.host_id == host_id)
    {
        return Err(RegistrationFailure::known(
            LlmusageError::ConfigInvalid {
                detail: format!(
                    "host_id '{host_id}' is already registered; choose a different label"
                ),
            },
            RegistrationFact::Duplicate {
                host: host_id.into(),
            },
        ));
    }
    Ok(())
}

pub fn parse_handshake_stdout(stdout: &str) -> Result<HandshakeResponse> {
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(value) = serde_json::from_str::<HandshakeResponse>(trimmed) {
            return Ok(value);
        }
    }
    serde_json::from_str(stdout.trim()).map_err(|source| LlmusageError::Parse {
        context: "remote handshake",
        source,
    })
}

pub fn register_remote_host(
    store: &Store,
    label: &str,
    ssh_target: &str,
    command: &str,
    runner: &dyn RemoteCommandRunner,
) -> Result<Host> {
    register_remote_host_with_facts(store, label, ssh_target, command, runner)
        .map_err(|failure| failure.error)
}

pub(crate) fn register_remote_host_with_facts(
    store: &Store,
    label: &str,
    ssh_target: &str,
    command: &str,
    runner: &dyn RemoteCommandRunner,
) -> std::result::Result<Host, RegistrationFailure> {
    let operation = store.write_operation(crate::store::HolderKind::Library)?;
    let store = &operation.store;
    let policy = crate::runtime::policy::SharedPolicy::try_load(&store.paths)
        .map_err(super::hosts::policy_error)?;
    let host = draft(&store.hosts().list()?, label, ssh_target, command)?;
    // The draft already excludes local and duplicate IDs. The remaining
    // configuration refusal here is a retained destination mismatch.
    store
        .hosts()
        .check_history(&host)
        .map_err(|error| match error {
            LlmusageError::ConfigInvalid { .. } => {
                RegistrationFailure::known(error, RegistrationFact::RetainedHistory {})
            }
            other => other.into(),
        })?;
    handshake(&host, runner)?;
    commit(store, &policy, &host, None)?;
    Ok(host)
}

/// Acquire the policy lock before opening the fenced insert transaction.
/// A desktop operation can still time out or be cancelled while waiting.
pub(super) fn commit(
    store: &Store,
    policy: &crate::runtime::policy::SharedPolicy,
    host: &Host,
    probe: Option<(&super::SshOperation, &super::TestedHost)>,
) -> Result<()> {
    if let Some((operation, _)) = probe {
        operation.check()?;
    }
    let writer = loop {
        match (policy.try_host_writer(), probe) {
            (Ok(writer), _) => break writer,
            (Err(busy), Some((operation, _))) if busy.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(std::time::Duration::from_millis(20));
                // 握手已完成。等锁耗尽时限时保留本地锁冲突，取消仍按原错误返回。
                match operation.check() {
                    Err(LlmusageError::Io(e)) if e.kind() == std::io::ErrorKind::TimedOut => {
                        return Err(busy.into());
                    }
                    result => result?,
                }
            }
            (Err(error), _) => return Err(error.into()),
        }
    };
    let registrations = store.hosts().list()?;
    store.hosts().register_ssh(host, || {
        if let Some((operation, tested)) = probe {
            if !tested.matches(&host.label, host.ssh_target.as_deref().unwrap_or_default()) {
                return Err(LlmusageError::ConfigInvalid {
                    detail: "SSH test expired".into(),
                });
            }
            operation.finish()?;
        }
        writer
            .publish_host(&registrations, host, Some(true))
            .map_err(super::hosts::policy_error)
    })
}

pub(super) fn draft(
    registrations: &[Host],
    label: &str,
    ssh_target: &str,
    command: &str,
) -> std::result::Result<Host, RegistrationFailure> {
    let host_id = normalize_host_id(label);
    if label.trim() != label || label.len() > 128 || label.chars().any(char::is_control) {
        return Err(RegistrationFailure::known(
            LlmusageError::ConfigInvalid {
                detail: "Invalid SSH label.".into(),
            },
            RegistrationFact::InvalidLabel {},
        ));
    }
    validate_new_host_id_with_facts(registrations, &host_id)?;
    validate_ssh_target(ssh_target).map_err(|error| {
        if ssh_target.starts_with('-') {
            RegistrationFailure::known(
                error,
                RegistrationFact::SshTarget {
                    target: "…".into()
                },
            )
        } else {
            RegistrationFailure::known(error, RegistrationFact::InvalidTarget {})
        }
    })?;
    let command = if command.trim().is_empty() {
        "llmusage"
    } else {
        command
    };
    let host = Host {
        host_id,
        label: label.to_string(),
        transport: "ssh".to_string(),
        ssh_target: Some(ssh_target.to_string()),
        command: command.to_string(),
        added_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Nanos, true),
        last_contacted_at: None,
        last_error: None,
        import_watermark: None,
    };
    Ok(host)
}

pub(super) fn handshake(
    host: &Host,
    runner: &dyn RemoteCommandRunner,
) -> std::result::Result<HandshakeResponse, RegistrationFailure> {
    let command = &host.command;
    let ssh_target = host.ssh_target.as_deref().unwrap_or_default();
    let command_argv = split_remote_command(command);
    if command_argv.is_empty() {
        return Err(RegistrationFailure::known(
            LlmusageError::ConfigInvalid {
                detail: "remote command is empty".to_string(),
            },
            RegistrationFact::EmptyCommand {},
        ));
    }

    let mut version_argv = command_argv.clone();
    version_argv.push("--version".to_string());
    let version = runner.run(&RemoteCommandRequest {
        ssh_target: ssh_target.to_string(),
        argv: version_argv,
    })?;
    if version.status != 0 {
        return Err(RegistrationFailure::known(
            LlmusageError::ConfigInvalid {
                detail: format!(
                    "remote llmusage was not found or --version failed (exit {}){}",
                    version.status,
                    version.stderr_suffix()
                ),
            },
            RegistrationFact::Version {
                status: version.status,
                detail: version.stderr.trim().into(),
            },
        ));
    }

    let mut handshake_argv = command_argv;
    handshake_argv.push("remote".to_string());
    handshake_argv.push("handshake".to_string());
    let handshake_out = runner.run(&RemoteCommandRequest {
        ssh_target: ssh_target.to_string(),
        argv: handshake_argv,
    })?;
    if handshake_out.status != 0 {
        return Err(RegistrationFailure::known(
            LlmusageError::ConfigInvalid {
                detail: format!(
                    "remote handshake failed (exit {}){}",
                    handshake_out.status,
                    handshake_out.stderr_suffix()
                ),
            },
            RegistrationFact::Handshake {
                status: handshake_out.status,
                detail: handshake_out.stderr.trim().into(),
            },
        ));
    }
    let handshake = parse_handshake_stdout(&handshake_out.stdout)?;
    if handshake.shard_protocol != SHARD_PROTOCOL_VERSION {
        return Err(RegistrationFailure::known(
            protocol_mismatch_error(handshake.shard_protocol, handshake.schema_version),
            RegistrationFact::Protocol {
                remote: handshake.shard_protocol,
                schema: handshake.schema_version,
            },
        ));
    }

    Ok(handshake)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::AppPaths;
    use crate::remote::protocol::HandshakeResponse;
    use crate::remote::transport::{CommandOutput, ScriptedCommandRunner};
    use tempfile::TempDir;

    fn fenced_store() -> anyhow::Result<(tempfile::TempDir, Store, crate::store::WorkerLock)> {
        let temp = TempDir::new()?;
        let paths = AppPaths::with_root(temp.path().to_path_buf())?;
        let store = Store::new(&paths)?;
        let lock = store.acquire_worker_lock_with(
            std::time::Duration::from_secs(5),
            crate::store::HolderKind::Cli,
        )?;
        let fenced = lock.fenced_store();
        fenced.bootstrap()?;
        Ok((temp, fenced, lock))
    }

    fn ok_runner(handshake: HandshakeResponse) -> ScriptedCommandRunner {
        ScriptedCommandRunner {
            version: CommandOutput {
                status: 0,
                stdout: "llmusage 1.2.0\n".to_string(),
                stderr: String::new(),
            },
            handshake: CommandOutput {
                status: 0,
                stdout: serde_json::to_string(&handshake).expect("handshake json"),
                stderr: String::new(),
            },
        }
    }

    #[test]
    fn normalize_host_id_lowercases_and_replaces() {
        assert_eq!(normalize_host_id("Dev Box"), "dev-box");
        assert_eq!(normalize_host_id("gpu_1"), "gpu_1");
    }

    #[test]
    fn validate_new_host_id_rejects_empty_source_collision_and_duplicate() -> anyhow::Result<()> {
        let (_temp, store, _lock) = fenced_store()?;

        let empty = validate_new_host_id(&store, "").expect_err("empty host_id");
        assert!(
            matches!(empty, LlmusageError::ConfigInvalid { .. }),
            "{empty}"
        );

        let collision = validate_new_host_id(&store, "codex").expect_err("source collision");
        assert!(
            matches!(collision, LlmusageError::ConfigInvalid { .. }),
            "{collision}"
        );

        let host = Host {
            host_id: "devbox".to_string(),
            label: "devbox".to_string(),
            transport: "ssh".to_string(),
            ssh_target: Some("me@devbox".to_string()),
            command: "llmusage".to_string(),
            added_at: crate::util::now_utc(),
            last_contacted_at: None,
            last_error: None,
            import_watermark: None,
        };
        store.hosts().upsert(&host)?;
        let duplicate = validate_new_host_id(&store, "devbox").expect_err("duplicate host");
        assert!(
            matches!(duplicate, LlmusageError::ConfigInvalid { .. }),
            "{duplicate}"
        );
        Ok(())
    }

    #[test]
    fn add_rejects_missing_remote_binary() -> anyhow::Result<()> {
        let (_temp, store, _lock) = fenced_store()?;
        let runner = ScriptedCommandRunner {
            version: CommandOutput {
                status: 127,
                stdout: String::new(),
                stderr: "bash: llmusage: command not found".to_string(),
            },
            handshake: CommandOutput {
                status: 0,
                stdout: String::new(),
                stderr: String::new(),
            },
        };
        let err = register_remote_host(&store, "devbox", "me@devbox", "llmusage", &runner)
            .expect_err("missing binary");
        assert!(err.to_string().contains("not found"), "{err}");
        assert_eq!(store.hosts().list()?.len(), 1);
        Ok(())
    }

    #[test]
    fn add_rejects_protocol_mismatch_and_allows_schema_skew() -> anyhow::Result<()> {
        let (_temp, store, _lock) = fenced_store()?;
        let mismatch = ok_runner(HandshakeResponse {
            shard_protocol: 99,
            schema_version: 22,
            llmusage_version: "0.9.0".to_string(),
        });
        let err = register_remote_host(&store, "devbox", "me@devbox", "llmusage", &mismatch)
            .expect_err("protocol");
        let text = err.to_string();
        assert!(
            text.contains(&format!("local={SHARD_PROTOCOL_VERSION}")),
            "{text}"
        );
        assert!(text.contains("remote=99"), "{text}");
        assert_eq!(store.hosts().list()?.len(), 1);

        let schema_skew = ok_runner(HandshakeResponse {
            shard_protocol: SHARD_PROTOCOL_VERSION,
            schema_version: latest_schema_for_test() + 7,
            llmusage_version: "9.9.9".to_string(),
        });
        register_remote_host(&store, "devbox", "me@devbox", "llmusage", &schema_skew)?;
        assert!(store.hosts().get_by_label("devbox")?.is_some());
        Ok(())
    }

    fn latest_schema_for_test() -> u32 {
        crate::store::latest_schema_version()
    }

    #[test]
    fn add_rejects_option_like_ssh_target() -> anyhow::Result<()> {
        let (_temp, store, _lock) = fenced_store()?;
        struct ProbeForbiddenRunner;
        impl RemoteCommandRunner for ProbeForbiddenRunner {
            fn run(&self, request: &RemoteCommandRequest) -> Result<CommandOutput> {
                panic!(
                    "option-like ssh_target must not reach probes: {:?}",
                    request.ssh_target
                );
            }
        }
        for target in ["-o", "-oProxyCommand=bash -c id"] {
            let err =
                register_remote_host(&store, "devbox", target, "llmusage", &ProbeForbiddenRunner)
                    .expect_err(target);
            assert!(
                matches!(err, LlmusageError::ConfigInvalid { .. }),
                "{target}: {err}"
            );
            let text = err.to_string();
            assert!(text.contains("must not start with '-'"), "{target}: {text}");
        }
        assert_eq!(store.hosts().list()?.len(), 1);
        Ok(())
    }

    #[test]
    fn add_rejects_host_id_collision_with_source_or_existing_host() -> anyhow::Result<()> {
        let (_temp, store, _lock) = fenced_store()?;
        let runner = ok_runner(HandshakeResponse::local());
        let err = register_remote_host(&store, "codex", "me@devbox", "llmusage", &runner)
            .expect_err("source name");
        assert!(err.to_string().contains("source name"), "{err}");

        let err = register_remote_host(&store, "local", "me@devbox", "llmusage", &runner)
            .expect_err("local");
        assert!(err.to_string().contains("already registered"), "{err}");
        assert_eq!(store.hosts().list()?.len(), 1);
        Ok(())
    }
}
