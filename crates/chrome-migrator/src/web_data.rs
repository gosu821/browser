use std::{collections::BTreeMap, path::Path};

use browser_store::{AddressProfile, AutofillEntry, SearchEngine, Store};
use rusqlite::Connection;
use serde_json::Value;

use crate::{Result, database};

/// Mã `FieldType` của Chromium và token `autocomplete` HTML tương ứng.
const FIELD_TYPES: [(i64, &str); 13] = [
    (3, "given-name"),
    (4, "additional-name"),
    (5, "family-name"),
    (7, "name"),
    (9, "email"),
    (14, "tel"),
    (30, "address-line1"),
    (31, "address-line2"),
    (33, "address-level2"),
    (34, "address-level1"),
    (35, "postal-code"),
    (36, "country"),
    (77, "street-address"),
];
const COMPANY: (i64, &str) = (60, "organization");

/// Nhập giá trị biểu mẫu và hồ sơ địa chỉ. Thẻ thanh toán được cố ý bỏ qua.
pub fn import_autofill(file: &Path, store: &Store) -> Result<usize> {
    let web_data = database::open(file)?;
    let mut imported = 0;
    if database::has_table(&web_data, "autofill")? {
        let mut statement =
            web_data.prepare("SELECT name, value, count, date_last_used FROM autofill")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            store.import_autofill_entry(&AutofillEntry {
                field: row.get(0)?,
                value: row.get(1)?,
                use_count: row.get(2)?,
                // Riêng bảng này Chrome dùng giây Unix.
                last_used_ms: row.get::<_, i64>(3)?.saturating_mul(1000),
            })?;
            imported += 1;
        }
    }
    let profiles = read_address_profiles(&web_data)?;
    for (guid, fields) in &profiles {
        store.save_address_profile(&AddressProfile {
            guid: guid.clone(),
            fields: fields.clone(),
        })?;
    }
    Ok(imported + profiles.len())
}

type Profiles = BTreeMap<String, BTreeMap<String, String>>;

fn read_address_profiles(web_data: &Connection) -> Result<Profiles> {
    let mut profiles = Profiles::new();
    let mut add = |guid: String, token: &str, value: Option<String>| {
        if let Some(value) = value.filter(|value| !value.is_empty()) {
            profiles
                .entry(guid)
                .or_default()
                .insert(token.to_owned(), value);
        }
    };

    for table in [
        "address_type_tokens",
        "local_addresses_type_tokens",
        "contact_info_type_tokens",
    ] {
        if !database::has_table(web_data, table)? {
            continue;
        }
        let mut statement = web_data.prepare(&format!("SELECT guid, type, value FROM {table}"))?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let kind: i64 = row.get(1)?;
            let token = FIELD_TYPES
                .iter()
                .chain([&COMPANY])
                .find(|(code, _)| *code == kind);
            if let Some((_, token)) = token {
                add(row.get(0)?, token, row.get(2)?);
            }
        }
    }

    // Cấu trúc trước Chrome 112.
    for (table, column, token) in [
        ("autofill_profiles", "company_name", "organization"),
        ("autofill_profiles", "street_address", "street-address"),
        ("autofill_profiles", "city", "address-level2"),
        ("autofill_profiles", "state", "address-level1"),
        ("autofill_profiles", "zipcode", "postal-code"),
        ("autofill_profiles", "country_code", "country"),
        ("autofill_profile_names", "first_name", "given-name"),
        ("autofill_profile_names", "last_name", "family-name"),
        ("autofill_profile_names", "full_name", "name"),
        ("autofill_profile_emails", "email", "email"),
        ("autofill_profile_phones", "number", "tel"),
    ] {
        if !database::has_column(web_data, table, column)? {
            continue;
        }
        let mut statement = web_data.prepare(&format!("SELECT guid, {column} FROM {table}"))?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            add(row.get(0)?, token, row.get(1)?);
        }
    }
    Ok(profiles)
}

pub fn import_search_engines(file: &Path, store: &Store) -> Result<usize> {
    let web_data = database::open(file)?;
    if !database::has_table(&web_data, "keywords")? {
        return Ok(0);
    }
    let mut statement = web_data.prepare("SELECT short_name, keyword, url FROM keywords")?;
    let mut rows = statement.query([])?;
    let mut imported = 0;
    while let Some(row) = rows.next()? {
        let engine = search_engine(row.get(0)?, row.get(1)?, &row.get::<_, String>(2)?);
        imported += usize::from(store.import_search_engine(&engine)?);
    }
    Ok(imported)
}

/// Công cụ tìm kiếm mặc định nằm trong `Preferences` hoặc `Secure Preferences`.
pub fn default_search_engine(preferences: &[Value]) -> Option<SearchEngine> {
    preferences.iter().find_map(|preferences| {
        let data = &preferences["default_search_provider_data"]["template_url_data"];
        let text = |key: &str| data[key].as_str().map(str::to_owned);
        let engine = search_engine(text("short_name")?, text("keyword")?, &text("url")?);
        engine.is_valid().then_some(engine)
    })
}

/// Mẫu URL của Chrome có các biến riêng như `{google:baseURL}`; chỉ giữ `{searchTerms}`.
fn search_engine(name: String, keyword: String, template: &str) -> SearchEngine {
    let template = template
        .replace("{google:baseURL}", "https://www.google.com/")
        .replace("{inputEncoding}", "UTF-8");
    let mut url_template = String::with_capacity(template.len());
    let mut rest = template.as_str();
    while let Some(start) = rest.find('{') {
        let Some(length) = rest[start..].find('}') else {
            break;
        };
        let variable = &rest[start..=start + length];
        url_template.push_str(&rest[..start]);
        if variable == "{searchTerms}" {
            url_template.push_str(variable);
        }
        rest = &rest[start + length + 1..];
    }
    url_template.push_str(rest);
    SearchEngine {
        name,
        keyword,
        url_template,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chrome_templates_are_reduced_to_search_terms() {
        let engine = search_engine(
            "Google".into(),
            "google.com".into(),
            "{google:baseURL}search?q={searchTerms}&{google:RLZ}ie={inputEncoding}",
        );
        assert_eq!(
            engine.url_template,
            "https://www.google.com/search?q={searchTerms}&ie=UTF-8"
        );
        assert!(engine.is_valid());
    }
}
