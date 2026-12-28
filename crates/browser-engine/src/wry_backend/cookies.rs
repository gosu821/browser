use wry::cookie::{self, Cookie, time::OffsetDateTime};

use crate::{EngineCookie, SameSite};

pub fn to_wry(cookie: &EngineCookie) -> Cookie<'static> {
    let mut builder = Cookie::build((cookie.name.clone(), cookie.value.clone()))
        .domain(cookie.domain.clone())
        .path(cookie.path.clone())
        .secure(cookie.secure)
        .http_only(cookie.http_only);
    if let Some(same_site) = cookie.same_site {
        builder = builder.same_site(match same_site {
            SameSite::None => cookie::SameSite::None,
            SameSite::Lax => cookie::SameSite::Lax,
            SameSite::Strict => cookie::SameSite::Strict,
        });
    }
    if let Some(expires) = cookie
        .expires_at
        .and_then(|secs| OffsetDateTime::from_unix_timestamp(secs).ok())
    {
        builder = builder.expires(expires);
    }
    builder.build()
}
