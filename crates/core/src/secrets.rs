//! Passwords live in the system keychain. The connection file never contains them.

use keyring::v1::{Entry, Error as KeyringError};

use crate::{ConnectionConfig, Error, Result};

const SERVICE: &str = "dev.rowbook.app";

/// The name of the entry contains the server. If a program changes the address in the connection
/// file, Rowbook does not find the password, and cannot send it to the wrong server.
fn account(connection: &ConnectionConfig) -> String {
    let ConnectionConfig {
        id,
        dialect,
        host,
        port,
        user,
        tls,
        ssh,
        ..
    } = connection;
    serde_json::to_string(&(id, dialect, host, port, user, tls, ssh)).expect("the parts are JSON")
}

fn entry(connection: &ConnectionConfig) -> Result<Entry> {
    Entry::new(SERVICE, &account(connection)).map_err(keychain_error)
}

/// `true` if the two connections use the same password.
pub fn is_same(a: &ConnectionConfig, b: &ConnectionConfig) -> bool {
    account(a) == account(b)
}

fn keychain_error(error: KeyringError) -> Error {
    Error::Keychain(error.to_string())
}

pub fn load(connection: &ConnectionConfig) -> Result<Option<String>> {
    match entry(connection)?.get_password() {
        Ok(password) => Ok(Some(password)),
        Err(KeyringError::NoEntry) => Ok(None),
        Err(error) => Err(keychain_error(error)),
    }
}

/// An empty password removes the entry.
pub fn save(connection: &ConnectionConfig, password: &str) -> Result<()> {
    if password.is_empty() {
        return remove(connection);
    }
    entry(connection)?
        .set_password(password)
        .map_err(keychain_error)
}

pub fn remove(connection: &ConnectionConfig) -> Result<()> {
    match entry(connection)?.delete_credential() {
        Ok(()) | Err(KeyringError::NoEntry) => Ok(()),
        Err(error) => Err(keychain_error(error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Dialect, TlsMode};

    #[test]
    fn a_password_belongs_to_one_server() {
        let saved = ConnectionConfig::new(Dialect::Postgres);
        let change = |change: fn(&mut ConnectionConfig)| {
            let mut config = saved.clone();
            change(&mut config);
            is_same(&saved, &config)
        };
        assert!(change(|c| c.name = "New name".into()));
        assert!(change(|c| c.database = "other".into()));
        assert!(!change(|c| c.host = "example.com".into()));
        assert!(!change(|c| c.port = 1));
        assert!(!change(|c| c.tls = TlsMode::Disabled));
        assert!(!change(|c| c.ssh = Some(Default::default())));
    }

    /// This test writes to the real keychain, so it runs only if the variable is set.
    #[test]
    fn a_password_survives_a_round_trip() {
        if std::env::var_os("ROWBOOK_TEST_KEYCHAIN").is_none() {
            eprintln!("skipped: set ROWBOOK_TEST_KEYCHAIN to run this test");
            return;
        }
        let id = &ConnectionConfig::new(Dialect::Postgres);
        assert_eq!(load(id).unwrap(), None);
        save(id, "p@ss ñ").unwrap();
        assert_eq!(load(id).unwrap().as_deref(), Some("p@ss ñ"));
        save(id, "new").unwrap();
        assert_eq!(load(id).unwrap().as_deref(), Some("new"));
        save(id, "").unwrap();
        assert_eq!(load(id).unwrap(), None);
        remove(id).unwrap();
    }
}
