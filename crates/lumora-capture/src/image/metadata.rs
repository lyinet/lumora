//! Verify the pixel stream without retaining a decoded frame or expanding
//! untrusted text and ICC profiles for a metadata inventory.
pub fn validate_screenshot_png(bytes: &[u8]) -> bool {
    fn verify(bytes: &[u8]) -> Result<(), png::DecodingError> {
        let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        decoder.set_ignore_text_chunk(true);
        decoder.set_ignore_iccp_chunk(true);
        let mut reader = decoder.read_info()?;
        while reader.next_row()?.is_some() {}
        reader.finish()
    }
    verify(bytes).is_ok()
}
