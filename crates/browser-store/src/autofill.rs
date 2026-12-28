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

    /// Giá trị hay dùng nhất của mỗi ô nhập liệu.
    pub fn autofill_entries(&self, limit: usize) -> Result<Vec<AutofillEntry>> {
        let mut statement = self.connection.prepare_cached(
            "SELECT field, value, use_count, last_used_ms FROM autofill_entries
             ORDER BY use_count DESC, last_used_ms DESC LIMIT ?1",
        )?;
        let rows = statement.query_map([limit as i64], |row| {
            Ok(AutofillEntry {
                field: row.get(0)?,
                value: row.get(1)?,
                use_count: row.get(2)?,
                last_used_ms: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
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
        store.save_address_profile(&profile).unwrap();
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
        assert_eq!(store.autofill_entries(10).unwrap()[0].use_count, 3);
    }
}
