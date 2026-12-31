//! What a monitor tells about itself.

/// It has four fields of 18 bytes, some of which can be text.
fn text(edid: &[u8], tag: u8) -> Option<String> {
    let mut fields = edid.get(54..126)?.chunks_exact(18);
    let field = fields.find(|field| field.starts_with(&[0, 0, 0, tag]))?;
    let text = String::from_utf8_lossy(&field[5..]);
    let text = text.lines().next()?.trim();
    let is_fine = !text.is_empty() && !text.contains(char::is_control);
    is_fine.then(|| text.to_string())
}

/// The name of the model.
pub fn model(edid: &[u8]) -> Option<String> {
    text(edid, 0xfc)
}

/// The serial number, which is a text or else a number.
pub fn serial(edid: &[u8]) -> Option<String> {
    if let Some(serial) = text(edid, 0xff) {
        return Some(serial);
    }
    let bytes: [u8; 4] = edid.get(12..16)?.try_into().ok()?;
    let numeric = u32::from_le_bytes(bytes);
    (numeric != 0).then(|| numeric.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitors_tell_their_name() {
        let mut edid = vec![0; 128];
        assert_eq!(model(&edid), None);
        edid[72..90].copy_from_slice(b"\0\0\0\xfc\0DELL U2720Q\n ");
        assert_eq!(model(&edid).as_deref(), Some("DELL U2720Q"));
        assert_eq!(model(&edid[..60]), None);
    }

    #[test]
    fn monitors_tell_their_serial() {
        let mut edid = vec![0; 128];
        assert_eq!(serial(&edid), None);
        edid[12..16].copy_from_slice(&42u32.to_le_bytes());
        assert_eq!(serial(&edid).as_deref(), Some("42"));
        edid[90..108].copy_from_slice(b"\0\0\0\xff\0SN12345\n     ");
        assert_eq!(serial(&edid).as_deref(), Some("SN12345"));
    }
}
