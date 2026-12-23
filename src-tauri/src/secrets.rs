//! Secret storage: credentials live in the macOS Keychain, never in SQLite.
use rusqlite::{Connection, OptionalExtension, params};

pub(crate) const DADATA_SERVICE: &str = "Barabachka.DaData";
pub(crate) const DADATA_ACCOUNT: &str = "dadata-token";
pub(crate) const DADATA_SETTING_KEY: &str = "dadata-token";
pub(crate) const ZVENO_SERVICE: &str = "Barabachka.ZvenoAI";
pub(crate) const ZVENO_ACCOUNT: &str = "api-key";
pub(crate) const ZVENO_SETTING_KEY: &str = "zveno-api-key";

pub(crate) trait SecretStore {
    fn get(&self, service: &str, account: &str) -> Result<Option<String>, String>;
    fn set(&self, service: &str, account: &str, value: &str) -> Result<(), String>;
    fn delete(&self, service: &str, account: &str) -> Result<(), String>;
}

#[cfg(target_os = "macos")]
pub(crate) struct KeychainStore;

#[cfg(target_os = "macos")]
impl SecretStore for KeychainStore {
    fn get(&self, service: &str, account: &str) -> Result<Option<String>, String> {
        match security_framework::passwords::get_generic_password(service, account) {
            Ok(bytes) => String::from_utf8(bytes)
                .map(Some)
                .map_err(|e| e.to_string()),
            Err(e) if e.code() == -25300 => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    fn set(&self, service: &str, account: &str, value: &str) -> Result<(), String> {
        security_framework::passwords::set_generic_password(service, account, value.as_bytes())
            .map_err(|e| e.to_string())
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), String> {
        match security_framework::passwords::delete_generic_password(service, account) {
            Ok(()) => Ok(()),
            Err(e) if e.code() == -25300 => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

#[cfg(target_os = "windows")]
mod windows_credentials {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_NOT_FOUND};
    use windows_sys::Win32::Security::Credentials::{
        CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_MAX_CREDENTIAL_BLOB_SIZE,
        CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
    };

    fn target_name(service: &str, account: &str) -> Result<Vec<u16>, String> {
        if service.trim().is_empty() || account.trim().is_empty() {
            return Err("Некорректное имя записи хранилища секретов".into());
        }
        let name = format!("Barabachka:{service}:{account}");
        let mut wide: Vec<u16> = name.encode_utf16().collect();
        if wide.len() > 16_384 {
            return Err("Слишком длинное имя записи хранилища секретов".into());
        }
        wide.push(0);
        Ok(wide)
    }

    fn error_code() -> u32 {
        unsafe { GetLastError() }
    }

    pub(super) fn get(service: &str, account: &str) -> Result<Option<String>, String> {
        let target = target_name(service, account)?;
        let mut credential: *mut CREDENTIALW = std::ptr::null_mut();
        let ok = unsafe {
            CredReadW(
                target.as_ptr(),
                CRED_TYPE_GENERIC,
                0,
                &mut credential,
            )
        };
        if ok == 0 {
            let code = error_code();
            return if code == ERROR_NOT_FOUND {
                Ok(None)
            } else {
                Err(format!("Windows Credential Manager: ошибка чтения ({code})"))
            };
        }
        if credential.is_null() {
            return Err("Windows Credential Manager: пустой ответ".into());
        }
        let result = (|| {
            let entry = unsafe { &*credential };
            if entry.CredentialBlobSize == 0 || entry.CredentialBlob.is_null() {
                return Ok(String::new());
            }
            let bytes = unsafe {
                std::slice::from_raw_parts(entry.CredentialBlob, entry.CredentialBlobSize as usize)
            };
            String::from_utf8(bytes.to_vec())
                .map_err(|_| "Windows Credential Manager: повреждённое значение".to_string())
        })();
        unsafe { CredFree(credential as *const std::ffi::c_void) };
        result.map(Some)
    }

    pub(super) fn set(service: &str, account: &str, value: &str) -> Result<(), String> {
        let mut target = target_name(service, account)?;
        let bytes = value.as_bytes();
        if bytes.len() > CRED_MAX_CREDENTIAL_BLOB_SIZE as usize {
            return Err("Слишком длинный секрет для Windows Credential Manager".into());
        }
        let mut user: Vec<u16> = account.encode_utf16().collect();
        user.push(0);
        let credential = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: target.as_mut_ptr(),
            CredentialBlobSize: bytes.len() as u32,
            CredentialBlob: bytes.as_ptr() as *mut u8,
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            UserName: user.as_mut_ptr(),
            ..Default::default()
        };
        let ok = unsafe { CredWriteW(&credential, 0) };
        if ok == 0 {
            let code = error_code();
            return Err(format!("Windows Credential Manager: ошибка записи ({code})"));
        }
        Ok(())
    }

    pub(super) fn delete(service: &str, account: &str) -> Result<(), String> {
        let target = target_name(service, account)?;
        let ok = unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) };
        if ok == 0 {
            let code = error_code();
            if code != ERROR_NOT_FOUND {
                return Err(format!("Windows Credential Manager: ошибка удаления ({code})"));
            }
        }
        Ok(())
    }
}

#[cfg(target_os = "windows")]
pub(crate) struct KeychainStore;

#[cfg(target_os = "windows")]
impl SecretStore for KeychainStore {
    fn get(&self, service: &str, account: &str) -> Result<Option<String>, String> {
        windows_credentials::get(service, account)
    }

    fn set(&self, service: &str, account: &str, value: &str) -> Result<(), String> {
        windows_credentials::set(service, account, value)
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), String> {
        windows_credentials::delete(service, account)
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub(crate) struct KeychainStore;

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
impl SecretStore for KeychainStore {
    fn get(&self, _service: &str, _account: &str) -> Result<Option<String>, String> {
        Ok(None)
    }

    fn set(&self, _service: &str, _account: &str, _value: &str) -> Result<(), String> {
        Err("Хранение секретов требует системного хранилища (macOS Keychain или Windows Credential Manager)".into())
    }

    fn delete(&self, _service: &str, _account: &str) -> Result<(), String> {
        Ok(())
    }
}

/// Idempotently moves a legacy SQLite DaData token into the Keychain.
///
/// The legacy row is deleted only after the stored value has been read back
/// successfully. An existing keychain value is preserved and verified by reading.
pub(crate) fn migrate_dadata_token(
    db: &Connection,
    store: &dyn SecretStore,
) -> Result<bool, String> {
    let legacy: Option<String> = db
        .query_row(
            "SELECT payload FROM settings WHERE key=?1",
            params![DADATA_SETTING_KEY],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let Some(legacy) = legacy else {
        return Ok(false);
    };
    let legacy = legacy.trim().to_string();
    if legacy.is_empty() {
        db.execute(
            "DELETE FROM settings WHERE key=?1",
            params![DADATA_SETTING_KEY],
        )
        .map_err(|e| e.to_string())?;
        return Ok(false);
    }
    let existing = store.get(DADATA_SERVICE, DADATA_ACCOUNT)?;
    match existing {
        Some(value) if !value.trim().is_empty() => {
            // Verify the existing key can actually be read before dropping legacy.
            if value.trim() != legacy {
                log::info!("DaData: Keychain key takes precedence over legacy SQLite value");
            }
        }
        _ => {
            store.set(DADATA_SERVICE, DADATA_ACCOUNT, &legacy)?;
            let read_back = store.get(DADATA_SERVICE, DADATA_ACCOUNT)?;
            if read_back.as_deref().map(str::trim) != Some(legacy.as_str()) {
                return Err("Не удалось проверить ключ DaData в Keychain".into());
            }
        }
    }
    db.execute(
        "DELETE FROM settings WHERE key=?1",
        params![DADATA_SETTING_KEY],
    )
    .map_err(|e| e.to_string())?;
    Ok(true)
}

pub(crate) fn read_dadata_token(
    db: &Connection,
    store: &dyn SecretStore,
) -> Result<Option<String>, String> {
    migrate_dadata_token(db, store)?;
    Ok(store
        .get(DADATA_SERVICE, DADATA_ACCOUNT)?
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty()))
}

pub(crate) fn validate_dadata_token(token: &str) -> Result<String, String> {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return Err("Введите ключ DaData".into());
    }
    if !trimmed.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err("Некорректный ключ DaData".into());
    }
    Ok(trimmed.to_string())
}

pub(crate) fn read_zveno_token(store: &dyn SecretStore) -> Result<Option<String>, String> {
    Ok(store.get(ZVENO_SERVICE, ZVENO_ACCOUNT)?.map(|v| v.trim().to_string()).filter(|v| !v.is_empty()))
}

pub(crate) fn validate_zveno_token(token: &str) -> Result<String, String> {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return Err("Введите API-ключ Zveno.ai".into());
    }
    if trimmed.len() > 512 || !trimmed.chars().all(|c| c.is_ascii_graphic()) {
        return Err("Некорректный API-ключ Zveno.ai".into());
    }
    Ok(trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;

    struct MockStore {
        values: RefCell<HashMap<(String, String), String>>,
        fail_set: bool,
        reads: RefCell<usize>,
    }

    impl MockStore {
        fn new() -> Self {
            Self {
                values: RefCell::new(HashMap::new()),
                fail_set: false,
                reads: RefCell::new(0),
            }
        }
        fn with(service: &str, account: &str, value: &str) -> Self {
            let store = Self::new();
            store
                .values
                .borrow_mut()
                .insert((service.into(), account.into()), value.into());
            store
        }
    }

    impl SecretStore for MockStore {
        fn get(&self, service: &str, account: &str) -> Result<Option<String>, String> {
            *self.reads.borrow_mut() += 1;
            Ok(self
                .values
                .borrow()
                .get(&(service.into(), account.into()))
                .cloned())
        }
        fn set(&self, service: &str, account: &str, value: &str) -> Result<(), String> {
            if self.fail_set {
                return Err("mock set failure".into());
            }
            self.values.borrow_mut().insert(
                (service.into(), account.into()),
                value.into(),
            );
            Ok(())
        }
        fn delete(&self, service: &str, account: &str) -> Result<(), String> {
            self.values
                .borrow_mut()
                .remove(&(service.into(), account.into()));
            Ok(())
        }
    }

    fn db_with_legacy() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE settings(key TEXT PRIMARY KEY,payload TEXT NOT NULL);")
            .unwrap();
        db.execute(
            "INSERT INTO settings VALUES(?1,?2)",
            params![DADATA_SETTING_KEY, "legacyToken123"],
        )
        .unwrap();
        db
    }

    fn legacy_present(db: &Connection) -> bool {
        db.query_row(
            "SELECT EXISTS(SELECT 1 FROM settings WHERE key=?1)",
            params![DADATA_SETTING_KEY],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
            != 0
    }

    #[test]
    fn migration_moves_legacy_token_and_is_idempotent() {
        let db = db_with_legacy();
        let store = MockStore::new();
        assert_eq!(migrate_dadata_token(&db, &store).unwrap(), true);
        assert_eq!(
            store
                .values
                .borrow()
                .get(&(DADATA_SERVICE.into(), DADATA_ACCOUNT.into()))
                .map(String::as_str),
            Some("legacyToken123")
        );
        assert!(!legacy_present(&db));
        assert_eq!(migrate_dadata_token(&db, &store).unwrap(), false);
        assert_eq!(*store.reads.borrow(), 2);
        assert_eq!(read_dadata_token(&db, &store).unwrap().as_deref(), Some("legacyToken123"));
    }

    #[test]
    fn migration_keeps_existing_keychain_value() {
        let db = db_with_legacy();
        let store = MockStore::with(DADATA_SERVICE, DADATA_ACCOUNT, "keychainToken");
        assert_eq!(migrate_dadata_token(&db, &store).unwrap(), true);
        assert_eq!(
            store
                .values
                .borrow()
                .get(&(DADATA_SERVICE.into(), DADATA_ACCOUNT.into()))
                .map(String::as_str),
            Some("keychainToken")
        );
        assert!(!legacy_present(&db));
    }

    #[test]
    fn migration_does_not_delete_legacy_when_store_write_fails() {
        let db = db_with_legacy();
        let mut store = MockStore::new();
        store.fail_set = true;
        assert!(migrate_dadata_token(&db, &store).is_err());
        assert!(legacy_present(&db));

        let mut mismatching = MockStore::with(DADATA_SERVICE, DADATA_ACCOUNT, "other");
        mismatching.fail_set = true;
        // Existing key path should not write; it only verifies by reading.
        assert_eq!(migrate_dadata_token(&db, &mismatching).unwrap(), true);
    }

    #[test]
    fn token_validation_rejects_unsafe_values() {
        assert!(validate_dadata_token("   ").is_err());
        assert!(validate_dadata_token("abc\r\nX-Test: 1").is_err());
        assert_eq!(validate_dadata_token(" abc123 ").unwrap(), "abc123");
    }

    #[test]
    fn zveno_token_uses_secret_store_and_validates_input() {
        let store = MockStore::new();
        assert_eq!(read_zveno_token(&store).unwrap(), None);
        let token = validate_zveno_token(" sk-zveno-test_123 ").unwrap();
        store.set(ZVENO_SERVICE, ZVENO_ACCOUNT, &token).unwrap();
        assert_eq!(read_zveno_token(&store).unwrap().as_deref(), Some("sk-zveno-test_123"));
        store.delete(ZVENO_SERVICE, ZVENO_ACCOUNT).unwrap();
        assert_eq!(read_zveno_token(&store).unwrap(), None);
        assert!(validate_zveno_token("  ").is_err());
        assert!(validate_zveno_token("bad\r\nHeader: x").is_err());
        assert!(validate_zveno_token("ключ").is_err());
    }
}
