//! `word_enum!` builds an enum for a closed set of stored or typed words.
//! It gives `ALL`, `as_str`, `parse` and `Display`, so the words live in one place and every `match` on the enum is exhaustive.

#[macro_export]
macro_rules! word_enum {
    ($(#[$m:meta])* $name:ident { $($(#[$vm:meta])* $v:ident => $w:literal),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $name { $($(#[$vm])* $v),+ }
        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$v),+];
            pub fn as_str(self) -> &'static str {
                match self { $($name::$v => $w),+ }
            }
            pub fn parse(word: &str) -> Option<$name> {
                $name::ALL.iter().copied().find(|k| k.as_str() == word)
            }
        }
        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

#[cfg(test)]
mod tests {
    crate::word_enum!(Demo { One => "one", Two => "two" });

    #[test]
    fn a_word_enum_round_trips_and_refuses_other_words() {
        assert_eq!(Demo::ALL.len(), 2);
        assert_eq!(Demo::parse("two"), Some(Demo::Two));
        assert_eq!(Demo::parse("three"), None);
        assert_eq!(Demo::One.to_string(), "one");
    }
}
