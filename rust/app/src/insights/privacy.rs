use std::sync::atomic::{AtomicBool, Ordering};

static HIDE: AtomicBool = AtomicBool::new(false);

pub fn set_hidden(on: bool) {
    HIDE.store(on, Ordering::Relaxed);
}

pub fn mask(s: &str) -> String {
    let s = s.trim();
    let first = |p: &str| p.chars().next().map(|c| c.to_string()).unwrap_or_default();
    match s.split_once('@') {
        Some((user, domain)) => {
            let tld = domain.rfind('.').map(|i| &domain[i..]).filter(|t| t.len() <= 8).unwrap_or("");
            format!("{}•••@•••{tld}", first(user))
        }
        None if s.is_empty() => String::new(),
        None => format!("{}•••", first(s)),
    }
}

pub fn account(s: &str) -> String {
    if HIDE.load(Ordering::Relaxed) { mask(s) } else { s.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_emails_and_names() {
        assert_eq!(mask("jay@example.com"), "j•••@•••.com");
        assert_eq!(mask(" Ann Lee "), "A•••");
        assert_eq!(mask("a@b"), "a•••@•••");
        assert_eq!(mask("张三@例子.中国"), "张•••@•••.中国");
        assert_eq!(mask(""), "");
        let m = mask("someone.private@company-name.co.uk");
        assert!(!m.contains("private") && !m.contains("company"), "{m}");
    }
}
