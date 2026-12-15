use crate::state::{State, bytes, list, number, text};

#[derive(Debug, PartialEq)]
pub enum Blocker {
    NoGpu,
    Driver { loops: bool, need: &'static str, installed: String },
    Machine(String),
    Storage { dir: String, available: String, required: String },
}
impl State {
    pub fn blocker(&self) -> Option<Blocker> {
        let m = &self.setup.machine;
        if m.is_null() {
            return None;
        }
        if list(&m["gpus"]).is_empty() {
            return Some(Blocker::NoGpu);
        }
        let reasons = list(&m["blockers"]).iter().map(text).collect::<Vec<_>>();
        if let Some(driver) = reasons.iter().find(|line| line.starts_with("Driver")) {
            let loops = driver.contains("loops");
            let need = if loops {
                "615.71.09 or newer"
            } else if m["os"] == "linux" {
                "580.95.05 or newer"
            } else if m["arch"] == "arm64" {
                "R616 branch or newer"
            } else {
                "R580 branch or newer"
            };
            return Some(Blocker::Driver { loops, need, installed: m["driver"].as_str().unwrap_or("none").to_owned() });
        }
        if !reasons.is_empty() {
            return Some(Blocker::Machine(reasons.join(". ")));
        }
        if !self.setup.ready {
            return None;
        }
        let dir = list(&self.models["dirs"]).iter().find(|v| v["writable"] == true)?["path"].as_str()?;
        let mount = list(&m["disks"])
            .iter()
            .filter(|disk| dir.starts_with(text(&disk["mount"])))
            .max_by_key(|disk| text(&disk["mount"]).len())?;
        let free = number(&mount["free_mib"]) * 1048576.;
        let need = self.download_bytes() + self.setup.cuda_bytes() + 1073741824.;
        (need > free).then(|| Blocker::Storage { dir: dir.into(), available: bytes(free), required: bytes(need) })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn check_machine_before_storage() {
        let mut s = State::default();
        s.setup.machine = json!({"os":"linux","arch":"x64","gpus":[],"blockers":["Driver loops"]});
        assert_eq!(s.blocker(), Some(Blocker::NoGpu));
        s.setup.machine["gpus"] = json!([{"index":0}]);
        assert!(matches!(s.blocker(), Some(Blocker::Driver { loops: true, .. })));
        s.setup.machine["blockers"] = json!([]);
        s.setup.machine["disks"] = json!([{"mount":"/","free_mib":90000},{"mount":"/ssd","free_mib":20}]);
        s.models = json!({"dirs":[{"path":"/ssd/packs","writable":true}]});
        s.setup.ready = true;
        assert!(matches!(s.blocker(), Some(Blocker::Storage { .. })));
        s.setup.machine["disks"][1]["free_mib"] = json!(90000);
        assert_eq!(s.blocker(), None)
    }
}
