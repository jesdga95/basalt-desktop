//! WDDM can give nvidia-smi a PID and GPU UUID without a memory count.
//! Only fill that gap when the PID identifies one adapter in both samples.
use super::{AppUsage, HashSet};

type Reading = (u32, Option<u64>);

fn instance_pid(name: &str) -> Option<u32> {
    name.strip_prefix("pid_")?.split_once("_luid_")?.0.parse().ok()
}

pub(super) fn complete(
    mut apps: Vec<AppUsage>,
    pids: &HashSet<u32>,
    read: impl FnOnce() -> Option<Vec<Reading>>,
) -> Vec<AppUsage> {
    let mut seen = HashSet::new();
    let mut ambiguous = HashSet::new();
    for (pid, _, _) in &apps {
        if !seen.insert(*pid) {
            ambiguous.insert(*pid);
        }
    }
    let missing = |(pid, _, mib): &AppUsage| mib.is_none() && pids.contains(pid) && !ambiguous.contains(pid);
    if !apps.iter().any(missing) {
        return apps;
    }
    let Some(readings) = read() else { return apps };
    for row in apps.iter_mut().filter(|row| missing(row)) {
        let mut matches = readings.iter().filter(|(pid, _)| *pid == row.0);
        if let (Some((_, Some(bytes))), None) = (matches.next(), matches.next()) {
            // Round down. mark_engine still checks the sum against the card's used and total VRAM.
            row.2 = (*bytes > 0).then_some(bytes >> 20);
        }
    }
    apps
}

#[cfg(windows)]
pub(super) fn dedicated() -> Option<Vec<Reading>> {
    use std::ptr::{null, null_mut};
    use windows_sys::{core::w, Win32::System::Performance::*};

    struct Query(PDH_HQUERY);
    impl Drop for Query {
        fn drop(&mut self) {
            // SAFETY: a successful open gives this owner the query and its counters.
            unsafe {
                PdhCloseQuery(self.0);
            }
        }
    }

    // SAFETY: all handles are checked before use. The counter is a byte gauge, so one
    // collection suffices. PDH writes the array and its UTF-16 names into the same buffer.
    unsafe {
        let mut handle = null_mut();
        if PdhOpenQueryW(null(), 0, &mut handle) != 0 {
            return None;
        }
        let query = Query(handle);
        let mut counter = null_mut();
        let path = w!("\\GPU Process Memory(*)\\Dedicated Usage");
        if PdhAddEnglishCounterW(query.0, path, 0, &mut counter) != 0 || PdhCollectQueryData(query.0) != 0 {
            return None;
        }
        let (mut bytes, mut count) = (0, 0);
        if PdhGetRawCounterArrayW(counter, &mut bytes, &mut count, null_mut()) != PDH_MORE_DATA || bytes == 0 {
            return None;
        }
        type Item = PDH_RAW_COUNTER_ITEM_W;
        let mut buffer = vec![Item::default(); (bytes as usize).div_ceil(size_of::<Item>())];
        if PdhGetRawCounterArrayW(counter, &mut bytes, &mut count, buffer.as_mut_ptr()) != 0 {
            return None;
        }
        let mut readings = Vec::new();
        for item in buffer.get(..count as usize)? {
            let name = item.szName;
            if name.is_null() {
                return None;
            }
            let end = buffer.as_ptr() as usize + bytes as usize;
            let remaining = end.checked_sub(name as usize)? / size_of::<u16>();
            if (name as usize) < buffer.as_ptr() as usize || !name.is_aligned() {
                return None;
            }
            let units = std::slice::from_raw_parts(name, remaining);
            let len = units.iter().position(|&u| u == 0)?;
            let instance = String::from_utf16(&units[..len]).ok()?;
            if let Some(pid) = instance_pid(&instance) {
                let value = item.RawValue;
                let bytes = match value.CStatus {
                    PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA => u64::try_from(value.FirstValue).ok(),
                    _ => None,
                };
                readings.push((pid, bytes));
            }
        }
        Some(readings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::parse_apps;

    #[test]
    fn only_missing_engine_bytes_are_filled() {
        assert_eq!(instance_pid("pid_42_luid_0x00000000_0x0000abcd_phys_0"), Some(42));
        assert_eq!(instance_pid("_Total"), None);
        let rows = parse_apps("42, GPU-a, [N/A]\n43, GPU-a, 90\n44, GPU-a, [N/A]");
        let apps = complete(rows, &HashSet::from([42, 43]), || {
            Some(vec![(42, Some((14733 << 20) + 1023)), (43, Some(2 << 20)), (44, Some(1 << 20))])
        });
        assert_eq!((apps[0].2, apps[1].2, apps[2].2), (Some(14733), Some(90), None));
        complete(apps, &HashSet::from([42, 43]), || panic!("unneeded counter query"));
    }

    #[test]
    fn unavailable_or_ambiguous_counters_never_guess_a_gpu() {
        let pids = HashSet::from([42]);
        let rows = parse_apps("42, GPU-a, [N/A]");
        let one = (42, Some(100 << 20));
        for counters in [None, Some(vec![]), Some(vec![one, one]), Some(vec![(42, None)]), Some(vec![(42, Some(0))])] {
            assert_eq!(complete(rows.clone(), &pids, || counters), rows);
        }
        let two = parse_apps("42, GPU-a, [N/A]\n42, GPU-b, [N/A]");
        assert_eq!(complete(two.clone(), &pids, || Some(vec![one])), two);
    }
}
