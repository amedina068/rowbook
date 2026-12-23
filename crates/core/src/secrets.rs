//! Passwords live in the system keychain. The connection file never contains them.

use keyring::v1::{Entry, Error as KeyringError};
use uuid::Uuid;

use crate::{Error, Result};

const SERVICE: &str = "dev.tablero.app";

fn entry(connection: Uuid) -> Result<Entry> {
    Entry::new(SERVICE, &connection.to_string()).map_err(keychain_error)
}

fn keychain_error(error: KeyringError) -> Error {
    Error::Keychain(error.to_string())
}

pub fn load(connection: Uuid) -> Result<Option<String>> {
    match entry(connection)?.get_password() {
        Ok(password) => Ok(Some(password)),
        Err(KeyringError::NoEntry) => Ok(None),
        Err(error) => Err(keychain_error(error)),
    }
}

/// An empty password removes the entry.
pub fn save(connection: Uuid, password: &str) -> Result<()> {
    if password.is_empty() {
        return remove(connection);
    }
    entry(connection)?
        .set_password(password)
        .map_err(keychain_error)
}

pub fn remove(connection: Uuid) -> Result<()> {
    match entry(connection)?.delete_credential() {
        Ok(()) | Err(KeyringError::NoEntry) => Ok(()),
        Err(error) => Err(keychain_error(error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// This test writes to the real keychain, so it runs only if the variable is set.
    #[test]
    fn a_password_survives_a_round_trip() {
        if std::env::var_os("TABLERO_TEST_KEYCHAIN").is_none() {
            eprintln!("skipped: set TABLERO_TEST_KEYCHAIN to run this test");
            return;
        }
        let id = Uuid::new_v4();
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
