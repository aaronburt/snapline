use snapline_core::ports::{SecretError, SecretStore};
use snapline_core::secret::{Secret, SecretKey};

#[derive(Debug, Default, Clone, Copy)]
pub struct LinuxSecretStore;

impl LinuxSecretStore {
    pub const fn new() -> Self {
        Self
    }
}

const APPLICATION: &str = "snapline";

fn attributes(key: &SecretKey) -> [(&'static str, String); 3] {
    [
        ("application", APPLICATION.to_owned()),
        ("destination", key.dest_id().to_owned()),
        ("field", key.field().to_owned()),
    ]
}

fn log(action: &str, error: &oo7::Error) {
    tracing::warn!(%error, "the secret service could not {action} a credential");
}

impl SecretStore for LinuxSecretStore {
    fn get(&self, key: &SecretKey) -> Result<Option<Secret>, SecretError> {
        pollster::block_on(async {
            let keyring = oo7::Keyring::new().await.map_err(|error| {
                log("open the keyring to read", &error);
                SecretError::Read
            })?;
            let items = keyring
                .search_items(&attributes(key))
                .await
                .map_err(|error| {
                    log("search for", &error);
                    SecretError::Read
                })?;
            let Some(item) = items.into_iter().next() else {
                return Ok(None);
            };
            let secret = item.secret().await.map_err(|error| {
                log("read", &error);
                SecretError::Read
            })?;
            Ok(Some(Secret::from_bytes(secret.as_bytes())))
        })
    }

    fn put(&self, key: &SecretKey, value: &Secret) -> Result<(), SecretError> {
        pollster::block_on(async {
            let keyring = oo7::Keyring::new().await.map_err(|error| {
                log("open the keyring to save", &error);
                SecretError::Write
            })?;
            keyring
                .create_item(
                    &format!("SnapLine {}", key.target()),
                    &attributes(key),
                    value.expose(),
                    true,
                )
                .await
                .map_err(|error| {
                    log("save", &error);
                    SecretError::Write
                })
        })
    }

    fn delete(&self, key: &SecretKey) -> Result<(), SecretError> {
        pollster::block_on(async {
            let keyring = oo7::Keyring::new().await.map_err(|error| {
                log("open the keyring to delete", &error);
                SecretError::Delete
            })?;
            keyring.delete(&attributes(key)).await.map_err(|error| {
                log("delete", &error);
                SecretError::Delete
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_is_looked_up_by_application_destination_and_field() {
        let key = SecretKey::new("s3", "secret_access_key").expect("key");
        let attributes = attributes(&key);
        assert_eq!(attributes[0], ("application", "snapline".to_owned()));
        assert_eq!(attributes[1], ("destination", "s3".to_owned()));
        assert_eq!(attributes[2], ("field", "secret_access_key".to_owned()));
    }
}
