//! Windows paths compared as plain strings: lowercase, `\` separators.

/// Lowercase, `\` separators, no trailing `\` except on a drive root (`c:\`).
pub fn norm(p: &str) -> String {
    let mut s: String = p.trim().replace('/', "\\").to_lowercase();
    while s.len() > 1 && s.ends_with('\\') && !s.ends_with(":\\") {
        s.pop();
    }
    if s.len() == 2 && s.ends_with(':') {
        s.push('\\');
    }
    s
}

/// True when `child` is `parent` or inside it. Both must already be [`norm`]alized.
pub fn is_within(child: &str, parent: &str) -> bool {
    if parent.is_empty() {
        return false;
    }
    if parent.ends_with('\\') {
        return child.starts_with(parent);
    }
    child == parent || (child.starts_with(parent) && child.as_bytes()[parent.len()] == b'\\')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes() {
        assert_eq!(norm("C:/Users/Sam/"), "c:\\users\\sam");
        assert_eq!(norm("C:\\"), "c:\\");
        assert_eq!(norm("C:"), "c:\\");
    }

    #[test]
    fn within_respects_boundaries() {
        assert!(is_within("c:\\windows\\system32", "c:\\windows"));
        assert!(is_within("c:\\windows", "c:\\windows"));
        assert!(!is_within("c:\\windows2", "c:\\windows"));
        assert!(!is_within("c:\\program files (x86)foo", "c:\\program files (x86)"));
        assert!(is_within("c:\\anything", "c:\\"));
        assert!(!is_within("d:\\x", "c:\\"));
    }
}
