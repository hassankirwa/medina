//! Share links that open a message in the person's own app (mail, WhatsApp). Nothing is sent
//! by Medina: the person sends it, attaching the PDF by hand.

/// Percent-encodes a query value (RFC 3986 unreserved characters kept).
pub fn encoded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `https://wa.me/<digits>?text=…`: wa.me takes the number as digits only, without `+`,
/// spaces or brackets. `None` when the phone has no digits.
pub fn whatsapp_link(phone: &str, text: &str) -> Option<String> {
    let digits: String = phone.chars().filter(char::is_ascii_digit).collect();
    (!digits.is_empty()).then(|| format!("https://wa.me/{digits}?text={}", encoded(text)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_query_values() {
        assert_eq!(encoded("a b&c=d/é"), "a%20b%26c%3Dd%2F%C3%A9");
        assert_eq!(encoded("PO-00012_x.~"), "PO-00012_x.~");
    }

    #[test]
    fn whatsapp_takes_digits_only() {
        assert_eq!(
            whatsapp_link("+254 (700) 000-001", "Hi there").as_deref(),
            Some("https://wa.me/254700000001?text=Hi%20there")
        );
        assert_eq!(whatsapp_link("+", "x"), None);
    }
}
