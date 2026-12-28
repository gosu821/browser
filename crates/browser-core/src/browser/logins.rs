use browser_store::{NewLogin, StoreError, login_origin, now_ms};
use serde_json::json;
use zeroize::Zeroizing;

use super::{Browser, Result};
use crate::CoreError;

/// Tài khoản vừa đăng nhập, đang chờ người dùng quyết định có lưu không.
pub struct LoginOffer {
    pub url: String,
    pub origin: String,
    pub username: String,
    password: Zeroizing<String>,
    /// Tài khoản đã được lưu với mật khẩu khác.
    pub is_update: bool,
}

/// Điền giá trị theo cách mà React, Vue... nhận ra, vì chúng theo dõi setter gốc của ô.
const SET_VALUE: &str = "const set = (input, value) => {
  Object.getOwnPropertyDescriptor(Object.getPrototypeOf(input), 'value').set.call(input, value);
  for (const type of ['input', 'change']) input.dispatchEvent(new Event(type, { bubbles: true }));
};";

fn fill_login_script(origin: &str, username: &str, password: &str) -> String {
    let data = json!({ "origin": origin, "username": username, "password": password });
    format!(
        "(({{ origin, username, password }}) => {{
  if (location.origin !== origin) return;
  {SET_VALUE}
  const visible = (input) => input.getClientRects().length > 0 && !input.disabled && !input.readOnly;
  const inputs = [...document.querySelectorAll('input')].filter(visible);
  const secret = inputs.find((input) => input.type === 'password');
  const isName = (input) => /^(text|email|tel)$/.test(input.type);
  const before = secret ? inputs.slice(0, inputs.indexOf(secret)).reverse() : inputs;
  const name = before.find(isName);
  if (name && username) set(name, username);
  if (secret) {{ set(secret, password); secret.focus(); }}
}})({data});"
    )
}

fn fill_address_script(fields: &serde_json::Value) -> String {
    format!(
        "((fields) => {{
  {SET_VALUE}
  const aliases = {{
    'given-name': /first.?name|given.?name/i, 'family-name': /last.?name|family.?name|surname/i,
    'name': /^(full.?)?name$|ho.?ten/i, 'email': /e.?mail/i, 'tel': /phone|mobile|^tel|dien.?thoai/i,
    'organization': /company|organi[sz]ation|cong.?ty/i, 'street-address': /^(street.?)?address$|dia.?chi/i,
    'address-line1': /address.?(line)?.?1/i, 'address-line2': /address.?(line)?.?2/i,
    'address-level2': /city|town|thanh.?pho/i, 'address-level1': /state|province|tinh/i,
    'postal-code': /zip|postal/i, 'country': /country|quoc.?gia/i,
  }};
  for (const input of document.querySelectorAll('input, textarea')) {{
    if (input.value || input.disabled || input.readOnly || !input.getClientRects().length) continue;
    if (!/^(text|email|tel|search|textarea)$/.test(input.type)) continue;
    const token = (input.autocomplete || '').split(' ').pop();
    const key = fields[token] !== undefined ? token
      : Object.keys(aliases).find((key) => fields[key] && (aliases[key].test(input.name) || aliases[key].test(input.id)));
    if (key) set(input, fields[key]);
  }}
}})({fields});"
    )
}

impl Browser {
    pub(super) fn offer_login(
        &mut self,
        page_url: &str,
        username: String,
        password: String,
    ) -> Result {
        let password = Zeroizing::new(password);
        let store = &self.profile.store;
        if self.profile.incognito
            || !self.settings.offer_to_save_passwords
            || store.is_login_excluded(page_url)?
        {
            return Ok(());
        }
        let Some(origin) = login_origin(page_url) else {
            return Ok(());
        };
        let known = store.find_login(&origin, &username)?;
        if let Some(id) = known {
            store.touch_login(id, now_ms())?;
            let saved = store.reveal_login(&self.profile.vault, id)?;
            if *saved.password == *password {
                return Ok(());
            }
        }
        self.login_offer = Some(LoginOffer {
            url: page_url.to_owned(),
            origin,
            username,
            password,
            is_update: known.is_some(),
        });
        Ok(())
    }

    pub(super) fn save_offered_login(&mut self) -> Result {
        let Some(offer) = self.login_offer.take() else {
            return Ok(());
        };
        self.profile.store.save_login(
            &self.profile.vault,
            &NewLogin {
                url: &offer.url,
                username: &offer.username,
                password: &offer.password,
                created_ms: now_ms(),
            },
        )?;
        self.revisions.logins += 1;
        Ok(())
    }

    pub(super) fn never_save_offered_login(&mut self) -> Result {
        if let Some(offer) = self.login_offer.take() {
            self.profile.store.exclude_login_origin(&offer.url)?;
        }
        Ok(())
    }

    /// Điền tài khoản vào trang đang mở, chỉ khi trang đó đúng là nơi tài khoản được lưu.
    pub(super) fn fill_login(&mut self, id: i64) -> Result {
        let Some(view) = self.active_view() else {
            return Ok(());
        };
        let page = self.engine.navigation_state(view)?.url.unwrap_or_default();
        let login = self.profile.store.reveal_login(&self.profile.vault, id)?;
        if login_origin(&page).as_deref() != Some(login.origin.as_str()) {
            return Err(CoreError::WrongOrigin(login.origin));
        }
        // Script tự kiểm tra lại nguồn gốc: trang có thể đổi ngay sau khi ta vừa hỏi.
        let script = Zeroizing::new(fill_login_script(
            &login.origin,
            &login.username,
            &login.password,
        ));
        self.engine.run_script(view, &script)?;
        self.engine.focus(view)?;
        self.profile.store.touch_login(id, now_ms())?;
        Ok(())
    }

    pub(super) fn fill_address(&mut self, guid: &str) -> Result {
        let Some(view) = self.active_view() else {
            return Ok(());
        };
        let profile = self
            .profile
            .store
            .address_profiles()?
            .into_iter()
            .find(|profile| profile.guid == guid)
            .ok_or(StoreError::NotFound)?;
        self.engine
            .run_script(view, &fill_address_script(&json!(profile.fields)))?;
        self.engine.focus(view)?;
        Ok(())
    }
}
