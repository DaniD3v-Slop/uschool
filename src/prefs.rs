//! Own display names and hidden flags for teams and channels (DATA_DIR/prefs.json, AI-written). Microsoft never sees
//! them. Keys are team ids (GUID) and channel ids (19:...@thread.tacv2); the two never collide.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{LazyLock, RwLock},
};

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::{error::truncate, store};

pub static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9:@._\-]{10,200}$").expect("static regex"));

#[derive(Default, Serialize, Deserialize)]
struct Data {
    #[serde(default)]
    names: HashMap<String, String>,
    #[serde(default)]
    hidden: Vec<String>,
}

pub struct Prefs {
    file: PathBuf,
    data: RwLock<Data>,
}

/// `name`: the own name, empty or null puts Microsoft's back. `hidden`: true or false. Absent fields stay.
#[derive(Deserialize)]
pub struct Change {
    #[serde(default, deserialize_with = "present")]
    name: Option<Option<String>>,
    hidden: Option<bool>,
}

fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

impl Prefs {
    pub fn load(file: PathBuf) -> Self {
        let data = RwLock::new(store::read_json(&file));
        Self { file, data }
    }

    pub fn any_set(&self) -> bool {
        let d = self.data.read().expect("prefs lock");
        !d.names.is_empty() || !d.hidden.is_empty()
    }

    pub fn name(&self, item: &str, default: &str) -> String {
        let d = self.data.read().expect("prefs lock");
        d.names.get(item).map_or(default, String::as_str).to_owned()
    }

    pub fn hidden(&self, item: &str) -> bool {
        self.data.read().expect("prefs lock").hidden.iter().any(|h| h == item)
    }

    pub fn update(&self, item: &str, change: Change) -> std::io::Result<()> {
        let mut d = self.data.write().expect("prefs lock");
        if let Some(name) = change.name {
            let name = truncate(name.unwrap_or_default().trim().to_owned(), 80);
            if name.is_empty() {
                d.names.remove(item);
            } else {
                d.names.insert(item.to_owned(), name);
            }
        }

        match change.hidden {
            Some(true) if !d.hidden.iter().any(|h| h == item) => d.hidden.push(item.to_owned()),
            Some(false) => d.hidden.retain(|h| h != item),
            _ => {}
        }

        store::write(&self.file, &serde_json::to_vec_pretty(&*d).expect("prefs serialize"))
    }
}
