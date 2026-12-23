//! Core of Tablero: drivers, SQL generation, and staged changes. This crate has no UI code.

pub mod changes;
pub mod config;
pub mod driver;
pub mod error;
pub mod filter;
pub mod queries;
pub mod secrets;
pub mod sql;
mod tls;
mod tunnel;
pub mod types;

pub use changes::{ChangeSet, NewValue};
pub use config::{ConnectionConfig, ConnectionStore, SafeMode, SshConfig, TlsMode};
pub use driver::{Driver, connect};
pub use error::{Error, Result};
pub use filter::{Filter, FilterOp, Sort, TableQuery};
pub use queries::{QueryStore, SavedQuery};
pub use types::{ColumnInfo, DbObject, Dialect, ObjectKind, ResultSet, TableRef, Value};
pub use uuid::Uuid;
