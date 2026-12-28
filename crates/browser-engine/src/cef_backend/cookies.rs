use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use cef::{
    Basetime, Cookie, CookieSameSite, CookieVisitor, ImplCookieVisitor, WrapCookieVisitor,
    rc::Rc as _, wrap_cookie_visitor,
};

use crate::{EngineCookie, SameSite};

/// CEF đếm micro giây từ năm 1601, Unix đếm giây từ năm 1970.
const UNIX_EPOCH_SECONDS: i64 = 11_644_473_600;

/// Nơi gom các cookie CEF trả về dần từng cái.
#[derive(Clone, Default)]
pub struct Answer(Rc<Collected>);

#[derive(Default)]
struct Collected {
    pairs: RefCell<Vec<String>>,
    complete: Cell<bool>,
}

impl Answer {
    pub fn is_complete(&self) -> bool {
        self.0.complete.get()
    }

    pub fn header(&self) -> Option<String> {
        let pairs = self.0.pairs.borrow();
        (!pairs.is_empty()).then(|| pairs.join("; "))
    }
}

/// Đánh dấu hoàn tất khi CEF buông tham chiếu cuối cùng tới visitor.
struct CompleteOnDrop(Answer);

impl Drop for CompleteOnDrop {
    fn drop(&mut self) {
        self.0.0.complete.set(true);
    }
}

wrap_cookie_visitor! {
    struct Visitor {
        answer: Rc<CompleteOnDrop>,
    }

    impl CookieVisitor {
        fn visit(
            &self,
            cookie: Option<&Cookie>,
            _count: ::std::os::raw::c_int,
            _total: ::std::os::raw::c_int,
            _delete_cookie: Option<&mut ::std::os::raw::c_int>,
        ) -> ::std::os::raw::c_int {
            if let Some(cookie) = cookie {
                let pair = format!("{}={}", cookie.name, cookie.value);
                self.answer.0.0.pairs.borrow_mut().push(pair);
            }
            1
        }
    }
}

pub fn visitor(answer: Answer) -> CookieVisitor {
    Visitor::new(Rc::new(CompleteOnDrop(answer)))
}

/// CEF đòi một URL mà cookie này hợp lệ để kiểm tra trước khi ghi.
pub fn source_url(cookie: &EngineCookie) -> String {
    let scheme = if cookie.secure { "https" } else { "http" };
    let host = cookie.domain.trim_start_matches('.');
    format!("{scheme}://{host}{}", cookie.path)
}

pub fn to_cef(cookie: &EngineCookie) -> Cookie {
    // Để trống tên miền thì CEF coi là cookie chỉ dành cho đúng máy chủ trong URL.
    let domain = if cookie.domain.starts_with('.') {
        cookie.domain.as_str()
    } else {
        ""
    };
    Cookie {
        name: cookie.name.as_str().into(),
        value: cookie.value.as_str().into(),
        domain: domain.into(),
        path: cookie.path.as_str().into(),
        secure: i32::from(cookie.secure),
        httponly: i32::from(cookie.http_only),
        has_expires: i32::from(cookie.expires_at.is_some()),
        expires: Basetime {
            val: cookie.expires_at.map_or(0, to_base_time),
        },
        same_site: match cookie.same_site {
            None => CookieSameSite::UNSPECIFIED,
            Some(SameSite::None) => CookieSameSite::NO_RESTRICTION,
            Some(SameSite::Lax) => CookieSameSite::LAX_MODE,
            Some(SameSite::Strict) => CookieSameSite::STRICT_MODE,
        },
        ..Cookie::default()
    }
}

fn to_base_time(unix_seconds: i64) -> i64 {
    unix_seconds
        .saturating_add(UNIX_EPOCH_SECONDS)
        .saturating_mul(1_000_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_counted_from_1601() {
        assert_eq!(to_base_time(0), 11_644_473_600_000_000);
        assert_eq!(to_base_time(i64::MAX), i64::MAX);
    }

    #[test]
    fn source_urls_match_the_cookie() {
        let mut cookie = EngineCookie {
            name: "a".into(),
            value: "b".into(),
            domain: ".vi.du".into(),
            path: "/x".into(),
            expires_at: None,
            secure: true,
            http_only: false,
            same_site: None,
        };
        assert_eq!(source_url(&cookie), "https://vi.du/x");
        cookie.secure = false;
        cookie.domain = "vi.du".into();
        assert_eq!(source_url(&cookie), "http://vi.du/x");
    }
}
