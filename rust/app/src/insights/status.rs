use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::time::Duration;

use jayos_core::lock;
use jayos_core::model::ProviderId;
use jayos_core::status_page::{self, Indicator, PageStatus};

pub const EVERY: Duration = Duration::from_secs(7 * 60);

#[derive(Clone, Debug, PartialEq)]
pub struct Incident {
    pub id: ProviderId,
    pub status: PageStatus,
}

static STATE: Mutex<Vec<Incident>> = Mutex::new(Vec::new());
static ENABLED: AtomicBool = AtomicBool::new(false);
static RUNNING: AtomicBool = AtomicBool::new(false);
static WAKE: AtomicIsize = AtomicIsize::new(0);

pub fn current() -> Vec<Incident> {
    lock(&STATE).clone()
}

fn set(list: Vec<Incident>) -> bool {
    let mut g = lock(&STATE);
    if *g == list {
        return false;
    }
    *g = list;
    true
}

fn read_all() -> Vec<Incident> {
    let mut out = Vec::new();
    for id in ProviderId::ALL {
        if status_page::page(id).is_none() {
            continue;
        }
        match status_page::fetch(id) {
            Some(status) => out.extend((status.indicator != Indicator::None).then_some(Incident { id, status })),
            None => out.extend(current().into_iter().filter(|i| i.id == id)),
        }
    }
    out
}

pub fn enable(on: bool, wake: isize, online: bool) {
    WAKE.store(wake, Ordering::Release);
    ENABLED.store(on, Ordering::Release);
    if !on {
        if set(Vec::new()) {
            post();
        }
        return;
    }
    if !online {
        return;
    }
    let once = RUNNING.swap(true, Ordering::AcqRel);
    std::thread::spawn(move || {
        loop {
            if ENABLED.load(Ordering::Acquire) && set(read_all()) {
                post();
            }
            if once {
                return;
            }
            std::thread::sleep(EVERY);
            if !ENABLED.load(Ordering::Acquire) {
                RUNNING.store(false, Ordering::Release);
                return;
            }
        }
    });
}

fn post() {
    crate::ui::kit::tell(windows::Win32::Foundation::HWND(WAKE.load(Ordering::Acquire) as *mut _), super::WM_APP_STATUS, 0);
}

pub fn demo() {
    set(vec![Incident {
        id: ProviderId::Claude,
        status: PageStatus {
            indicator: Indicator::Minor,
            description: "Partially Degraded Service".into(),
            incident: Some("Elevated errors on Claude Opus".into()),
            url: "https://status.claude.com".into(),
        },
    }]);
}
