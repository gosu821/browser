use std::collections::BTreeMap;

use rusqlite::params;
use serde::Serialize;

use crate::{Result, Store, StoreError};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutofillEntry {
    /// Tên ô nhập liệu trong HTML.
    pub field: String,
    pub value: String,
    pub use_count: i64,
    pub last_used_ms: i64,
}

/// Một hồ sơ địa chỉ. Khóa của `fields` là token `autocomplete` chuẩn HTML
/// (`name`, `email`, `tel`, `street-address`...), nên điền biểu mẫu được trực tiếp.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AddressProfile {
    pub guid: String,
    pub fields: BTreeMap<String, String>,
}

impl Store {
    pub fn import_autofill_entry(&self, entry: &AutofillEntry) -> Result<()> {
        self.connection
            .prepare_cached(
                "INSERT INTO autofill_entries (field, value, use_count, last_used_ms)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (field, value) DO UPDATE SET
                     use_count = MAX(use_count, excluded.use_count),
                     last_used_ms = MAX(last_used_ms, excluded.last_used_ms)",
            )?
            .execute(params![
                entry.field,
                entry.value,
                entry.use_count,
                entry.last_used_ms
            ])?;
        Ok(())
    }

    pub fn autofill_entry_count(&self) -> Result<usize> {
        let count: i64 =
            self.connection
                .query_row("SELECT COUNT(*) FROM autofill_entries", [], |row| {
                    row.get(0)
                })?;
        Ok(count as usize)
    }

    pub fn save_address_profile(&self, profile: &AddressProfile) -> Result<()> {
        self.connection.execute(
            "INSERT INTO address_profiles (guid, fields) VALUES (?1, ?2)
             ON CONFLICT (guid) DO UPDATE SET fields = excluded.fields",
            params![profile.guid, serde_json::to_string(&profile.fields)?],
        )?;
        Ok(())
    }

    pub fn address_profiles(&self) -> Result<Vec<AddressProfile>> {
        let mut statement = self
            .connection
            .prepare_cached("SELECT guid, fields FROM address_profiles")?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        rows.map(|row| {
            let (guid, fields) = row?;
            Ok(AddressProfile {
                guid,
                fields: serde_json::from_str(&fields)?,
            })
        })
        .collect()
    }

    pub fn has_address_profiles(&self) -> Result<bool> {
        Ok(self
            .connection
            .prepare_cached("SELECT EXISTS (SELECT 1 FROM address_profiles)")?
            .query_row([], |row| row.get(0))?)
    }

    pub fn remove_address_profile(&self, guid: &str) -> Result<()> {
        let removed = self
            .connection
            .execute("DELETE FROM address_profiles WHERE guid = ?1", [guid])?;
        if removed == 0 {
            Err(StoreError::NotFound)
        } else {
            Ok(())
        }
    }

    pub fn clear_autofill(&self) -> Result<()> {
        self.connection
            .execute_batch("DELETE FROM autofill_entries; DELETE FROM address_profiles;")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_and_entries_round_trip() {
        let store = Store::open_in_memory().unwrap();
        let profile = AddressProfile {
            guid: "g1".into(),
            fields: BTreeMap::from([("email".into(), "an@a.vn".into())]),
        };
        assert!(!store.has_address_profiles().unwrap());
        store.save_address_profile(&profile).unwrap();
        assert!(store.has_address_profiles().unwrap());
        assert_eq!(store.address_profiles().unwrap(), [profile]);

        let mut entry = AutofillEntry {
            field: "email".into(),
            value: "an@a.vn".into(),
            use_count: 3,
            last_used_ms: 5,
        };
        store.import_autofill_entry(&entry).unwrap();
        entry.use_count = 1;
        store.import_autofill_entry(&entry).unwrap();
        let use_count: i64 = store
            .connection
            .query_row("SELECT use_count FROM autofill_entries", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(use_count, 3);
    }

    #[test]
    fn counts_every_entry() {
        let store = Store::open_in_memory().unwrap();
        for index in 0..201 {
            store
                .import_autofill_entry(&AutofillEntry {
                    field: "email".into(),
                    value: index.to_string(),
                    use_count: 1,
                    last_used_ms: 1,
                })
                .unwrap();
        }
        assert_eq!(store.autofill_entry_count().unwrap(), 201);
    }
}
