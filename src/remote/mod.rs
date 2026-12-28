//! SSH shard transport and local import of remote `SyncShard` streams.
//!
//! This module must not depend on `crate::commands`. CLI wiring lives in
//! `src/commands/remote.rs`.

pub(crate) mod diagnostic;
mod hosts;
pub mod importer;
pub mod protocol;
pub mod register;
pub mod transport;

pub(crate) use hosts::retire_host;
pub use hosts::{HostIssue, ManagedHosts, TestedHost};
pub use importer::{IMPORT_WATERMARK_OVERLAP_HOURS, ImportOutcome, RemoteImporter};
pub use protocol::{
    HandshakeResponse, SHARD_PROTOCOL_VERSION, ShardDecoder, ShardRecord, encode_record,
    source_accounting_versions,
};
pub use register::{normalize_host_id, register_remote_host, validate_new_host_id};
pub use transport::SshOperation;
pub use transport::{
    CommandOutput, MemoryShardSource, RemoteCommandRequest, RemoteCommandRunner,
    ScriptedCommandRunner, ScriptedShardSource, ShardSession, ShardSource, SshCommandRunner,
    SshShardSource, split_remote_command,
};
