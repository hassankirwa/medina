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

/// The number as wa.me takes it: international, digits only. Numbers written the Kenyan
/// local way ("0711 222 333") get the country code (254) in place of the leading 0; any other
/// number keeps its digits as written. `None` when there are no digits.
pub fn whatsapp_number(phone: &str) -> Option<String> {
    let digits: String = phone.chars().filter(char::is_ascii_digit).collect();
    let international = phone.trim_start().starts_with('+');
    match digits.strip_prefix('0') {
        _ if digits.is_empty() => None,
        Some(local) if !international && !local.is_empty() && !local.starts_with('0') => {
            Some(format!("254{local}"))
        }
        _ => Some(digits),
    }
}

/// `https://wa.me/<digits>?text=…`: wa.me takes the number in international form as digits
/// only, without `+`, spaces or brackets. `None` when the phone has no digits.
pub fn whatsapp_link(phone: &str, text: &str) -> Option<String> {
    whatsapp_number(phone).map(|n| format!("https://wa.me/{n}?text={}", encoded(text)))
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

    #[test]
    fn kenyan_local_numbers_get_the_country_code() {
        assert_eq!(
            whatsapp_number("0711 222 333").as_deref(),
            Some("254711222333")
        );
        assert_eq!(
            whatsapp_number("(0722) 000-111").as_deref(),
            Some("254722000111")
        );
        assert_eq!(
            whatsapp_number("+254 711 222 333").as_deref(),
            Some("254711222333")
        );
        assert_eq!(
            whatsapp_number("254711222333").as_deref(),
            Some("254711222333")
        );
        // Other numbers keep their digits: an international number, an international
        // prefix (00) and a lone 0 are not Kenyan local numbers.
        assert_eq!(
            whatsapp_number("+44 20 7946 0000").as_deref(),
            Some("442079460000")
        );
        assert_eq!(
            whatsapp_number("0044 20 7946").as_deref(),
            Some("0044207946")
        );
        assert_eq!(whatsapp_number("0").as_deref(), Some("0"));
        assert_eq!(whatsapp_number(" - "), None);
        assert_eq!(
            whatsapp_link("0711 222 333", "Hi").as_deref(),
            Some("https://wa.me/254711222333?text=Hi")
        );
    }
}
