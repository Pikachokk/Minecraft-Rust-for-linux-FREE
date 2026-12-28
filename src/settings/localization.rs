use anyhow::Result;
use serde_json::Value;

#[derive(Clone)]
pub struct Localizer {
    pub language: String,
    bundle: Value,
}

impl Localizer {
    pub fn new(language: &str) -> Result<Self> {
        let mut loc = Self {
            language: "en".into(),
            bundle: serde_json::from_str(include_str!("../../locales/en.json"))?,
        };
        let _ = loc.set_language(language);
        Ok(loc)
    }

    pub fn set_language(&mut self, lang: &str) -> Result<()> {
        let raw = if lang.starts_with("ru") {
            self.language = "ru".into();
            include_str!("../../locales/ru.json")
        } else {
            self.language = "en".into();
            include_str!("../../locales/en.json")
        };
        self.bundle = serde_json::from_str(raw)?;
        Ok(())
    }

    pub fn t(&self, key: &str) -> String {
        let mut cur = &self.bundle;
        for part in key.split('.') {
            match cur.get(part) { Some(n) => cur = n, None => return key.into() }
        }
        cur.as_str().unwrap_or(key).into()
    }
}
