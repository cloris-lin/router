    const TOKENS: &str = "\0ca:i:";
    const TOKEN_WIDTH: usize = 8;
    pub fn token_ids_with_prefix(ids: &[u32], prefix: &str) -> String {
        if ids.is_empty() {
            return String::new();
        }
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut key = Vec::with_capacity(prefix.len() + TOKENS.len() + ids.len() * TOKEN_WIDTH);
        key.extend_from_slice(prefix.as_bytes());
        key.extend_from_slice(TOKENS.as_bytes());
        for id in ids {
            // Preserve all 32 bits, including signed IDs accepted by PromptInput.
            let mut encoded = [0; TOKEN_WIDTH];
            for (offset, byte) in id.to_be_bytes().into_iter().enumerate() {
                encoded[2 * offset] = HEX[(byte >> 4) as usize];
                encoded[2 * offset + 1] = HEX[(byte & 0xf) as usize];
            }
            key.extend_from_slice(&encoded);
        }
        String::from_utf8(key).expect("hex keys are ASCII")
    }
    pub fn token_prefix_counts(key: &str, matched: usize) -> (usize, usize) {
        (
            matched.saturating_sub(TOKENS.len()) / TOKEN_WIDTH,
            key.len().saturating_sub(TOKENS.len()) / TOKEN_WIDTH,
        )
    }
