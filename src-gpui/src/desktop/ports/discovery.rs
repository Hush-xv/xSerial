use super::Device;

#[derive(Default)]
pub(in crate::desktop) struct Scan {
    pub running: bool,
    queued: bool,
}
impl Scan {
    pub(super) fn begin(&mut self) -> bool {
        if self.running {
            self.queued = true;
            return false;
        }
        self.running = true;
        true
    }
    pub(super) fn finish(&mut self) -> bool {
        self.running = false;
        std::mem::take(&mut self.queued)
    }
}

pub(in crate::desktop) fn unique(list: &[Device], d: &Device) -> bool {
    !d.instance.is_empty()
        && list.contains(d)
        && list
            .iter()
            .filter(|other| other.number == d.number || other.instance == d.instance)
            .count()
            == 1
}

// Only unbound sessions follow an instance across COM renumbering. A live or
// previously connected session keeps its original identity for log attribution.
pub(super) fn select_present(
    selected: &mut Option<Device>,
    waiting: &mut Option<Device>,
    list: &[Device],
) -> bool {
    let Some(candidate) = selected.as_ref().or(waiting.as_ref()) else {
        return false;
    };
    if let Some(d) = list
        .iter()
        .find(|d| d.instance == candidate.instance)
        .filter(|d| unique(list, d))
    {
        if selected.as_ref() != Some(d) {
            *selected = Some(d.clone());
            *waiting = None;
            return true;
        }
        *waiting = None;
    } else if selected.is_some() {
        *waiting = selected.take();
        return true;
    }
    false
}

#[derive(Debug, PartialEq)]
pub(super) enum Rejoin {
    Wait,
    Open,
    Review,
}

// Called only with an armed configuration from a previously successful open.
pub(super) fn rejoin(
    d: &Device,
    list: &[Device],
    absent: &mut bool,
    idle: bool,
    unchanged: bool,
) -> Rejoin {
    if !list.iter().any(|other| other.instance == d.instance) {
        *absent = true;
        return Rejoin::Wait;
    }
    if !*absent || !idle {
        return Rejoin::Wait;
    }
    *absent = false;
    if unchanged && unique(list, d) {
        Rejoin::Open
    } else {
        Rejoin::Review
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn dev(number: u32, instance: &str) -> Device {
        Device {
            number,
            name: format!("STLink (COM{number})"),
            instance: instance.into(),
        }
    }
    #[test]
    fn notifications_during_scan_schedule_one_more_pass() {
        let mut scan = Scan::default();
        assert!(scan.begin());
        assert!(!scan.begin());
        assert!(!scan.begin());
        assert!(scan.finish());
        assert!(scan.begin());
        assert!(!scan.finish());
        assert!(!scan.running);
    }
    #[test]
    fn remembered_device_waits_for_unique_instance() {
        let old = dev(20, "A");
        let moved = dev(21, "A");
        let (mut selected, mut waiting) = (None, Some(old.clone()));
        for list in [
            vec![],
            vec![dev(20, "B")],
            vec![old.clone(), moved.clone()],
            vec![old.clone(), dev(20, "B")],
        ] {
            select_present(&mut selected, &mut waiting, &list);
            assert!(selected.is_none());
            assert_eq!(waiting.as_ref(), Some(&old));
        }
        select_present(&mut selected, &mut waiting, std::slice::from_ref(&moved));
        assert_eq!(selected, Some(moved.clone()));
        select_present(&mut selected, &mut waiting, &[]);
        assert_eq!(waiting, Some(moved));
        selected = Some(dev(4, "manual"));
        select_present(&mut selected, &mut waiting, &[old, dev(4, "manual")]);
        assert_eq!(selected, Some(dev(4, "manual")));
        assert!(waiting.is_none());
    }
    #[test]
    fn rejoin_requires_disappearance_then_exact_idle_return_once() {
        use Rejoin::*;
        let d = dev(20, "A");
        let list = std::slice::from_ref(&d);
        let mut absent = false;
        assert_eq!(rejoin(&d, list, &mut absent, true, true), Wait);
        assert_eq!(rejoin(&d, &[dev(20, "B")], &mut absent, true, true), Wait);
        assert_eq!(rejoin(&d, list, &mut absent, false, true), Wait);
        assert_eq!(rejoin(&d, list, &mut absent, true, true), Open);
        assert_eq!(rejoin(&d, list, &mut absent, true, true), Wait);
        for changed in [
            vec![dev(21, "A")],
            vec![d.clone(), dev(20, "B")],
            vec![d.clone(), dev(21, "A")],
        ] {
            assert_eq!(rejoin(&d, &changed, &mut true, true, true), Review);
        }
        assert_eq!(rejoin(&d, list, &mut true, true, false), Review);
    }
}
