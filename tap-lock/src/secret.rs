//! What was typed so far.

use zeroize::{Zeroize, Zeroizing};

/// PAM does not take longer ones.
pub const LONGEST: usize = 511;

/// Overwritten in memory when it is not needed any more. The keys that it comes from pass through
/// other places as well, so this makes it harder to find and not impossible.
pub struct Secret(Zeroizing<String>);

impl Default for Secret {
    fn default() -> Self {
        // It never needs more, so it never moves and leaves a copy behind.
        Self(Zeroizing::new(String::with_capacity(LONGEST)))
    }
}

impl Secret {
    pub fn push(&mut self, text: &str) {
        let fits = self.0.len() + text.len() <= LONGEST;
        if fits && !text.contains('\0') {
            self.0.push_str(text);
        }
    }

    pub fn pop(&mut self) {
        let mut shorter = Self::default();
        let end = self.0.char_indices().next_back().map_or(0, |(at, _)| at);
        shorter.push(&self.0[..end]);
        *self = shorter;
    }

    pub fn clear(&mut self) {
        self.0.zeroize();
    }

    pub fn count(&self) -> usize {
        self.0.chars().count()
    }

    pub fn text(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_edited_by_the_letter_and_has_an_end() {
        let mut secret = Secret::default();
        secret.push("aé");
        secret.push("漢");
        assert_eq!((secret.count(), secret.text()), (3, "aé漢"));
        secret.pop();
        secret.pop();
        assert_eq!(secret.text(), "a");
        secret.pop();
        secret.pop();
        assert_eq!(secret.count(), 0);
        for _ in 0..1000 {
            secret.push("é");
        }
        assert_eq!(secret.text().len(), LONGEST - 1);
        secret.clear();
        secret.push("b\0");
        assert_eq!(secret.text(), "");
    }
}
