//! The names the app shows for the models of the config.
use crate::{entry::config, state::*};
use std::sync::LazyLock;

/// What tells a pack from the others of its model: its file name, out of a path as either system writes one.
pub fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or_default()
}

impl State {
    /// The pack file behind a model: the path the caller knows, else the one the engine launched under that alias, else
    /// the one the config gives it.
    pub fn pack_file(&self, id: &str, file: &str) -> String {
        if !file.is_empty() {
            return file.to_owned();
        }
        if let Some(path) = self.server["launched_packs"][id.to_ascii_lowercase()].as_str() {
            return path.to_owned();
        }
        config(text(&self.config["text"]))
            .ok()
            .and_then(|cfg| {
                list(&cfg["models"])
                    .iter()
                    .find(|m| text(&m["alias"]).eq_ignore_ascii_case(id))
                    .map(|m| text(&m["model"]).to_owned())
            })
            .unwrap_or_default()
    }

    /// The name a model shows in the app: its pack's, or its alias when another model of the config shows the same one.
    pub fn display_name(&self, id: &str, file: &str) -> String {
        let name = self.pack_name(id, file);
        let shared = !id.is_empty()
            && config(text(&self.config["text"])).is_ok_and(|cfg| {
                list(&cfg["models"]).iter().any(|m| {
                    let alias = text(&m["alias"]);
                    !alias.eq_ignore_ascii_case(id) && self.pack_name(alias, text(&m["model"])) == name
                })
            });
        if shared { id.to_owned() } else { name }
    }

    /// The name of a pack, the one the Models page shows: the catalog's, else the one in the pack's own header, else its
    /// file name without the pack suffix.
    pub fn pack_name(&self, id: &str, file: &str) -> String {
        let file = self.pack_file(id, file);
        let name = file_name(&file);
        let catalog = |id: &str| {
            list(&self.models["catalog"]["models"]).iter().find(|m| m["id"] == id).and_then(|m| m["name"].as_str())
        };
        let mut same = list(&self.models["local"]).iter().filter(|p| !name.is_empty() && p["file"] == name);
        let pack =
            list(&self.models["local"]).iter().find(|p| !file.is_empty() && p["path"] == file.as_str()).or_else(|| {
                let first = same.next();
                first.filter(|_| same.next().is_none())
            });
        if let Some(p) = pack {
            if let Some(n) = p["model"].as_str().and_then(catalog) {
                return n.into();
            }
            if let Some(n) = p["name"].as_str().filter(|n| !n.is_empty()) {
                return n.into();
            }
        }
        if let Some(n) = self.pack_model(name).and_then(|m| m["name"].as_str()) {
            return n.into();
        }
        static PACK: LazyLock<regex::Regex> =
            LazyLock::new(|| regex::Regex::new(r"(?i)[-_.](nvfp4|mxfp\d|fp\d+|bf16|f16|i?q\d\w*)([-_.].*)?$").unwrap());
        let base = if name.is_empty() { id } else { name };
        let base = base.strip_suffix(".basalt").unwrap_or(base);
        PACK.replace(base, "").split(['-', '_']).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::file_name;

    #[test]
    fn a_file_name_comes_out_of_either_systems_path() {
        for path in
            ["/m/A-NVFP4.basalt", r"C:\Users\me\models\A-NVFP4.basalt", r"\\box\m/A-NVFP4.basalt", "A-NVFP4.basalt"]
        {
            assert_eq!(file_name(path), "A-NVFP4.basalt", "{path}");
        }
        assert_eq!(file_name(""), "");
    }
}
