use dx_contracts::{StageError, StageResult};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// One document type the system knows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocType {
    pub id: String,
    pub name: String,
    /// Broader family (finance, logistics, identity...), used for unknowns.
    #[serde(default)]
    pub family: Option<String>,
    /// What the document is and how to recognise it, in plain words.
    pub description: String,
    /// Fields every real instance has; drives the fit check.
    #[serde(default)]
    pub key_fields: Vec<String>,
    #[serde(default)]
    pub keywords: Vec<String>,
    /// Words that argue against this type ("credit note" for invoice).
    #[serde(default)]
    pub negative_keywords: Vec<String>,
    /// Types it is often confused with; always offered to the LLM together.
    #[serde(default)]
    pub confusable_with: Vec<String>,
    /// Output schema file, relative to the catalog file.
    #[serde(default)]
    pub schema: Option<PathBuf>,
    /// Short text snippets of real instances (added from corrections too).
    #[serde(default)]
    pub examples: Vec<String>,
    /// Example page images, relative to the catalog file, for the look signal.
    #[serde(default)]
    pub thumbnails: Vec<PathBuf>,
}

impl DocType {
    /// The text that is embedded for retrieval.
    pub fn profile(&self) -> String {
        let mut s = format!("{}. {}", self.name, self.description);
        if !self.key_fields.is_empty() {
            s.push_str(&format!(" Fields: {}.", self.key_fields.join(", ")));
        }
        if !self.keywords.is_empty() {
            s.push_str(&format!(" Words: {}.", self.keywords.join(", ")));
        }
        s
    }
}

/// The type catalog.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Catalog {
    pub types: Vec<DocType>,
    #[serde(skip)]
    pub base_dir: PathBuf,
}

impl Catalog {
    /// Parses a catalog: either `types: [...]` or a bare list of types.
    pub fn from_yaml(text: &str) -> StageResult<Self> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Form {
            Wrapped { types: Vec<DocType> },
            List(Vec<DocType>),
        }
        let types = match serde_yaml::from_str::<Form>(text)
            .map_err(|e| StageError::InvalidInput(format!("catalog: {e}")))?
        {
            Form::Wrapped { types } | Form::List(types) => types,
        };
        let mut c = Catalog {
            types,
            base_dir: PathBuf::new(),
        };
        c.check()?;
        Ok(c)
    }

    pub fn load(path: &Path) -> StageResult<Self> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| StageError::InvalidInput(format!("{}: {e}", path.display())))?;
        let mut c = Self::from_yaml(&text)?;
        c.base_dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
        Ok(c)
    }

    /// Rejects duplicate or reserved ids. Look-alikes that are not in the
    /// catalog (types deliberately left out, which must come back as
    /// `unknown`) are dropped with a warning.
    fn check(&mut self) -> StageResult<()> {
        let mut ids = std::collections::HashSet::new();
        for t in &self.types {
            if t.id == dx_contracts::Classification::UNKNOWN {
                return Err(StageError::InvalidInput("`unknown` is reserved".into()));
            }
            if !ids.insert(t.id.as_str()) {
                return Err(StageError::InvalidInput(format!(
                    "duplicate type id {}",
                    t.id
                )));
            }
        }
        let known: std::collections::HashSet<String> =
            ids.into_iter().map(str::to_string).collect();
        for t in self.types.iter_mut() {
            let (keep, drop): (Vec<String>, Vec<String>) =
                t.confusable_with.drain(..).partition(|c| known.contains(c));
            if !drop.is_empty() {
                tracing::debug!(type_id = %t.id, "look-alikes not in the catalog ignored: {}", drop.join(", "));
            }
            t.confusable_with = keep;
        }
        Ok(())
    }

    pub fn get(&self, id: &str) -> Option<&DocType> {
        self.types.iter().find(|t| t.id == id)
    }

    /// Absolute path of a type's schema file.
    pub fn schema_path(&self, id: &str) -> Option<PathBuf> {
        self.get(id)?.schema.as_ref().map(|p| {
            if p.is_absolute() {
                p.clone()
            } else {
                self.base_dir.join(p)
            }
        })
    }

    /// Records a corrected example so the next similar document is retrieved
    /// with the right type. Keeps at most `max` examples per type.
    pub fn add_example(&mut self, id: &str, snippet: &str, max: usize) -> bool {
        let Some(t) = self.types.iter_mut().find(|t| t.id == id) else {
            return false;
        };
        let s: String = snippet.chars().take(600).collect();
        if !t.examples.contains(&s) {
            t.examples.push(s);
            if t.examples.len() > max {
                t.examples.remove(0);
            }
        }
        true
    }

    pub fn to_yaml(&self) -> String {
        serde_yaml::to_string(self).unwrap_or_default()
    }
}
