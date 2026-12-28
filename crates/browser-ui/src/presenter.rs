use std::collections::HashMap;

use serde_json::Value;

/// Nhớ trạng thái đã gửi để chỉ gửi những phần thay đổi.
#[derive(Default)]
pub struct Presenter {
    sent: HashMap<&'static str, String>,
}

impl Presenter {
    /// Script cập nhật giao diện, hoặc `None` nếu không có gì mới.
    pub fn update(&mut self, sections: Vec<(&'static str, Value)>) -> Option<String> {
        let mut changes = String::new();
        for (name, value) in sections {
            let value = value.to_string();
            if self.sent.get(name) == Some(&value) {
                continue;
            }
            if !changes.is_empty() {
                changes.push(',');
            }
            changes.push_str(&format!("\"{name}\":{value}"));
            self.sent.insert(name, value);
        }
        (!changes.is_empty()).then(|| format!("oxide.apply({{{changes}}})"))
    }

    /// Quên mọi thứ đã gửi, vì giao diện vừa được nạp lại.
    pub fn reset(&mut self) {
        self.sent.clear();
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn only_changes_are_sent() {
        let mut presenter = Presenter::default();
        let first = presenter.update(vec![("a", json!(1)), ("b", json!({"c": "</script>"}))]);
        assert_eq!(
            first.unwrap(),
            r#"oxide.apply({"a":1,"b":{"c":"</script>"}})"#
        );
        assert_eq!(presenter.update(vec![("a", json!(1))]), None);
        assert_eq!(
            presenter.update(vec![("a", json!(2))]).unwrap(),
            r#"oxide.apply({"a":2})"#
        );
        presenter.reset();
        assert!(presenter.update(vec![("a", json!(2))]).is_some());
    }
}
