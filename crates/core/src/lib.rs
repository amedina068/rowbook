//! Core of Rowbook: drivers, SQL generation, and staged changes. This crate has no UI code.

pub mod agents;
pub mod changes;
pub mod config;
pub mod conflicts;
pub mod driver;
pub mod error;
pub mod export;
pub mod filter;
pub mod history;
pub mod import;
pub mod mcp;
pub mod queries;
pub mod secrets;
pub mod sql;
mod tls;
mod tunnel;
pub mod types;

pub use changes::{ChangeSet, NewValue};
pub use config::{
    ConnectionColor, ConnectionConfig, ConnectionStore, SafeMode, SshConfig, TlsMode,
};
pub use conflicts::{Conflict, ConflictCell, RowCheck};
pub use driver::{Connection, connect};
pub use error::{Error, Result};
pub use filter::{Filter, FilterOp, Sort, TableQuery};
pub use history::{HistoryEntry, Outcome};
pub use queries::{LastItem, QueryStore, SavedQuery};
pub use types::{
    ColumnInfo, Databases, DbObject, Dialect, ForeignKey, IndexInfo, ObjectKind, ResultSet,
    TableRef, Value,
};
pub use uuid::Uuid;
