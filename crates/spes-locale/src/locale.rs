use std::fmt::{self, Display, Formatter};
use std::str::FromStr;
use unic_langid::LanguageIdentifier;

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Locale {
    tag: String,
}

impl Locale {
    pub fn parse(tag: &str) -> Self {
        let identifier: LanguageIdentifier = tag
            .parse()
            .unwrap_or_else(|_| panic!("the locale {tag:?} is a valid language tag"));
        Self {
            tag: identifier.to_string(),
        }
    }

    pub fn en_us() -> Self {
        Self {
            tag: "en-US".to_string(),
        }
    }

    pub fn system() -> Self {
        sys_locale::get_locale()
            .and_then(|tag| tag.replace('_', "-").parse::<LanguageIdentifier>().ok())
            .map(|identifier| Self {
                tag: identifier.to_string(),
            })
            .unwrap_or_else(Self::en_us)
    }

    pub fn as_str(&self) -> &str {
        &self.tag
    }

    pub(crate) fn identifier(&self) -> LanguageIdentifier {
        self.tag
            .parse()
            .expect("a parsed locale keeps a valid language tag")
    }

    pub(crate) fn icu(&self) -> icu_locale::Locale {
        self.tag
            .parse()
            .expect("a parsed locale is a valid ICU locale")
    }
}

impl Display for Locale {
    fn fmt(&self, out: &mut Formatter<'_>) -> fmt::Result {
        out.write_str(&self.tag)
    }
}

impl FromStr for Locale {
    type Err = <LanguageIdentifier as FromStr>::Err;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let identifier: LanguageIdentifier = value.parse()?;
        Ok(Self {
            tag: identifier.to_string(),
        })
    }
}

pub fn system_locale() -> Locale {
    Locale::system()
}
