pub const MAX_BYTES: usize = 50_000_000;

pub fn decoded_bytes(data_url: &str) -> usize {
    let (_, encoded) = data_url
        .split_once(";base64,")
        .unwrap_or_else(|| panic!("Missing inline document data"));
    let padding = encoded.len() - encoded.trim_end_matches('=').len();
    (encoded.len() / 4 * 3)
        .checked_sub(padding)
        .unwrap_or_else(|| panic!("Invalid inline document padding"))
}
