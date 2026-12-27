#[test]
#[ignore]
fn live_smoke() {
    for mut p in jayos_core::providers::all() {
        let t = std::time::Instant::now();
        let s = p.fetch(None);
        let windows: Vec<String> = s
            .windows
            .iter()
            .map(|w| format!("{} {:.0}%{}", w.label, w.used_pct, if w.resets_at.is_some() { "*" } else { "" }))
            .collect();
        let bal = s.balance.as_ref().map(|b| format!(" balance={:.2} {}", b.amount, b.currency)).unwrap_or_default();
        let local = s
            .local
            .as_ref()
            .map(|l| format!(" local(today={} week={} total={} sessions={})", l.today_tokens, l.week_tokens, l.total_tokens, l.sessions))
            .unwrap_or_default();
        println!(
            "{:<12} {:?} plan={:?} [{}]{}{} note={:?} ({} ms)",
            p.id().display_name(),
            s.status,
            s.plan,
            windows.join(", "),
            bal,
            local,
            s.note,
            t.elapsed().as_millis()
        );
    }
}
