use std::collections::{BTreeMap, HashSet};

use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Checklist {
    pub schema: u32,
    pub phases: BTreeMap<String, String>,
    pub categories: Vec<Category>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Category {
    pub id: String,
    pub name: String,
    pub items: Vec<Item>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub id: String,
    pub title: String,
    pub phase: String,
    pub source: Source,
    pub status: Status,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Parity,
    Extra,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    Todo,
    InProgress,
    Done,
}

impl Checklist {
    pub fn parse(text: &str) -> Result<Self, String> {
        let list: Self = serde_yaml_ng::from_str(text).map_err(|e| e.to_string())?;
        list.validate()?;
        Ok(list)
    }

    fn validate(&self) -> Result<(), String> {
        if self.schema != 1 {
            return Err(format!("unsupported checklist schema {}", self.schema));
        }
        let mut seen = HashSet::new();
        for category in &self.categories {
            for item in &category.items {
                if !seen.insert(item.id.as_str()) {
                    return Err(format!("duplicate item id {}", item.id));
                }
                if item.id.split_once('-').map(|(prefix, _)| prefix) != Some(category.id.as_str()) {
                    return Err(format!("{} is not in category {}", item.id, category.id));
                }
                if !self.phases.contains_key(&item.phase) {
                    return Err(format!("{} has unknown phase {}", item.id, item.phase));
                }
                if item.title.trim().is_empty() {
                    return Err(format!("{} has an empty title", item.id));
                }
            }
        }
        Ok(())
    }

    pub fn items(&self) -> impl Iterator<Item = &Item> {
        self.categories.iter().flat_map(|c| &c.items)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID: &str = "
schema: 1
phases:
  P1: Core
categories:
  - id: IN
    name: Inputs
    items:
      - id: IN-01
        title: Webcam
        phase: P1
        source: parity
        status: in-progress
";

    #[test]
    fn parses_valid_checklist() {
        let list = Checklist::parse(VALID).unwrap();
        assert_eq!(list.items().next().unwrap().status, Status::InProgress);
    }

    #[test]
    fn rejects_bad_entries() {
        for (from, to) in [
            ("phase: P1", "phase: P9"),
            ("id: IN-01", "id: SW-01"),
            ("status: in-progress", "status: started"),
            ("source: parity", "source: other"),
        ] {
            assert!(Checklist::parse(&VALID.replace(from, to)).is_err(), "{to}");
        }
    }

    #[test]
    fn rejects_duplicate_ids() {
        let doubled = format!(
            "{VALID}      - id: IN-01\n        title: Again\n        phase: P1\n        source: extra\n        status: todo\n"
        );
        assert!(
            Checklist::parse(&doubled)
                .unwrap_err()
                .contains("duplicate")
        );
    }
}
